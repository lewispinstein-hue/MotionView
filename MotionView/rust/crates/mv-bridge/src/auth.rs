use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

use crate::BridgeState;

const TOKEN_HEADER: &str = "x-motionview-token";

fn origin_of(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string())
}

pub fn cors_headers(state: &BridgeState, origin: Option<&str>) -> Vec<(HeaderName, HeaderValue)> {
    let Some(origin) = origin else {
        return Vec::new();
    };
    if !state.allowed_origins.contains(origin) {
        return Vec::new();
    }
    let Ok(value) = HeaderValue::from_str(origin) else {
        return Vec::new();
    };
    vec![
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, value),
        (
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        ),
        (
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, X-MotionView-Token"),
        ),
        (
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static("600"),
        ),
        (header::VARY, HeaderValue::from_static("Origin")),
    ]
}

fn token_matches(expected: &str, presented: &str) -> bool {
    let expected = expected.as_bytes();
    let presented = presented.as_bytes();
    if expected.is_empty() || expected.len() != presented.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in expected.iter().zip(presented) {
        diff |= left ^ right;
    }
    diff == 0
}

pub async fn require_token(
    State(state): State<Arc<BridgeState>>,
    req: Request,
    next: Next,
) -> Response {
    if req.uri().path().starts_with("/ws") {
        return next.run(req).await;
    }

    let origin = origin_of(req.headers());
    let cors = cors_headers(&state, origin.as_deref());

    if req.method() == Method::OPTIONS {
        if cors.is_empty() {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut response = StatusCode::NO_CONTENT.into_response();
        for (name, value) in cors {
            response.headers_mut().insert(name, value);
        }
        return response;
    }

    let presented = req
        .headers()
        .get(TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    if !token_matches(&state.token, presented) {
        let mut response = (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "status": "unauthorized"})),
        )
            .into_response();
        for (name, value) in cors {
            response.headers_mut().insert(name, value);
        }
        return response;
    }

    let mut response = next.run(req).await;
    for (name, value) in cors {
        response.headers_mut().insert(name, value);
    }
    response
}

pub fn websocket_allowed(state: &BridgeState, origin: Option<&str>, token: &str) -> bool {
    let origin_ok = origin
        .map(|origin| state.allowed_origins.contains(origin))
        .unwrap_or(false);
    origin_ok && token_matches(&state.token, token)
}

pub fn json_reply(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = Json(body).into_response();
    *response.status_mut() = status;
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison_rejects_length_and_content_mismatch() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abc", "abd"));
        assert!(!token_matches("abc", "ab"));
        assert!(!token_matches("", ""));
        assert!(!token_matches("abc", ""));
    }

    #[test]
    fn cors_is_limited_to_configured_origins() {
        let mut state = BridgeState::for_test("tok", &["tauri://localhost"]);
        assert_eq!(cors_headers(&state, Some("https://evil.example")).len(), 0);
        assert_eq!(cors_headers(&state, Some("tauri://localhost")).len(), 5);
        assert_eq!(cors_headers(&state, None).len(), 0);
        state.allowed_origins.clear();
        assert_eq!(cors_headers(&state, Some("tauri://localhost")).len(), 0);
    }

    #[test]
    fn websocket_requires_both_origin_and_token() {
        let state = BridgeState::for_test("tok", &["tauri://localhost"]);
        assert!(websocket_allowed(&state, Some("tauri://localhost"), "tok"));
        assert!(!websocket_allowed(
            &state,
            Some("tauri://localhost"),
            "nope"
        ));
        assert!(!websocket_allowed(
            &state,
            Some("https://evil.example"),
            "tok"
        ));
        assert!(!websocket_allowed(&state, None, "tok"));
    }
}
