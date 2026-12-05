pub mod api;
pub mod auth;
pub mod native;
pub mod pros_dir;
pub mod runner;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex as StdMutex};

use axum::{
    routing::{get, post},
    Router,
};
use tokio::sync::{broadcast, Mutex};

use runner::Runner;

pub const BROADCAST_CAPACITY: usize = 1024;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub allowed_origins: Vec<String>,
    pub log_path: Option<PathBuf>,
    pub pros_command: Vec<String>,
    pub native_serial: Option<(String, u32)>,
}

pub struct BridgeState {
    pub token: String,
    pub allowed_origins: HashSet<String>,
    pub pros_dir: Mutex<Option<PathBuf>>,
    pub log_path: Option<PathBuf>,
    pub clients: AtomicUsize,
    pub broadcasts: broadcast::Sender<String>,
    pub runner: Mutex<Runner>,
    pub native_serial_active: bool,
    pub native_serial_ready: AtomicBool,
    pub native_serial_error: StdMutex<Option<String>>,
}

impl BridgeState {
    pub fn new(config: &Config) -> Self {
        let (broadcasts, _) = broadcast::channel(BROADCAST_CAPACITY);
        let runner = Runner::new(
            config.pros_command.clone(),
            broadcasts.clone(),
            config.log_path.clone(),
        );
        Self {
            token: config.token.clone(),
            allowed_origins: config.allowed_origins.iter().cloned().collect(),
            pros_dir: Mutex::new(None),
            log_path: config.log_path.clone(),
            clients: AtomicUsize::new(0),
            broadcasts,
            runner: Mutex::new(runner),
            native_serial_active: config.native_serial.is_some(),
            native_serial_ready: AtomicBool::new(false),
            native_serial_error: StdMutex::new(None),
        }
    }

    pub fn for_test(token: &str, origins: &[&str]) -> Self {
        let (broadcasts, _) = broadcast::channel(8);
        Self {
            token: token.to_string(),
            allowed_origins: origins.iter().map(|origin| origin.to_string()).collect(),
            pros_dir: Mutex::new(None),
            log_path: None,
            clients: AtomicUsize::new(0),
            broadcasts: broadcasts.clone(),
            runner: Mutex::new(Runner::new(Vec::new(), broadcasts, None)),
            native_serial_active: false,
            native_serial_ready: AtomicBool::new(false),
            native_serial_error: StdMutex::new(None),
        }
    }
}

pub fn app(state: Arc<BridgeState>) -> Router {
    Router::new()
        .route("/ws", get(api::ws_handler))
        .route("/api/start", post(api::api_start))
        .route("/api/stop", post(api::api_stop))
        .route("/api/kill", post(api::api_kill))
        .route("/api/log", post(api::api_log))
        .route("/api/status", get(api::api_status))
        .route(
            "/api/pros-dir",
            get(api::api_get_pros_dir).post(api::api_set_pros_dir),
        )
        .route("/api/pros-dir/auto", get(api::api_auto_pros_dir))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_token,
        ))
        .with_state(state)
}

pub async fn serve(config: Config) -> std::io::Result<()> {
    let address = format!("{}:{}", config.host, config.port);
    let state = Arc::new(BridgeState::new(&config));

    if let Some((port, baud)) = config.native_serial.clone() {
        start_native_source(port, baud, state.clone());
    }

    let listener = tokio::net::TcpListener::bind(&address).await?;

    runner::append_log(
        state.log_path.as_deref(),
        "INFO",
        &format!("bridge listening on {address}"),
        None,
    );

    let server = axum::serve(listener, app(state.clone()));

    tokio::select! {
        result = server => result,
        _ = tokio::signal::ctrl_c() => {
            let mut runner = state.runner.lock().await;
            let _ = runner.terminate().await;
            Ok(())
        }
    }
}

fn start_native_source(name: String, baud: u32, state: Arc<BridgeState>) {
    #[cfg(feature = "native-serial")]
    {
        match native::port::open(&name, baud) {
            Ok(port) => {
                state
                    .native_serial_ready
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                let broadcasts = state.broadcasts.clone();
                std::thread::spawn(move || {
                    let result = native::pump(
                        port,
                        &mut |line| {
                            let _ = broadcasts.send(line);
                        },
                        &|| false,
                    );
                    if let Err(error) = result {
                        let _ = broadcasts.send(format!("[UI] serial source stopped: {error}"));
                    }
                });
            }
            Err(error) => {
                if let Ok(mut slot) = state.native_serial_error.lock() {
                    *slot = Some(error.clone());
                }
                let _ = state
                    .broadcasts
                    .send(format!("[UI] serial source stopped: {error}"));
            }
        }
    }
    #[cfg(not(feature = "native-serial"))]
    {
        let _ = (name, baud);
        let message =
            "this build has no native serial support; rebuild with --features native-serial"
                .to_string();
        if let Ok(mut slot) = state.native_serial_error.lock() {
            *slot = Some(message.clone());
        }
        let _ = state.broadcasts.send(format!("[UI] {message}"));
    }
}

pub fn resolve_pros_command() -> Vec<String> {
    if let Ok(override_path) = std::env::var("MOTIONVIEW_PROS_COMMAND") {
        if !override_path.trim().is_empty() {
            return vec![override_path];
        }
    }

    let exe = if cfg!(windows) {
        "motionview-pros.exe"
    } else {
        "motionview-pros"
    };

    if let Ok(raw) = std::env::var("MOTIONVIEW_BUNDLE_ROOTS") {
        for root in std::env::split_paths(&raw) {
            for candidate in [
                root.join(exe),
                root.join("bin").join(exe),
                root.join("motionview-pros").join(exe),
                root.join("src-tauri").join("bin").join(exe),
            ] {
                if candidate.is_file() {
                    return vec![candidate.to_string_lossy().to_string()];
                }
            }
        }
    }

    if let Some(entry) = pros_entry() {
        return vec![python_for(&entry), entry.to_string_lossy().to_string()];
    }

    Vec::new()
}

fn pros_entry() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("MOTIONVIEW_PROS_ENTRY") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(path);
        }
    }

    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    for ancestor in dir.ancestors().take(5) {
        let bundled = ancestor
            .join("pros-cli")
            .join("motionview_terminal_entry.py");
        if bundled.is_file() {
            return Some(bundled);
        }
        let checkout = ancestor
            .join("src")
            .join("pros-cli")
            .join("motionview_terminal_entry.py");
        if checkout.is_file() {
            return Some(checkout);
        }
    }
    None
}

fn python_for(entry: &Path) -> String {
    let root = entry
        .parent()
        .and_then(|path| path.parent())
        .and_then(|path| path.parent());
    if let Some(root) = root {
        let venv = root.join(".venv").join(if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        });
        if venv.is_file() {
            return venv.to_string_lossy().to_string();
        }
    }
    "python".to_string()
}
