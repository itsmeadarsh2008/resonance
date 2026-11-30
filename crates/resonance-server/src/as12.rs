//! Audioscrobbler 1.2 + GNU FM adapter (SPEC §4.2).
//!
//! Handshake: `GET /scrobbler/?hs=true&p=1.2.1&c=&v=&u=&t=&a=` or the
//! Last.fm 2.0-session variant (`api_key` + `sk`). The "password" is an app
//! password (§9.2): the server recomputes `md5(md5(pw) + ts)` from the
//! stored `md5(pw)` verifier without ever knowing the password.

use std::collections::HashMap;

use axum::{
    extract::{Query, State},
    response::{IntoResponse, Response},
    Form,
};
use chrono::Utc;
use resonance_core::{as12, dedupe};
use resonance_db::{listens, users};
use uuid::Uuid;

use crate::state::AppState;

pub async fn handshake(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if q.get("hs").map(|v| v.as_str()) != Some("true") {
        return "FAILED missing hs=true\n".into_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(_) => {
            return as12::HandshakeResponse::Failed("server error".into())
                .render()
                .into_response()
        }
    };
    // Variant 1: api_key + sk (Last.fm 2.0-session handshake).
    if let (Some(api_key), Some(sk)) = (q.get("api_key"), q.get("sk")) {
        let _ = api_key;
        match users::user_for_session(&db, sk) {
            Ok(uid) => return issue_session(&state, &uid),
            Err(_) => return as12::HandshakeResponse::BadSession.render().into_response(),
        }
    }
    // Variant 2: u + t + a.
    let (Some(username), Some(ts), Some(auth)) = (q.get("u"), q.get("t"), q.get("a")) else {
        return as12::HandshakeResponse::Failed("missing parameters".into())
            .render()
            .into_response();
    };
    let ts: i64 = match ts.parse() {
        Ok(t) => t,
        Err(_) => return as12::HandshakeResponse::BadTime.render().into_response(),
    };
    if (ts - Utc::now().timestamp()).abs() > 300 {
        return as12::HandshakeResponse::BadTime.render().into_response();
    }
    let user = match users::find_user_by_name(&db, username) {
        Ok(u) => u,
        Err(_) => return as12::HandshakeResponse::BadAuth.render().into_response(),
    };
    if user.suspended_at.is_some() || user.approved_at.is_none() {
        return as12::HandshakeResponse::BadAuth.render().into_response();
    }
    // Stored verifier is md5(app_password); recompute md5(verifier + ts).
    let mut stmt = match db
        .prepare("SELECT md5_verifier FROM app_passwords WHERE user_id = ?1 AND revoked_at IS NULL")
    {
        Ok(s) => s,
        Err(_) => {
            return as12::HandshakeResponse::Failed("server error".into())
                .render()
                .into_response()
        }
    };
    let mut authed = false;
    if let Ok(rows) = stmt.query_map(rusqlite::params![user.id], |r| r.get::<_, String>(0)) {
        for verifier in rows.flatten() {
            let expect = format!("{:x}", md5::compute(format!("{verifier}{ts}").as_bytes()));
            if constant_time_eq(&expect, auth) {
                authed = true;
                break;
            }
        }
    }
    if !authed {
        return as12::HandshakeResponse::BadAuth.render().into_response();
    }
    issue_session(&state, &user.id)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn issue_session(state: &AppState, user_id: &str) -> Response {
    let token = resonance_core::auth::new_token();
    let base = state.config.base_url.trim_end_matches('/');
    let np = format!("{base}/scrobbler/np?session={token}");
    let submit = format!("{base}/scrobbler/submit?session={token}");
    if let Ok(mut sessions) = state.as12.lock() {
        sessions.insert(token.clone(), user_id.to_string());
    }
    as12::HandshakeResponse::Ok {
        session: token,
        np_url: np,
        submit_url: submit,
    }
    .render()
    .into_response()
}

fn session_user(state: &AppState, q: &HashMap<String, String>) -> Option<String> {
    let token = q.get("session")?;
    state.as12.lock().ok()?.get(token).cloned()
}

/// Now playing: `s,a,t,b,l,n,m` (§4.2). `l` = length seconds.
pub async fn now_playing(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    Form(f): Form<HashMap<String, String>>,
) -> Response {
    let Some(uid) = session_user(&state, &q) else {
        return as12::HandshakeResponse::BadSession.render().into_response();
    };
    let (Some(artist), Some(track)) = (f.get("a"), f.get("t")) else {
        return as12::HandshakeResponse::Failed("missing a/t".into())
            .render()
            .into_response();
    };
    let ttl: i64 = f
        .get("l")
        .and_then(|l| l.parse::<i64>().ok())
        .map(|l| l.max(300))
        .unwrap_or(300);
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(_) => {
            return as12::HandshakeResponse::Failed("server error".into())
                .render()
                .into_response()
        }
    };
    if listens::set_nowplaying(
        &db,
        &uid,
        artist,
        track,
        f.get("b").map(|s| s.as_str()),
        ttl,
    )
    .is_err()
    {
        return as12::HandshakeResponse::Failed("server error".into())
            .render()
            .into_response();
    }
    state
        .hub
        .publish(format!("nowplaying:{uid}"), format!("{artist} - {track}"));
    "OK\n".into_response()
}

fn source_of(origin: Option<&String>) -> String {
    match origin.map(|o| o.as_str()) {
        Some("P") => "as12".into(),
        Some("R") => "as12".into(),
        Some("E") => "as12".into(),
        Some("L") => "as12".into(),
        _ => "as12".into(),
    }
}

/// Submit: indexed `a[i],t[i],i[i],o[i],r[i],l[i],b[i],n[i],m[i]`.
pub async fn submit(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    Form(f): Form<HashMap<String, String>>,
) -> Response {
    let Some(uid) = session_user(&state, &q) else {
        return as12::HandshakeResponse::BadSession.render().into_response();
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(_) => {
            return as12::HandshakeResponse::Failed("server error".into())
                .render()
                .into_response()
        }
    };
    let user_id = match Uuid::parse_str(&uid) {
        Ok(u) => u,
        Err(_) => {
            return as12::HandshakeResponse::Failed("server error".into())
                .render()
                .into_response()
        }
    };
    for i in 0..200 {
        let k = |n: &str| format!("{n}[{i}]");
        let (Some(artist), Some(track), Some(ts)) =
            (f.get(&k("a")), f.get(&k("t")), f.get(&k("i")))
        else {
            break;
        };
        let Ok(listened_at) = ts.parse::<i64>() else {
            continue;
        };
        if artist.trim().is_empty() || track.trim().is_empty() || listened_at <= 0 {
            continue;
        }
        let (nartist, ntrack, nalbum) = crate::hygiene::apply_user_rules(
            &db,
            &uid,
            artist,
            track,
            f.get(&k("b")).map(|s| s.as_str()),
        );
        let key = dedupe::dedupe_key(&user_id, listened_at, &nartist, &ntrack);
        let ins = listens::ListenInsert {
            user_id: uid.clone(),
            listened_at,
            raw_artist: nartist.clone(),
            raw_track: ntrack.clone(),
            raw_album: nalbum.clone(),
            raw_album_artist: None,
            duration_ms: f
                .get(&k("l"))
                .and_then(|l| l.parse::<i64>().ok())
                .map(|l| l * 1000),
            source: source_of(f.get(&k("o"))),
            client: q.get("c").cloned(),
            additional: "{}".into(),
            visibility: 0,
        };
        let _ = key;
        match listens::insert_listen(&db, &ins) {
            Ok((id, true)) => crate::portability::fanout_listen(
                &db,
                &uid,
                &id,
                &nartist,
                &ntrack,
                nalbum.as_deref(),
                listened_at,
                "as12",
                false,
            ),
            Ok(_) => {}
            Err(_) => {
                return as12::HandshakeResponse::Failed("server error".into())
                    .render()
                    .into_response()
            }
        }
    }
    state
        .hub
        .publish(format!("feed:{uid}"), "scrobbles:batch".to_string());
    "OK\n".into_response()
}
