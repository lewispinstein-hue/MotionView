use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;

use crate::auth::websocket_allowed;
use crate::pros_dir;
use crate::runner::{append_log, READY_MARKER};
use crate::BridgeState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimestampResume {
    pub timestamp_ms: u64,
    pub elapsed_ms: f64,
}

#[derive(Debug, Deserialize)]
struct StartRequest {
    #[serde(default)]
    resume: Option<TimestampResume>,
}

#[derive(Debug, Deserialize)]
struct LogRequest {
    #[serde(default = "default_level")]
    level: String,
    message: String,
    #[serde(default)]
    tag: Option<String>,
}

fn default_level() -> String {
    "INFO".to_string()
}

pub async fn api_start(State(state): State<Arc<BridgeState>>, body: Bytes) -> Response {
    if state.native_serial_active {
        if state.native_serial_ready.load(Ordering::SeqCst) {
            return Json(json!({"ok": true, "status": "started", "mode": "serial"}))
                .into_response();
        }
        let error = state
            .native_serial_error
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .unwrap_or_else(|| "serial source not ready".to_string());
        return Json(
            json!({"ok": false, "status": format!("serial unavailable: {error}"), "mode": "serial"}),
        )
        .into_response();
    }

    let resume = serde_json::from_slice::<StartRequest>(&body)
        .ok()
        .and_then(|request| request.resume)
        .filter(|resume| resume.elapsed_ms.is_finite() && resume.elapsed_ms >= 0.0)
        .map(|resume| (resume.timestamp_ms, resume.elapsed_ms));

    let pros_dir = state.pros_dir.lock().await.clone();
    let mut runner = state.runner.lock().await;
    let outcome = runner.start(pros_dir, resume).await;
    drop(runner);

    let mut payload = json!({"ok": outcome.ok, "status": outcome.status});
    if let Some(pid) = outcome.pid {
        payload["pid"] = json!(pid);
    }
    if let Some(mode) = outcome.mode {
        payload["mode"] = json!(mode);
    }
    Json(payload).into_response()
}

pub async fn api_stop(State(state): State<Arc<BridgeState>>) -> Response {
    if state.native_serial_active {
        return Json(json!({
            "ok": false,
            "mode": "serial",
            "status": "serial source runs until the bridge exits"
        }))
        .into_response();
    }
    let mut runner = state.runner.lock().await;
    let outcome = runner.terminate().await;
    drop(runner);
    Json(json!({"ok": outcome.ok, "status": if outcome.status == "not running" { "not running" } else { "stopped" }}))
        .into_response()
}

pub async fn api_kill(State(state): State<Arc<BridgeState>>) -> Response {
    if state.native_serial_active {
        return Json(json!({
            "ok": false,
            "mode": "serial",
            "status": "serial source runs until the bridge exits"
        }))
        .into_response();
    }
    let mut runner = state.runner.lock().await;
    let outcome = runner.terminate().await;
    drop(runner);
    Json(json!({"ok": outcome.ok, "status": if outcome.status == "not running" { "not running" } else { "killed" }}))
        .into_response()
}

pub async fn api_log(State(state): State<Arc<BridgeState>>, body: Bytes) -> Response {
    match serde_json::from_slice::<LogRequest>(&body) {
        Ok(request) => {
            append_log(
                state.log_path.as_deref(),
                &request.level.to_uppercase(),
                &request.message,
                request.tag.as_deref(),
            );
            Json(json!({"ok": true})).into_response()
        }
        Err(error) => {
            Json(json!({"ok": false, "status": format!("log failed: {error}")})).into_response()
        }
    }
}

pub async fn api_status(State(state): State<Arc<BridgeState>>) -> Response {
    let mut runner = state.runner.lock().await;
    let running = runner.running() || state.native_serial_ready.load(Ordering::SeqCst);
    let pid = runner.pid();
    drop(runner);

    let pros_dir = state.pros_dir.lock().await.clone();
    Json(json!({
        "running": running,
        "pid": pid,
        "clients": state.clients.load(Ordering::Relaxed),
        "pros_dir": pros_dir.map(|dir| dir.to_string_lossy().to_string()).unwrap_or_default(),
        "log_path": state.log_path.as_ref().map(|path| path.to_string_lossy().to_string()),
    }))
    .into_response()
}

pub async fn api_get_pros_dir(State(state): State<Arc<BridgeState>>) -> Response {
    let pros_dir = state.pros_dir.lock().await.clone();
    Json(json!({
        "ok": true,
        "dir": pros_dir.map(|dir| dir.to_string_lossy().to_string()).unwrap_or_default(),
    }))
    .into_response()
}

pub async fn api_auto_pros_dir() -> Response {
    let found = tokio::task::spawn_blocking(pros_dir::discover).await;
    let candidates: Vec<String> = found
        .unwrap_or_default()
        .iter()
        .map(|dir| dir.to_string_lossy().to_string())
        .collect();
    Json(json!({"ok": true, "candidates": candidates})).into_response()
}

pub async fn api_set_pros_dir(State(state): State<Arc<BridgeState>>, body: Bytes) -> Response {
    #[derive(Deserialize)]
    struct SetDir {
        dir: Option<String>,
    }

    let request = match serde_json::from_slice::<SetDir>(&body) {
        Ok(request) => request,
        Err(error) => {
            return Json(json!({"ok": false, "status": format!("error: {error}")})).into_response()
        }
    };
    let Some(dir) = request.dir.filter(|dir| !dir.trim().is_empty()) else {
        return Json(json!({"ok": false, "status": "missing 'dir' field"})).into_response();
    };

    match pros_dir::validate(std::path::Path::new(&dir)) {
        Ok(path) => {
            let text = path.to_string_lossy().to_string();
            *state.pros_dir.lock().await = Some(path);
            Json(json!({"ok": true, "dir": text})).into_response()
        }
        Err(status) => Json(json!({"ok": false, "status": status})).into_response(),
    }
}

struct ClientGuard(Arc<BridgeState>);

impl ClientGuard {
    fn new(state: Arc<BridgeState>) -> Self {
        state.clients.fetch_add(1, Ordering::Relaxed);
        Self(state)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::Relaxed);
    }
}

pub async fn ws_handler(
    State(state): State<Arc<BridgeState>>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let origin = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let token = params.get("token").cloned().unwrap_or_default();

    if !websocket_allowed(&state, origin.as_deref(), &token) {
        return StatusCode::FORBIDDEN.into_response();
    }

    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: Arc<BridgeState>) {
    let _guard = ClientGuard::new(state.clone());
    let mut broadcasts = state.broadcasts.subscribe();

    let (mut sink, mut stream) = socket.split();

    let was_running = {
        let mut runner = state.runner.lock().await;
        runner.running()
    };
    if was_running {
        let _ = sink.send(Message::Text(READY_MARKER.to_string())).await;
    }

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,

                    Some(Ok(_)) => {}
                }
            }
            line = broadcasts.recv() => {
                match line {
                    Ok(line) => {
                        if sink.send(Message::Text(line)).await.is_err() {
                            break;
                        }
                    }

                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        let notice = format!("[MotionView] skipped {missed} buffered lines.");
                        if sink.send(Message::Text(notice)).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}
