//! Server-wide errors: Last.fm wire errors vs native problem+json (§4.4).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

use resonance_core::error::LastFmError;

/// RFC 9457 problem document returned by the native API.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("internal error")]
    Internal,
    #[error("last.fm error {0}")]
    LastFm(LastFmError),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
}

impl From<resonance_db::DbError> for ApiError {
    fn from(e: resonance_db::DbError) -> Self {
        match e {
            resonance_db::DbError::NotFound => Self::NotFound,
            resonance_db::DbError::Conflict => Self::BadRequest("already exists".into()),
            _ => Self::Internal,
        }
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Internal
    }
}

/// XML-escape for Last.fm responses.
pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl ApiError {
    /// Render as a Last.fm 2.0 envelope (XML or JSON mirror, §4.1.2).
    pub fn into_lfm_response(self, as_json: bool) -> Response {
        let (code, message) = match self {
            Self::LastFm(e) => (e.code, e.message),
            Self::BadRequest(m) => (6, m),
            Self::Unauthorized => (4, "Authentication Failed".to_string()),
            Self::Forbidden => (4, "Authentication Failed".to_string()),
            Self::NotFound => (7, "Invalid resource specified".to_string()),
            Self::Internal => (16, "Temporary error".to_string()),
        };
        if as_json {
            let body = Json(json!({
                "lfm": {
                    "@attr": { "status": "failed" },
                    "error": { "@attr": { "code": code.to_string() }, "#text": message },
                }
            }));
            (StatusCode::OK, body).into_response()
        } else {
            (
                StatusCode::OK,
                [("content-type", "application/xml; charset=utf-8")],
                format!(
                    "<lfm status=\"failed\"><error code=\"{code}\">{}</error></lfm>",
                    xml_escape(&message)
                ),
            )
                .into_response()
        }
    }

    /// Render as RFC 9457 problem+json (§4.4).
    pub fn into_problem_response(self) -> Response {
        let (status, title) = match &self {
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "Bad request"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "Unauthorized"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "Forbidden"),
            Self::NotFound => (StatusCode::NOT_FOUND, "Not found"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "Internal error"),
        };
        let body = Json(json!({
            "type": "about:blank",
            "title": title,
            "status": status.as_u16(),
            "detail": self.to_string(),
        }));
        (status, body).into_response()
    }
}
