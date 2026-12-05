use std::path::PathBuf;
use std::process::ExitCode;

use mv_bridge::{resolve_pros_command, serve, Config};

const USAGE: &str = "\
motionview-bridge --host <HOST> --port <PORT> --token <TOKEN> [options]

Options:
  --host <HOST>                 Bind address (default 127.0.0.1)
  --port <PORT>                 Bind port (default 8000)
  --token <TOKEN>               Required launch token
  --allowed-origin <ORIGIN>     Repeatable origin allowlist (required)
  --log-path <PATH>             Append bridge log lines here
  --serial <PORT[:BAUD]>        Read the V5 port directly (needs the
                                native-serial feature); skips pros terminal
";

fn main() -> ExitCode {
    let mut host = "127.0.0.1".to_string();
    let mut port: u16 = 8000;
    let mut token: Option<String> = None;
    let mut origins: Vec<String> = Vec::new();
    let mut log_path: Option<PathBuf> = None;
    let mut native_serial: Option<(String, u32)> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => host = args.next().unwrap_or(host),
            "--port" => {
                let Some(value) = args.next() else {
                    return fail("--port needs a value");
                };
                match value.parse() {
                    Ok(parsed) => port = parsed,
                    Err(_) => return fail("--port must be a number"),
                }
            }
            "--token" => token = args.next(),
            "--allowed-origin" => {
                if let Some(origin) = args.next() {
                    if !origin.is_empty() {
                        origins.push(origin);
                    }
                }
            }
            "--log-path" => log_path = args.next().map(PathBuf::from),
            "--serial" => {
                let Some(value) = args.next() else {
                    return fail("--serial needs a port name");
                };
                let (port, baud) = match value.rsplit_once(':') {
                    Some((port, baud)) if !port.is_empty() => match baud.parse() {
                        Ok(baud) => (port.to_string(), baud),
                        Err(_) => return fail("--serial baud must be a number"),
                    },
                    _ => (value, mv_bridge::native::DEFAULT_BAUD),
                };
                native_serial = Some((port, baud));
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return fail(&format!("unrecognized argument: {other}")),
        }
    }

    if log_path.is_none() {
        if let Some(path) = std::env::var_os("MOTIONVIEW_LOG_PATH") {
            log_path = Some(PathBuf::from(path));
        }
    }

    let Some(token) = token else {
        return fail("--token is required");
    };
    if origins.is_empty() {
        return fail("at least one --allowed-origin is required");
    }

    let config = Config {
        host,
        port,
        token,
        allowed_origins: origins,
        log_path,
        pros_command: resolve_pros_command(),
        native_serial,
    };

    if config.pros_command.is_empty() {
        eprintln!("[MotionView Bridge] Bundled MotionView PROS CLI not found. Live streaming may not work.");
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return fail(&format!("failed to start runtime: {error}")),
    };

    match runtime.block_on(serve(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&format!("bridge failed: {error}")),
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("[MotionView Bridge] {message}");
    ExitCode::FAILURE
}
