//! Last.fm 2.0 adapter: auth + write path (SPEC §4.1).
//!
//! Wire-format fidelity (§4.1.2): XML envelope default, `format=json`
//! mirror with `@attr` attributes, `#text` nodes and the single-element
//! object quirk.

use std::collections::{BTreeMap, HashMap};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use resonance_core::{error::LastFmError, scrobble as sc};
use resonance_db::{listens, users};

use crate::{
    authn,
    errors::{xml_escape, ApiError},
    state::AppState,
};

pub fn is_json(params: &HashMap<String, String>) -> bool {
    params.get("format").map(|f| f == "json").unwrap_or(false)
}

pub fn ok_envelope(inner_xml: &str, json: serde_json::Value, as_json: bool) -> Response {
    if as_json {
        (axum::http::StatusCode::OK, axum::Json(json)).into_response()
    } else {
        (
            axum::http::StatusCode::OK,
            [("content-type", "application/xml; charset=utf-8")],
            format!("<lfm status=\"ok\">{inner_xml}</lfm>"),
        )
            .into_response()
    }
}

/// Cheap cache-only correction lookup (20 ms budget class, §6.1).
pub fn corrected(conn: &rusqlite::Connection, kind: &str, raw: &str) -> (String, bool) {
    let hit: Option<String> = conn
        .query_row(
            "SELECT canonical FROM entity_aliases WHERE alias = ?1 AND kind = ?2",
            rusqlite::params![raw, kind],
            |r| r.get(0),
        )
        .ok();
    match hit {
        Some(c) if c != raw => (c, true),
        _ => (raw.to_string(), false),
    }
}

pub async fn handle_2_0(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // Query-string and body params merged; body wins. GET and POST both work.
    let mut merged = query;
    let is_form = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.starts_with("application/x-www-form-urlencoded"))
        .unwrap_or(false);
    if is_form && !body.is_empty() {
        if let Ok(form) = serde_urlencoded::from_bytes::<HashMap<String, String>>(&body) {
            merged.extend(form);
        }
    }
    let as_json = is_json(&merged);
    let err = |e: ApiError| e.into_lfm_response(as_json);
    let method = merged.get("method").cloned().unwrap_or_default();
    let sorted: BTreeMap<String, String> =
        merged.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

    let result = match method.as_str() {
        "auth.getToken" => handle_get_token(&state, &sorted, as_json).await,
        "auth.getSession" => handle_get_session(&state, &sorted, as_json).await,
        "auth.getMobileSession" => handle_mobile_session(&state, &sorted, as_json).await,
        _ => handle_authed(&state, &method, &merged, &sorted, as_json).await,
    };
    match result {
        Ok(resp) => resp,
        Err(e) => err(e),
    }
}

async fn authed_caller(
    state: &AppState,
    sorted: &BTreeMap<String, String>,
) -> Result<authn::Caller, ApiError> {
    let conn = state.lock_db()?;
    let cfg = &state.config;
    authn::authenticate(&conn, sorted, cfg.relaxed_signature, &cfg.client_keys, true)
}

/// `auth.getToken`: signed call, returns a token for the browser flow.
/// The token is unbound until the user approves it (native/web approve step).
async fn handle_get_token(
    state: &AppState,
    sorted: &BTreeMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let cfg = &state.config;
    authn::authenticate(
        &conn,
        sorted,
        cfg.relaxed_signature,
        &cfg.client_keys,
        false,
    )?;
    let api_key = sorted.get("api_key").cloned().unwrap_or_default();
    let token = users::mint_auth_token(&conn, &api_key)?;
    let xml = format!("<token>{}</token>", xml_escape(&token));
    let json = serde_json::json!({ "token": token });
    Ok(ok_envelope(&xml, json, as_json))
}

fn session_envelope_xml(username: &str, sk: &str) -> String {
    format!(
        "<session><name>{}</name><key>{}</key><subscriber>0</subscriber></session>",
        xml_escape(username),
        xml_escape(sk)
    )
}

/// `auth.getSession`: approved token → session key (single-use, §9.2).
async fn handle_get_session(
    state: &AppState,
    sorted: &BTreeMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let cfg = &state.config;
    authn::authenticate(
        &conn,
        sorted,
        cfg.relaxed_signature,
        &cfg.client_keys,
        false,
    )?;
    let token = sorted.get("token").cloned().unwrap_or_default();
    match users::consume_auth_token(&conn, &token) {
        Ok((user_id, sk)) => {
            let user = users::find_user_by_id(&conn, &user_id)?;
            let xml = session_envelope_xml(&user.username, &sk);
            let json = serde_json::json!({ "session": {
                "name": user.username, "key": sk, "subscriber": "0" } });
            Ok(ok_envelope(&xml, json, as_json))
        }
        Err(users::TokenState::Unapproved) => Err(ApiError::LastFm(
            LastFmError::unauthorized_token("This token has not been authorized"),
        )),
        Err(users::TokenState::Gone) => Err(ApiError::LastFm(LastFmError::token_expired(
            "Invalid or expired token",
        ))),
    }
}

/// `auth.getMobileSession`: username + password (login or app password)
/// straight to a session key. HTTPS-only in production; strict lockout here.
async fn handle_mobile_session(
    state: &AppState,
    sorted: &BTreeMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let cfg = &state.config;
    authn::authenticate(
        &conn,
        sorted,
        cfg.relaxed_signature,
        &cfg.client_keys,
        false,
    )?;
    let username = sorted.get("username").cloned().unwrap_or_default();
    let password = sorted.get("password").cloned().unwrap_or_default();
    if username.is_empty() || password.is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "username and password are required",
        )));
    }
    // Lockout: 5 failures → 15 minute freeze (§15).
    let now_ts = chrono::Utc::now().timestamp();
    {
        let lockouts = state.lockouts.lock().map_err(|_| ApiError::Internal)?;
        if let Some((_, until)) = lockouts.get(&username) {
            if now_ts < *until {
                return Err(ApiError::LastFm(LastFmError::authentication_failed(
                    "Account temporarily locked",
                )));
            }
        }
    }
    let fail = || {
        if let Ok(mut lockouts) = state.lockouts.lock() {
            let entry = lockouts.entry(username.clone()).or_insert((0, 0));
            entry.0 += 1;
            if entry.0 >= 5 {
                entry.1 = chrono::Utc::now().timestamp() + 15 * 60;
                entry.0 = 0;
            }
        }
    };
    let user = match users::find_user_by_name(&conn, &username) {
        Ok(u) => u,
        Err(_) => {
            fail();
            return Err(ApiError::LastFm(LastFmError::authentication_failed(
                "Authentication Failed",
            )));
        }
    };
    if user.suspended_at.is_some() || user.approved_at.is_none() {
        fail();
        return Err(ApiError::LastFm(LastFmError::authentication_failed(
            "Authentication Failed",
        )));
    }
    let password_ok = resonance_core::auth::verify_password(&password, &user.password_hash).is_ok();
    // Or an app password: look up by token hash (§9.2).
    let app_ok = conn
        .query_row(
            "SELECT 1 FROM app_passwords WHERE user_id = ?1 AND token_hash = ?2 AND revoked_at IS NULL",
            rusqlite::params![
                user.id,
                resonance_core::auth::token_hash(&password)
            ],
            |_| Ok(()),
        )
        .is_ok();
    if !(password_ok || app_ok) {
        fail();
        return Err(ApiError::LastFm(LastFmError::authentication_failed(
            "Authentication Failed",
        )));
    }
    if let Ok(mut lockouts) = state.lockouts.lock() {
        lockouts.remove(&username);
    }
    let api_key = sorted.get("api_key").cloned().unwrap_or_default();
    let sk = users::login_session(&conn, &user.id, &api_key)?;
    let xml = session_envelope_xml(&user.username, &sk);
    let json = serde_json::json!({ "session": {
        "name": user.username, "key": sk, "subscriber": "0" } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn handle_authed(
    state: &AppState,
    method: &str,
    merged: &HashMap<String, String>,
    sorted: &BTreeMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let caller = authed_caller(state, sorted).await?;
    match method {
        "track.scrobble" => handle_scrobble(state, &caller, merged, as_json).await,
        "track.updateNowPlaying" => handle_now_playing(state, &caller, merged, as_json).await,
        "track.love" => handle_love(state, &caller, merged, true, as_json).await,
        "track.unlove" => handle_love(state, &caller, merged, false, as_json).await,
        "track.addTags" => handle_tag_write(state, &caller, merged, "track", true, as_json).await,
        "track.removeTag" => {
            handle_tag_write(state, &caller, merged, "track", false, as_json).await
        }
        "artist.addTags" => handle_tag_write(state, &caller, merged, "artist", true, as_json).await,
        "artist.removeTag" => {
            handle_tag_write(state, &caller, merged, "artist", false, as_json).await
        }
        "album.addTags" => handle_tag_write(state, &caller, merged, "album", true, as_json).await,
        "album.removeTag" => {
            handle_tag_write(state, &caller, merged, "album", false, as_json).await
        }
        _ => crate::lastfm_read::handle_read(state, &caller, method, merged, as_json).await,
    }
}

/// Parse `track.scrobble` batch: indexed `artist[i]`… plus single unindexed.
fn parse_batch(merged: &HashMap<String, String>) -> Result<Vec<sc::ScrobbleDraft>, ApiError> {
    let mut drafts = Vec::new();
    if merged.contains_key("artist[0]") || merged.contains_key("track[0]") {
        for i in 0..sc::MAX_BATCH {
            let k = |n: &str| format!("{n}[{i}]");
            if merged.get(&k("artist")).is_none() && merged.get(&k("track")).is_none() {
                break;
            }
            drafts.push(sc::ScrobbleDraft {
                artist: merged.get(&k("artist")).cloned().unwrap_or_default(),
                track: merged.get(&k("track")).cloned().unwrap_or_default(),
                timestamp: merged
                    .get(&k("timestamp"))
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(0),
                album: merged.get(&k("album")).cloned(),
                album_artist: merged.get(&k("albumArtist")).cloned(),
                track_number: merged.get(&k("trackNumber")).and_then(|t| t.parse().ok()),
                mbid: merged.get(&k("mbid")).cloned(),
                duration_secs: merged.get(&k("duration")).and_then(|t| t.parse().ok()),
                chosen_by_user: false,
                context: None,
                stream_id: None,
            });
        }
    } else if merged.contains_key("artist") || merged.contains_key("track") {
        drafts.push(sc::ScrobbleDraft {
            artist: merged.get("artist").cloned().unwrap_or_default(),
            track: merged.get("track").cloned().unwrap_or_default(),
            timestamp: merged
                .get("timestamp")
                .and_then(|t| t.parse().ok())
                .unwrap_or(0),
            album: merged.get("album").cloned(),
            album_artist: merged.get("albumArtist").cloned(),
            track_number: merged.get("trackNumber").and_then(|t| t.parse().ok()),
            mbid: merged.get("mbid").cloned(),
            duration_secs: merged.get("duration").and_then(|t| t.parse().ok()),
            chosen_by_user: false,
            context: None,
            stream_id: None,
        });
    }
    if drafts.is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "Nothing to scrobble",
        )));
    }
    sc::validate_batch(&drafts)
        .map_err(|_| ApiError::LastFm(LastFmError::invalid_parameters("Invalid scrobble batch")))?;
    Ok(drafts)
}

async fn handle_scrobble(
    state: &AppState,
    caller: &authn::Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let drafts = parse_batch(merged)?;
    let now = Utc::now();
    let conn = state.lock_db()?;
    let mut accepted = 0u32;
    let mut ignored = 0u32;
    let mut items_xml = String::new();
    let mut items_json = Vec::new();
    for draft in &drafts {
        // User normalization rules run before validation (§6.4).
        let (nartist, ntrack, nalbum) = crate::hygiene::apply_user_rules(
            &conn,
            &caller.user_id,
            &draft.artist,
            &draft.track,
            draft.album.as_deref(),
        );
        let (artist, artist_corr) = corrected(&conn, "artist", &nartist);
        let (track, track_corr) = corrected(&conn, "track", &ntrack);
        let outcome = sc::check_timestamp(draft, now);
        let t = draft.timestamp;
        let (code, accepted_one) = match outcome {
            sc::ScrobbleOutcome::Accepted => {
                let ins = listens::ListenInsert {
                    user_id: caller.user_id.clone(),
                    listened_at: t,
                    raw_artist: nartist.clone(),
                    raw_track: ntrack.clone(),
                    raw_album: nalbum.clone(),
                    raw_album_artist: draft.album_artist.clone(),
                    duration_ms: draft.duration_secs.map(|d| d as i64 * 1000),
                    source: "lastfm2".into(),
                    client: merged.get("api_key").cloned(),
                    additional: "{}".into(),
                    visibility: 0,
                };
                let (id, fresh) = listens::insert_listen(&conn, &ins)?;
                if fresh {
                    crate::portability::fanout_listen(
                        &conn,
                        &caller.user_id,
                        &id,
                        &nartist,
                        &ntrack,
                        nalbum.as_deref(),
                        t,
                        "lastfm2",
                        false,
                    );
                }
                accepted += 1;
                (0, true)
            }
            sc::ScrobbleOutcome::Ignored(reason) => {
                ignored += 1;
                (reason as u16, false)
            }
        };
        let msg = match code {
            0 => String::new(),
            3 => "Timestamp is too old".to_string(),
            4 => "Timestamp is too new".to_string(),
            _ => "Ignored".to_string(),
        };
        items_xml.push_str(&format!(
            "<scrobble><artist corrected=\"{}\">{}</artist>\
             <track corrected=\"{}\">{}</track>\
             <album corrected=\"0\">{}</album>\
             <albumArtist corrected=\"0\">{}</albumArtist>\
             <timestamp>{}</timestamp>\
             <ignoredMessage code=\"{code}\">{}</ignoredMessage></scrobble>",
            artist_corr as u8,
            xml_escape(&artist),
            track_corr as u8,
            xml_escape(&track),
            xml_escape(nalbum.as_deref().unwrap_or("")),
            xml_escape(draft.album_artist.as_deref().unwrap_or("")),
            draft.timestamp,
            xml_escape(&msg),
        ));
        items_json.push(serde_json::json!({
            "artist": { "corrected": if artist_corr {"1"} else {"0"}, "#text": artist },
            "track": { "corrected": if track_corr {"1"} else {"0"}, "#text": track },
            "timestamp": draft.timestamp.to_string(),
            "ignoredMessage": { "@attr": { "code": code.to_string() }, "#text": msg },
            "accepted": accepted_one,
        }));
    }
    for _ in 0..accepted {
        state.inc_metric("scrobbles_accepted");
    }
    for _ in 0..ignored {
        state.inc_metric("scrobbles_ignored");
    }
    state.hub.publish(
        format!("feed:{}", caller.user_id),
        format!("scrobbles:{accepted}"),
    );
    let xml =
        format!("<scrobbles accepted=\"{accepted}\" ignored=\"{ignored}\">{items_xml}</scrobbles>");
    let json = if items_json.len() == 1 {
        serde_json::json!({ "scrobbles": {
            "@attr": { "accepted": accepted.to_string(), "ignored": ignored.to_string() },
            "scrobble": items_json.into_iter().next().unwrap(),
        }})
    } else {
        serde_json::json!({ "scrobbles": {
            "@attr": { "accepted": accepted.to_string(), "ignored": ignored.to_string() },
            "scrobble": items_json,
        }})
    };
    Ok(ok_envelope(&xml, json, as_json))
}

async fn handle_now_playing(
    state: &AppState,
    caller: &authn::Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let track = merged.get("track").cloned().unwrap_or_default();
    if artist.trim().is_empty() || track.trim().is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "artist and track are required",
        )));
    }
    let album = merged.get("album").cloned();
    let ttl: i64 = merged
        .get("duration")
        .and_then(|d| d.parse::<i64>().ok())
        .map(|d| d.max(300))
        .unwrap_or(300);
    {
        let conn = state.lock_db()?;
        listens::set_nowplaying(
            &conn,
            &caller.user_id,
            &artist,
            &track,
            album.as_deref(),
            ttl,
        )?;
    }
    state.hub.publish(
        format!("nowplaying:{}", caller.user_id),
        format!("{artist} - {track}"),
    );
    let xml = format!(
        "<nowplaying><artist corrected=\"0\">{}</artist>\
         <track corrected=\"0\">{}</track>\
         <album corrected=\"0\">{}</album>\
         <ignoredMessage code=\"0\"></ignoredMessage></nowplaying>",
        xml_escape(&artist),
        xml_escape(&track),
        xml_escape(album.as_deref().unwrap_or("")),
    );
    let json = serde_json::json!({ "nowplaying": {
        "artist": { "corrected": "0", "#text": artist },
        "track": { "corrected": "0", "#text": track },
    }});
    Ok(ok_envelope(&xml, json, as_json))
}

/// `*.addTags` / `*.removeTag`: user tags on entities (§4.1.1).
/// `tags` is a comma-separated list; at most 10 stored per call.
async fn handle_tag_write(
    state: &AppState,
    caller: &authn::Caller,
    merged: &HashMap<String, String>,
    entity_type: &str,
    add: bool,
    as_json: bool,
) -> Result<Response, ApiError> {
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let name = match entity_type {
        "track" => merged.get("track").cloned().unwrap_or_default(),
        "album" => merged.get("album").cloned().unwrap_or_default(),
        _ => artist.clone(),
    };
    if artist.trim().is_empty() || name.trim().is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "artist and track/album are required",
        )));
    }
    let tags: Vec<String> = merged
        .get("tags")
        .map(|t| t.split(',').map(|s| s.to_string()).collect())
        .unwrap_or_default();
    if add && tags.is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "tags is required",
        )));
    }
    let conn = state.lock_db()?;
    if add {
        resonance_db::social::tag_apply(
            &conn,
            &caller.user_id,
            entity_type,
            &artist,
            &name,
            &tags,
        )?;
    } else {
        let tag = merged.get("tag").cloned().unwrap_or_default();
        resonance_db::social::tag_remove(
            &conn,
            &caller.user_id,
            entity_type,
            &artist,
            &name,
            &tag,
        )?;
    }
    Ok(ok_envelope("", serde_json::json!({}), as_json))
}

async fn handle_love(
    state: &AppState,
    caller: &authn::Caller,
    merged: &HashMap<String, String>,
    loved: bool,
    as_json: bool,
) -> Result<Response, ApiError> {
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let track = merged.get("track").cloned().unwrap_or_default();
    if artist.trim().is_empty() || track.trim().is_empty() {
        return Err(ApiError::LastFm(LastFmError::invalid_parameters(
            "artist and track are required",
        )));
    }
    {
        let conn = state.lock_db()?;
        listens::set_love(&conn, &caller.user_id, &artist, &track, loved)?;
    }
    state.hub.publish(
        format!("feed:{}", caller.user_id),
        format!("love:{artist} - {track}"),
    );
    Ok(ok_envelope("", serde_json::json!({}), as_json))
}
