use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, watch, Mutex};

pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(12);
pub const TERMINATE_TIMEOUT: Duration = Duration::from_secs(2);
pub const READY_LINE: &str = "Established terminal connection";
pub const READY_MARKER: &str = "[INTERNAL] terminal ready";
pub const CLOSED_MARKER: &str = "[INTERNAL] terminal closed";

const STARTUP_ERROR_PREFIXES: [&str; 6] = [
    "Error: ",
    "The V5 ",
    "Could not open the V5 ",
    "No V5 ",
    "Select a PROS ",
    "Cannot check ",
];

#[derive(Debug)]
pub struct Runner {
    child: Option<Child>,
    startup: watch::Receiver<Option<Result<(), String>>>,
    startup_tx: Option<watch::Sender<Option<Result<(), String>>>>,
    broadcasts: broadcast::Sender<String>,
    command: Vec<String>,
    log_path: Option<PathBuf>,
}

pub struct StartOutcome {
    pub ok: bool,
    pub status: String,
    pub pid: Option<u32>,
    pub mode: Option<&'static str>,
}

impl Runner {
    pub fn new(
        command: Vec<String>,
        broadcasts: broadcast::Sender<String>,
        log_path: Option<PathBuf>,
    ) -> Self {
        let (_tx, rx) = watch::channel(None);
        Self {
            child: None,
            startup: rx,
            startup_tx: None,
            broadcasts,
            command,
            log_path,
        }
    }

    pub fn running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                _ => {
                    self.child = None;
                    false
                }
            },
            None => false,
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(|child| child.id())
    }

    fn log(&self, level: &str, message: &str) {
        append_log(self.log_path.as_deref(), level, message, None);
    }

    pub async fn start(
        &mut self,
        pros_dir: Option<PathBuf>,
        resume: Option<(u64, f64)>,
    ) -> StartOutcome {
        if self.running() {
            return StartOutcome {
                ok: true,
                status: "already running".to_string(),
                pid: self.pid(),
                mode: None,
            };
        }

        if self.command.is_empty() {
            return StartOutcome {
                ok: false,
                status: "Bundled MotionView PROS CLI not found".to_string(),
                pid: None,
                mode: None,
            };
        }

        let (tx, rx) = watch::channel(None);
        self.startup = rx;
        self.startup_tx = Some(tx);

        let mut command = Command::new(&self.command[0]);
        command.args(&self.command[1..]);
        command.arg("terminal").arg("--no-banner");
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        command.env("MOTIONVIEW_HEADLESS", "1");
        command.env("PYTHONWARNINGS", "ignore");
        command.env_remove("MOTIONVIEW_TIMESTAMP_ANCHOR");
        if let Some((timestamp_ms, elapsed_ms)) = resume {
            command.env(
                "MOTIONVIEW_TIMESTAMP_ANCHOR",
                serde_json::json!({"timestamp": timestamp_ms, "monotonic": elapsed_ms / 1000.0})
                    .to_string(),
            );
        }
        if let Some(dir) = pros_dir {
            command.current_dir(dir);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        self.log("INFO", &format!("launching: {:?}", self.command));

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                return StartOutcome {
                    ok: false,
                    status: format!("start failed: {error}"),
                    pid: None,
                    mode: None,
                }
            }
        };

        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let broadcasts = self.broadcasts.clone();
        let startup_tx = self.startup_tx.clone();
        let log_path = self.log_path.clone();

        if let Some(stdout) = stdout {
            spawn_pipe_reader(
                stdout,
                broadcasts.clone(),
                startup_tx.clone(),
                log_path.clone(),
            );
        }
        if let Some(stderr) = stderr {
            spawn_pipe_reader(stderr, broadcasts.clone(), startup_tx, log_path);
        }

        self.child = Some(child);

        let ready = tokio::time::timeout(STARTUP_TIMEOUT, async {
            loop {
                if let Some(state) = self.startup.borrow().clone() {
                    break state;
                }
                if self.startup.changed().await.is_err() {
                    break Ok(());
                }
            }
        })
        .await;

        match ready {
            Ok(Ok(())) => StartOutcome {
                ok: true,
                status: "started".to_string(),
                pid,
                mode: Some("pipes"),
            },
            Ok(Err(message)) => {
                self.terminate().await;
                StartOutcome {
                    ok: false,
                    status: message,
                    pid: None,
                    mode: None,
                }
            }
            Err(_) => {
                self.terminate().await;
                StartOutcome {
                    ok: false,
                    status: "The V5 terminal did not connect. Check the device and try again."
                        .to_string(),
                    pid: None,
                    mode: None,
                }
            }
        }
    }

    pub async fn terminate(&mut self) -> StartOutcome {
        let Some(mut child) = self.child.take() else {
            return StartOutcome {
                ok: true,
                status: "not running".to_string(),
                pid: None,
                mode: None,
            };
        };

        let pid = child.id();

        #[cfg(windows)]
        if let Some(pid) = pid {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
        let _ = child.start_kill();
        let _ = tokio::time::timeout(TERMINATE_TIMEOUT, child.wait()).await;

        StartOutcome {
            ok: true,
            status: "stopped".to_string(),
            pid,
            mode: None,
        }
    }
}

fn spawn_pipe_reader<R>(
    reader: R,
    broadcasts: broadcast::Sender<String>,
    startup: Option<watch::Sender<Option<Result<(), String>>>>,
    log_path: Option<PathBuf>,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        loop {
            let line = match lines.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) => break,
                Err(error) => {
                    let _ = broadcasts.send(format!("Decoder Error: {error}"));
                    break;
                }
            };
            let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
            if trimmed.trim().is_empty() {
                continue;
            }
            let text = trimmed.trim().to_string();
            append_log(log_path.as_deref(), "INFO", &text, Some("pros"));

            if text == READY_LINE {
                if let Some(sender) = &startup {
                    let _ = sender.send(Some(Ok(())));
                }
                let _ = broadcasts.send(READY_MARKER.to_string());
                continue;
            }
            if let Some(sender) = &startup {
                if STARTUP_ERROR_PREFIXES
                    .iter()
                    .any(|prefix| text.starts_with(prefix))
                {
                    let message = text.strip_prefix("Error: ").unwrap_or(&text).to_string();
                    let _ = sender.send(Some(Err(message)));
                }
            }

            let _ = broadcasts.send(text);
        }

        if let Some(sender) = &startup {
            let _ = sender.send(Some(Ok(())));
        }
    });
}

pub fn append_log(path: Option<&std::path::Path>, level: &str, message: &str, tag: Option<&str>) {
    let Some(path) = path else { return };
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let prefix = tag.map(|tag| format!("[{tag}] ")).unwrap_or_default();
    let line = format!("{stamp} [{level}] {prefix}{message}\n");
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

pub type SharedRunner = Arc<Mutex<Runner>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_error_prefixes_match_the_python_bridge() {
        for line in [
            "Error: no serial ports",
            "The V5 brain is not connected",
            "Could not open the V5 port",
            "No V5 device found",
            "Select a PROS project",
            "Cannot check for updates",
        ] {
            assert!(
                STARTUP_ERROR_PREFIXES
                    .iter()
                    .any(|prefix| line.starts_with(prefix)),
                "{line} should be treated as a startup failure"
            );
        }
        assert!(!STARTUP_ERROR_PREFIXES
            .iter()
            .any(|prefix| "Established".starts_with(prefix)));
    }
}
