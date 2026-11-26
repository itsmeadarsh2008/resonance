//! Edge protections (SPEC §15): per-IP token-bucket rate limiting and
//! request metrics. Layered limits: writes cost more than reads.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct RateLimit {
    inner: Arc<Mutex<HashMap<IpAddr, Bucket>>>,
    /// Requests per minute for write-class traffic (0 = off).
    pub writes_per_min: u32,
    /// Requests per minute for read-class traffic (0 = off).
    pub reads_per_min: u32,
}

#[derive(Debug)]
struct Bucket {
    write_tokens: f64,
    read_tokens: f64,
    last: Instant,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            writes_per_min: 120,
            reads_per_min: 600,
        }
    }
}

fn write_class(path: &str) -> bool {
    path.starts_with("/2.0")
        || path.starts_with("/scrobbler/submit")
        || path.starts_with("/scrobbler/np")
        || path.starts_with("/1/submit-listens")
        || path.starts_with("/1/delete-listen")
        || path.starts_with("/1/feedback")
}

impl RateLimit {
    fn allows(&self, ip: IpAddr, write: bool, now: Instant) -> bool {
        let (budget, select) = if write {
            (self.writes_per_min, true)
        } else {
            (self.reads_per_min, false)
        };
        if budget == 0 {
            return true;
        }
        let mut map = self.inner.lock().unwrap();
        let bucket = map.entry(ip).or_insert(Bucket {
            write_tokens: self.writes_per_min as f64,
            read_tokens: self.reads_per_min as f64,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64() / 60.0;
        bucket.write_tokens = (bucket.write_tokens + elapsed * self.writes_per_min as f64)
            .min(self.writes_per_min as f64);
        bucket.read_tokens = (bucket.read_tokens + elapsed * self.reads_per_min as f64)
            .min(self.reads_per_min as f64);
        bucket.last = now;
        let tokens = if select {
            &mut bucket.write_tokens
        } else {
            &mut bucket.read_tokens
        };
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

fn limited_response(path: &str) -> Response {
    if path.starts_with("/2.0") {
        (
            axum::http::StatusCode::OK,
            [("content-type", "application/xml; charset=utf-8")],
            "<lfm status=\"failed\"><error code=\"29\">Rate Limit Exceeded</error></lfm>",
        )
            .into_response()
    } else {
        (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "60")],
            axum::Json(serde_json::json!({ "code": 429, "error": "Rate limit exceeded" })),
        )
            .into_response()
    }
}

pub async fn rate_limit_middleware(
    State(limiter): State<RateLimit>,
    req: Request,
    next: Next,
) -> Response {
    // ConnectInfo lives in extensions when served over TCP; tests and unix
    // sockets carry none, and bucket together on unspecified.
    let ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.ip())
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    let write = write_class(req.uri().path())
        || (req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD);
    if limiter.allows(ip, write, Instant::now()) {
        next.run(req).await
    } else {
        limited_response(req.uri().path())
    }
}

/// Count every request by first path segment (`req.<segment>`).
pub async fn metrics_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let segment = req
        .uri()
        .path()
        .split('/')
        .nth(1)
        .filter(|s| !s.is_empty())
        .unwrap_or("root")
        .to_string();
    state.inc_metric(&format!("req.{segment}"));
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bucket_burns_and_refills() {
        let lim = RateLimit {
            writes_per_min: 2,
            reads_per_min: 100,
            ..RateLimit::default()
        };
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let t = Instant::now();
        assert!(lim.allows(ip, true, t));
        assert!(lim.allows(ip, true, t));
        assert!(!lim.allows(ip, true, t));
        assert!(lim.allows(ip, true, t + Duration::from_secs(60)));
        // Reads draw from a separate bucket.
        assert!(lim.allows(ip, false, t));
    }
}
