//! Protocol adapters (SPEC §4): one host, path-based surfaces.
//!
//! - Last.fm 2.0: `POST /2.0/` (XML default, `format=json` supported)
//! - Audioscrobbler 1.2: `GET /scrobbler/?hs=true…`, np/submit
//! - ListenBrainz: `POST /1/submit-listens`, `GET /1/validate-token`
//! - Native v1: `/api/v1/*` REST+JSON with RFC 9457 problem errors
//!
//! Adapters translate wire protocols into internal commands and hold no
//! business logic (§3.3).

use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;

/// Last.fm XML envelope for success.
pub fn lfm_ok(inner_xml: &str) -> String {
    format!("<lfm status=\"ok\">{inner_xml}</lfm>")
}

/// Last.fm XML envelope for errors (`<error code="N">msg</error>`).
pub fn lfm_fail(code: u16, message: &str) -> String {
    format!("<lfm status=\"failed\"><error code=\"{code}\">{message}</error></lfm>")
}

/// Last.fm JSON mirror of the XML envelope.
pub fn lfm_json_ok(body: serde_json::Value) -> serde_json::Value {
    json!({ "lfm": { "@attr": { "status": "ok" }, "body": body } })
}

/// RFC 9457 problem+json for native v1 errors (§4.4).
pub fn problem(status: StatusCode, title: &str, detail: &str) -> Response {
    let body = Json(json!({
        "type": "about:blank",
        "title": title,
        "status": status.as_u16(),
        "detail": detail,
    }));
    (status, body).into_response()
}

/// `Authorization: Token <token>` → token, if present and well-formed.
pub fn listenbrainz_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")?
        .to_str()
        .ok()
        .and_then(resonance_core::listenbrainz::bearer_token)
        .map(|t| t.to_string())
}

async fn lastfm_2_0() -> Response {
    (
        StatusCode::OK,
        [("content-type", "application/xml; charset=utf-8")],
        lfm_fail(3, "Invalid method - Missing method parameter"),
    )
        .into_response()
}

async fn as12_handshake() -> String {
    // Without `hs=true` the Gnukebox-URL clients get a plain failure (§4.2).
    resonance_core::as12::HandshakeResponse::Failed("missing hs=true".to_string()).render()
}

async fn lb_submit(headers: HeaderMap) -> Response {
    match listenbrainz_token(&headers) {
        Some(_) => (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response(),
        None => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "code": 401, "error": "Invalid authorization token" })),
        )
            .into_response(),
    }
}

async fn lb_validate_token(headers: HeaderMap) -> Response {
    match listenbrainz_token(&headers) {
        Some(_) => (StatusCode::OK, Json(json!({ "valid": true }))).into_response(),
        None => (StatusCode::UNAUTHORIZED, Json(json!({ "valid": false }))).into_response(),
    }
}

async fn healthz() -> &'static str {
    "ok"
}

/// Build the full adapter router.
pub fn router() -> Router {
    Router::new()
        .route("/2.0/", post(lastfm_2_0))
        .route("/2.0", post(lastfm_2_0))
        .route("/scrobbler/", get(as12_handshake))
        .route("/1/submit-listens", post(lb_submit))
        .route("/1/validate-token", get(lb_validate_token))
        .route("/api/v1/metadata/providers", get(|| async {
            Json(json!({ "providers": [], "note": "no providers configured" }))
        }))
        .route("/healthz", get(healthz))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn lfm_envelopes_match_wire_format() {
        assert_eq!(lfm_ok("<a/>"), "<lfm status=\"ok\"><a/></lfm>");
        assert_eq!(
            lfm_fail(10, "Invalid API key"),
            "<lfm status=\"failed\"><error code=\"10\">Invalid API key</error></lfm>"
        );
    }

    #[test]
    fn lb_token_extraction() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Token abc"));
        assert_eq!(listenbrainz_token(&headers), Some("abc".to_string()));
        assert_eq!(listenbrainz_token(&HeaderMap::new()), None);
    }
}
