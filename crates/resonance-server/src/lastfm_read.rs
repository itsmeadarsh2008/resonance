//! Last.fm 2.0 read path (SPEC §4.1.1, P0/P1 methods).
//!
//! Reads are served from the listen log; tag/similarity data we do not own
//! returns well-formed empty responses per the compatibility rule (§4.1.1).

use std::collections::HashMap;

use axum::response::Response;
use resonance_core::error::LastFmError;
use resonance_db::{listens, social, users};

use crate::{
    authn::Caller,
    errors::{xml_escape, ApiError},
    lastfm::ok_envelope,
    state::AppState,
};

/// Standard period → window seconds. `None` = overall.
fn period_window(period: Option<&String>) -> Option<i64> {
    match period.map(|p| p.as_str()) {
        None | Some("overall") => None,
        Some("7day") => Some(7 * 86400),
        Some("1month") => Some(30 * 86400),
        Some("3month") => Some(90 * 86400),
        Some("6month") => Some(180 * 86400),
        Some("12month") => Some(365 * 86400),
        _ => None,
    }
}

fn monday_week_start(ts: i64) -> i64 {
    // 1970-01-05 (day 4) was a Monday.
    let day = ts.div_euclid(86400);
    ((day - 4).div_euclid(7) * 7 + 4) * 86400
}

pub async fn handle_read(
    state: &AppState,
    caller: &Caller,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    match method {
        "user.getRecentTracks" => user_recent_tracks(state, caller, merged, as_json).await,
        "user.getInfo" => user_info(state, caller, merged, as_json).await,
        "user.getTopArtists" => {
            top_entities(state, caller, merged, as_json, TopKind::Artists).await
        }
        "user.getTopAlbums" => top_entities(state, caller, merged, as_json, TopKind::Albums).await,
        "user.getTopTracks" => top_entities(state, caller, merged, as_json, TopKind::Tracks).await,
        "user.getLovedTracks" => user_loved(state, caller, merged, as_json).await,
        "user.getFriends" => user_friends(state, caller, merged, as_json).await,
        "user.getTopTags" | "user.getPersonalTags" => {
            user_tag_tops(state, caller, merged, as_json).await
        }
        "user.getWeeklyChartList" => weekly_list(state, caller, merged, as_json).await,
        "user.getWeeklyArtistChart" => {
            weekly_chart(state, caller, merged, as_json, TopKind::Artists).await
        }
        "user.getWeeklyAlbumChart" => {
            weekly_chart(state, caller, merged, as_json, TopKind::Albums).await
        }
        "user.getWeeklyTrackChart" => {
            weekly_chart(state, caller, merged, as_json, TopKind::Tracks).await
        }
        "library.getArtists" => {
            top_entities(state, caller, merged, as_json, TopKind::Artists).await
        }
        "artist.search" | "album.search" | "track.search" => {
            search(state, caller, method, merged, as_json).await
        }
        "artist.getInfo" | "album.getInfo" | "track.getInfo" => {
            entity_info(state, caller, method, merged, as_json).await
        }
        "artist.getTopTracks" => artist_tops(state, "track", merged, as_json).await,
        "artist.getTopAlbums" => artist_tops(state, "album", merged, as_json).await,
        "track.getTags" | "artist.getTags" | "album.getTags" => {
            entity_user_tags(state, caller, method, merged, as_json).await
        }
        "track.getTopTags" | "artist.getTopTags" | "album.getTopTags" => {
            entity_top_tags(state, method, merged, as_json).await
        }
        "artist.getCorrection" | "album.getCorrection" | "track.getCorrection" => {
            get_correction(state, method, merged, as_json).await
        }
        "track.getTopFans"
        | "track.getSimilar"
        | "artist.getSimilar"
        | "tag.getSimilar"
        | "tag.getWeeklyChartList" => Ok(empty_ok(method, as_json)),
        "tag.getInfo" => tag_info(state, merged, as_json).await,
        "tag.getTopTags" => tag_tops(state, merged, as_json).await,
        "tag.getTopArtists" => tagged_list(state, "artist", merged, as_json).await,
        "tag.getTopAlbums" => tagged_list(state, "album", merged, as_json).await,
        "tag.getTopTracks" => tagged_list(state, "track", merged, as_json).await,
        "chart.getTopArtists" => instance_chart(state, merged, as_json, TopKind::Artists).await,
        "chart.getTopTracks" => instance_chart(state, merged, as_json, TopKind::Tracks).await,
        "chart.getTopTags" => Ok(empty_ok(method, as_json)),
        "geo.getTopArtists" => instance_chart_geo(state, merged, as_json, TopKind::Artists).await,
        "geo.getTopTracks" => instance_chart_geo(state, merged, as_json, TopKind::Tracks).await,
        "tasteometer.compare" => taste_compare(state, caller, merged, as_json).await,
        _ => Err(ApiError::LastFm(LastFmError::invalid_method(format!(
            "No method with that name: {method}"
        )))),
    }
}

/// Well-formed empty response for methods with no local data (§4.1.1).
fn empty_ok(method: &str, as_json: bool) -> Response {
    let root = method.split('.').next().unwrap_or("response");
    ok_envelope(
        &format!("<{root}></{root}>"),
        serde_json::json!({ root: {} }),
        as_json,
    )
}

fn target_user(
    conn: &rusqlite::Connection,
    caller: &Caller,
    merged: &HashMap<String, String>,
) -> Result<resonance_db::users::UserRow, ApiError> {
    match merged.get("user") {
        Some(name) => resonance_db::users::find_user_by_name(conn, name)
            .map_err(|_| ApiError::LastFm(LastFmError::invalid_resource("User not found"))),
        None => resonance_db::users::find_user_by_id(conn, &caller.user_id).map_err(ApiError::from),
    }
}

fn require_user_visibility(
    conn: &rusqlite::Connection,
    caller: &Caller,
    user_id: &str,
    domain: users::PrivacyDomain,
) -> Result<(), ApiError> {
    match users::can_view_user(conn, &caller.user_id, user_id, domain)? {
        true => Ok(()),
        false => Err(ApiError::LastFm(LastFmError::invalid_resource(
            "User not found",
        ))),
    }
}

fn limit_of(merged: &HashMap<String, String>, default: i64) -> i64 {
    merged
        .get("limit")
        .and_then(|l| l.parse().ok())
        .map(|l: i64| l.clamp(1, 200))
        .unwrap_or(default)
}

async fn user_recent_tracks(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let limit = limit_of(merged, 50);
    let page: i64 = merged.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let before = merged
        .get("to")
        .and_then(|t| t.parse::<i64>().ok())
        .or_else(|| merged.get("before").and_then(|t| t.parse().ok()));
    let include_private = caller.user_id == user.id;
    let total = listens::listen_count_with_visibility(&conn, &user.id, include_private)?;
    // Page by offset over recency-ordered rows.
    let mut rows = listens::recent_listens_with_visibility(
        &conn,
        &user.id,
        limit * page,
        before,
        include_private,
    )?;
    let page_rows: Vec<_> = rows
        .drain(..)
        .skip(((page - 1) * limit) as usize)
        .take(limit as usize)
        .collect();
    let total_pages = (total + limit - 1) / limit.max(1);
    let mut xml = format!(
        "<recenttracks user=\"{}\" page=\"{page}\" perPage=\"{limit}\" totalPages=\"{total_pages}\" total=\"{total}\">",
        xml_escape(&user.username)
    );
    let mut items = Vec::new();
    if page == 1
        && before.is_none()
        && users::can_view_user(
            &conn,
            &caller.user_id,
            &user.id,
            users::PrivacyDomain::NowPlaying,
        )?
    {
        if let Some((a, t, al)) = listens::get_nowplaying(&conn, &user.id)? {
            xml.push_str(&format!(
                "<track nowplaying=\"true\"><artist>{}</artist><name>{}</name><album>{}</album></track>",
                xml_escape(&a),
                xml_escape(&t),
                xml_escape(al.as_deref().unwrap_or("")),
            ));
            items.push(serde_json::json!({ "@attr": { "nowplaying": "true" },
                "artist": a, "name": t }));
        }
    }
    for row in &page_rows {
        let date = chrono::DateTime::from_timestamp(row.listened_at, 0)
            .map(|d| d.format("%d %b %Y, %H:%M").to_string())
            .unwrap_or_default();
        xml.push_str(&format!(
            "<track><artist>{}</artist><name>{}</name><album>{}</album><date uts=\"{}\">{}</date></track>",
            xml_escape(&row.raw_artist),
            xml_escape(&row.raw_track),
            xml_escape(row.raw_album.as_deref().unwrap_or("")),
            row.listened_at,
            date,
        ));
        items.push(serde_json::json!({ "artist": row.raw_artist, "name": row.raw_track,
            "album": row.raw_album, "date": { "@attr": { "uts": row.listened_at.to_string() }, "#text": date } }));
    }
    xml.push_str("</recenttracks>");
    let json_tracks = if items.len() == 1 {
        items.into_iter().next().unwrap()
    } else {
        serde_json::Value::Array(items)
    };
    let json = serde_json::json!({ "recenttracks": {
        "@attr": { "user": user.username, "page": page.to_string(),
            "perPage": limit.to_string(), "totalPages": total_pages.to_string(), "total": total.to_string() },
        "track": json_tracks } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn user_info(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::Profile)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let playcount =
        listens::listen_count_with_visibility(&conn, &user.id, caller.user_id == user.id)?;
    let xml = format!(
        "<user><name>{}</name><realname>{}</realname><playcount>{playcount}</playcount>\
         <registered unixtime=\"0\">2026</registered><country></country><subscriber>0</subscriber></user>",
        xml_escape(&user.username),
        xml_escape(&user.display_name),
    );
    let json = serde_json::json!({ "user": {
        "name": user.username, "realname": user.display_name,
        "playcount": playcount.to_string() } });
    Ok(ok_envelope(&xml, json, as_json))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TopKind {
    Artists,
    Albums,
    Tracks,
}

#[allow(clippy::too_many_arguments)]
fn top_query(
    conn: &rusqlite::Connection,
    user_filter: Option<&str>,
    country: Option<&str>,
    kind: TopKind,
    from: Option<i64>,
    to: Option<i64>,
    window: Option<i64>,
    include_private: bool,
    limit: i64,
) -> Result<Vec<(String, String, String, i64)>, ApiError> {
    // Returns (artist, album, track, plays).
    let now_ts = chrono::Utc::now().timestamp();
    let since = from.or_else(|| window.map(|w| now_ts - w));
    let (select, group) = match kind {
        TopKind::Artists => ("raw_artist AS a, '' AS b, '' AS c", "a"),
        TopKind::Albums => ("raw_artist AS a, raw_album AS b, '' AS c", "a, b"),
        TopKind::Tracks => ("raw_artist AS a, '' AS b, raw_track AS c", "a, c"),
    };
    let mut sql = format!(
        "SELECT {select}, COUNT(*) AS plays FROM listens l JOIN users u ON u.id = l.user_id WHERE 1=1"
    );
    if kind == TopKind::Albums {
        sql.push_str(" AND raw_album IS NOT NULL");
    }
    if user_filter.is_some() {
        sql.push_str(" AND l.user_id = ?");
        if !include_private {
            sql.push_str(" AND l.visibility < 3");
        }
    } else {
        sql.push_str(" AND l.visibility < 3 AND u.privacy_history = 0");
    }
    if country.is_some() {
        sql.push_str(" AND u.country = ?");
    }
    if since.is_some() {
        sql.push_str(" AND l.listened_at >= ?");
    }
    if to.is_some() {
        sql.push_str(" AND l.listened_at <= ?");
    }
    sql.push_str(&format!(
        " GROUP BY {group} ORDER BY plays DESC LIMIT {limit}"
    ));
    let mut stmt = conn.prepare(&sql).map_err(ApiError::from)?;
    let mut idx = 0usize;
    if let Some(u) = user_filter {
        idx += 1;
        stmt.raw_bind_parameter(idx, u).map_err(ApiError::from)?;
    }
    if let Some(c) = country {
        idx += 1;
        stmt.raw_bind_parameter(idx, c).map_err(ApiError::from)?;
    }
    if let Some(s) = since {
        idx += 1;
        stmt.raw_bind_parameter(idx, s).map_err(ApiError::from)?;
    }
    if let Some(t) = to {
        idx += 1;
        stmt.raw_bind_parameter(idx, t).map_err(ApiError::from)?;
    }
    let mut out: Vec<(String, String, String, i64)> = Vec::new();
    let mut rows = stmt.raw_query();
    while let Some(row) = rows.next().map_err(ApiError::from)? {
        out.push((
            row.get::<_, String>(0).map_err(ApiError::from)?,
            row.get::<_, String>(1).map_err(ApiError::from)?,
            row.get::<_, String>(2).map_err(ApiError::from)?,
            row.get::<_, i64>(3).map_err(ApiError::from)?,
        ));
    }
    Ok(out)
}

fn render_tops(
    root: &str,
    user: &str,
    kind: TopKind,
    rows: &[(String, String, String, i64)],
    as_json: bool,
) -> Response {
    let tag = match kind {
        TopKind::Artists => "artist",
        TopKind::Albums => "album",
        TopKind::Tracks => "track",
    };
    let mut xml = format!("<{root} user=\"{}\" type=\"overall\">", xml_escape(user));
    let mut items = Vec::new();
    for (rank, (artist, album, track, plays)) in rows.iter().enumerate() {
        let name = match kind {
            TopKind::Artists => artist.clone(),
            TopKind::Albums => album.clone(),
            TopKind::Tracks => track.clone(),
        };
        xml.push_str(&format!(
            "<{tag} rank=\"{}\"><name>{}</name><playcount>{plays}</playcount>\
             <mbid></mbid><url></url><artist><name>{}</name></artist></{tag}>",
            rank + 1,
            xml_escape(&name),
            xml_escape(artist),
        ));
        items.push(
            serde_json::json!({ "@attr": { "rank": (rank + 1).to_string() },
            "name": name, "playcount": plays.to_string() }),
        );
    }
    xml.push_str(&format!("</{root}>"));
    let json_items = if items.len() == 1 {
        items.into_iter().next().unwrap()
    } else {
        serde_json::Value::Array(items)
    };
    let json = serde_json::json!({ root: {
        "@attr": { "user": user, "type": "overall" }, tag: json_items } });
    ok_envelope(&xml, json, as_json)
}

async fn top_entities(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
    kind: TopKind,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let limit = limit_of(merged, 50);
    let window = period_window(merged.get("period"));
    let rows = top_query(
        &conn,
        Some(&user.id),
        None,
        kind,
        None,
        None,
        window,
        caller.user_id == user.id,
        limit,
    )?;
    let root = match kind {
        TopKind::Artists => "topartists",
        TopKind::Albums => "topalbums",
        TopKind::Tracks => "toptracks",
    };
    Ok(render_tops(root, &user.username, kind, &rows, as_json))
}

async fn instance_chart(
    state: &AppState,
    merged: &HashMap<String, String>,
    as_json: bool,
    kind: TopKind,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let limit = limit_of(merged, 50);
    let rows = top_query(&conn, None, None, kind, None, None, None, false, limit)?;
    let root = match kind {
        TopKind::Artists => "artists",
        TopKind::Albums => "albums",
        TopKind::Tracks => "tracks",
    };
    Ok(render_tops(root, "", kind, &rows, as_json))
}

async fn instance_chart_geo(
    state: &AppState,
    merged: &HashMap<String, String>,
    as_json: bool,
    kind: TopKind,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let country = merged.get("country").cloned().unwrap_or_default();
    let limit = limit_of(merged, 50);
    let rows = top_query(
        &conn,
        None,
        Some(&country),
        kind,
        None,
        None,
        None,
        false,
        limit,
    )?;
    let root = match kind {
        TopKind::Artists => "artists",
        TopKind::Albums => "albums",
        TopKind::Tracks => "tracks",
    };
    Ok(render_tops(root, "", kind, &rows, as_json))
}

async fn user_loved(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let limit = limit_of(merged, 50);
    let loved = listens::loved_tracks(&conn, &user.id, limit)?;
    let mut xml = format!("<lovedtracks user=\"{}\">", xml_escape(&user.username));
    let mut items = Vec::new();
    for (artist, track) in &loved {
        xml.push_str(&format!(
            "<track><artist><name>{}</name></artist><name>{}</name></track>",
            xml_escape(artist),
            xml_escape(track)
        ));
        items.push(serde_json::json!({ "artist": { "name": artist }, "name": track }));
    }
    xml.push_str("</lovedtracks>");
    let json = serde_json::json!({ "lovedtracks": {
        "@attr": { "user": user.username }, "track": items } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn user_friends(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::Profile)?;
    let friends = social::friends(&conn, &user.id)?;
    let mut xml = format!("<friends user=\"{}\">", xml_escape(&user.username));
    let mut items = Vec::new();
    for fid in &friends {
        if let Ok(u) = resonance_db::users::find_user_by_id(&conn, fid) {
            xml.push_str(&format!(
                "<user><name>{}</name></user>",
                xml_escape(&u.username)
            ));
            items.push(serde_json::json!({ "name": u.username }));
        }
    }
    xml.push_str("</friends>");
    let json_val = if items.len() == 1 {
        items.into_iter().next().unwrap()
    } else {
        serde_json::Value::Array(items)
    };
    let json = serde_json::json!({ "friends": {
        "@attr": { "user": user.username }, "user": json_val } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn search(
    state: &AppState,
    _caller: &Caller,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let q = merged
        .get(&method[..method.len() - 7].to_string())
        .cloned()
        .unwrap_or_default();
    let q = merged
        .get("artist")
        .or(merged.get("album"))
        .or(merged.get("track"))
        .cloned()
        .unwrap_or(q);
    let limit = limit_of(merged, 30);
    let like = format!("%{q}%");
    let (sql, root, item) = match method {
        "artist.search" => (
            "SELECT DISTINCT l.raw_artist FROM listens l JOIN users u ON u.id = l.user_id
             WHERE l.raw_artist LIKE ?1 AND l.visibility < 3 AND u.privacy_history = 0
               AND u.suspended_at IS NULL LIMIT ?2",
            "artistmatches",
            "artist",
        ),
        "album.search" => (
            "SELECT DISTINCT l.raw_album FROM listens l JOIN users u ON u.id = l.user_id
             WHERE l.raw_album LIKE ?1 AND l.visibility < 3 AND u.privacy_history = 0
               AND u.suspended_at IS NULL LIMIT ?2",
            "albummatches",
            "album",
        ),
        _ => (
            "SELECT DISTINCT l.raw_track FROM listens l JOIN users u ON u.id = l.user_id
             WHERE l.raw_track LIKE ?1 AND l.visibility < 3 AND u.privacy_history = 0
               AND u.suspended_at IS NULL LIMIT ?2",
            "trackmatches",
            "track",
        ),
    };
    let mut stmt = conn.prepare(sql).map_err(ApiError::from)?;
    let mut names: Vec<String> = Vec::new();
    for row in stmt
        .query_map(rusqlite::params![like, limit], |r| r.get::<_, String>(0))
        .map_err(ApiError::from)?
    {
        names.push(row.map_err(ApiError::from)?);
    }
    let mut xml = format!("<results><{root}>");
    let mut items = Vec::new();
    for name in &names {
        xml.push_str(&format!(
            "<{item}><name>{}</name></{item}>",
            xml_escape(name)
        ));
        items.push(serde_json::json!({ "name": name }));
    }
    xml.push_str(&format!("</{root}></results>"));
    let json = serde_json::json!({ "results": {
        "@attr": { "for": q }, root: { item: items } } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn entity_info(
    state: &AppState,
    _caller: &Caller,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let name = merged
        .get("artist")
        .or(merged.get("album"))
        .or(merged.get("track"))
        .cloned()
        .unwrap_or_default();
    let (count, root): (i64, &str) = match method {
        "artist.getInfo" => {
            let c: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM listens l JOIN users u ON u.id = l.user_id
                     WHERE l.raw_artist = ?1 AND l.visibility < 3 AND u.privacy_history = 0",
                    rusqlite::params![name],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (c, "artist")
        }
        "album.getInfo" => {
            let c: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM listens l JOIN users u ON u.id = l.user_id
                     WHERE l.raw_album = ?1 AND l.visibility < 3 AND u.privacy_history = 0",
                    rusqlite::params![name],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (c, "album")
        }
        _ => {
            let c: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM listens l JOIN users u ON u.id = l.user_id
                     WHERE l.raw_track = ?1 AND l.visibility < 3 AND u.privacy_history = 0",
                    rusqlite::params![name],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (c, "track")
        }
    };
    // Compatibility rule: well-formed empty stats rather than error 7.
    let xml = format!(
        "<{root}><name>{}</name><playcount>{count}</playcount><listeners>0</listeners></{root}>",
        xml_escape(&name)
    );
    let json = serde_json::json!({ root: {
        "name": name, "playcount": count.to_string() } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn weekly_list(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let mut stmt = conn
        .prepare("SELECT listened_at FROM listens WHERE user_id = ?1 AND (?2 OR visibility < 3) ORDER BY listened_at")
        .map_err(ApiError::from)?;
    let mut weeks: Vec<i64> = Vec::new();
    for row in stmt
        .query_map(rusqlite::params![user.id, caller.user_id == user.id], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(ApiError::from)?
    {
        let ts = row.map_err(ApiError::from)?;
        let w = monday_week_start(ts);
        if weeks.last() != Some(&w) {
            weeks.push(w);
        }
    }
    weeks.truncate(52);
    let mut xml = format!("<weeklychartlist user=\"{}\">", xml_escape(&user.username));
    let mut items = Vec::new();
    for w in weeks.iter().rev() {
        xml.push_str(&format!(
            "<chart from=\"{w}\" to=\"{}\"></chart>",
            w + 7 * 86400 - 1
        ));
        items.push(serde_json::json!({ "@attr": {
            "from": w.to_string(), "to": (w + 7 * 86400 - 1).to_string() } }));
    }
    xml.push_str("</weeklychartlist>");
    let json = serde_json::json!({ "weeklychartlist": {
        "@attr": { "user": user.username }, "chart": items } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn weekly_chart(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
    kind: TopKind,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let from: Option<i64> = merged.get("from").and_then(|v| v.parse().ok());
    let to: Option<i64> = merged.get("to").and_then(|v| v.parse().ok());
    let limit = limit_of(merged, 50);
    let rows = top_query(
        &conn,
        Some(&user.id),
        None,
        kind,
        from,
        to,
        None,
        caller.user_id == user.id,
        limit,
    )?;
    let root = match kind {
        TopKind::Artists => "weeklyartistchart",
        TopKind::Albums => "weeklyalbumchart",
        TopKind::Tracks => "weeklytrackchart",
    };
    Ok(render_tops(root, &user.username, kind, &rows, as_json))
}

/// Entity identity for tag methods: (type, artist, name).
fn tag_entity(merged: &HashMap<String, String>, method: &str) -> (String, String, String) {
    let kind = method.split('.').next().unwrap_or("track").to_string();
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let name = match kind.as_str() {
        "track" => merged.get("track").cloned().unwrap_or_default(),
        "album" => merged.get("album").cloned().unwrap_or_default(),
        _ => artist.clone(),
    };
    (kind, artist, name)
}

fn render_tag_list(root: &str, tags: &[(String, i64)], as_json: bool) -> Response {
    let mut xml = format!("<{root}>");
    let mut items = Vec::new();
    for (tag, count) in tags {
        xml.push_str(&format!(
            "<tag><name>{}</name><count>{count}</count></tag>",
            xml_escape(tag)
        ));
        items.push(serde_json::json!({ "name": tag, "count": count.to_string() }));
    }
    xml.push_str(&format!("</{root}>"));
    ok_envelope(&xml, serde_json::json!({ root: { "tag": items } }), as_json)
}

async fn user_tag_tops(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let user = target_user(&conn, caller, merged)?;
    require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
    let limit = limit_of(merged, 50);
    let tags = social::user_top_tags(&conn, &user.id, limit).unwrap_or_default();
    Ok(render_tag_list("toptags", &tags, as_json))
}

async fn entity_user_tags(
    state: &AppState,
    caller: &Caller,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let (kind, artist, name) = tag_entity(merged, method);
    let tags =
        social::entity_tags(&conn, &caller.user_id, &kind, &artist, &name).unwrap_or_default();
    let counts: Vec<(String, i64)> = tags.into_iter().map(|t| (t, 1)).collect();
    Ok(render_tag_list("tags", &counts, as_json))
}

async fn entity_top_tags(
    state: &AppState,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let (kind, artist, name) = tag_entity(merged, method);
    let limit = limit_of(merged, 50);
    let tags = social::entity_top_tags(&conn, &kind, &artist, &name, limit).unwrap_or_default();
    Ok(render_tag_list("toptags", &tags, as_json))
}

/// Correction via the alias table: `artist` (kind artist/album) or
/// `artist - track` (kind track). Empty `<corrections/>` when unknown.
async fn get_correction(
    state: &AppState,
    method: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let (kind, key, corrected_name) = match method {
        "track.getCorrection" => {
            let track = merged.get("track").cloned().unwrap_or_default();
            let key = format!("{artist} - {track}");
            let hit: Option<String> = conn
                .query_row(
                    "SELECT canonical FROM entity_aliases WHERE alias = ?1 AND kind = 'track'",
                    rusqlite::params![key],
                    |r| r.get(0),
                )
                .ok();
            ("track", key, hit)
        }
        _ => {
            let kind = if method.starts_with("album.") {
                "album"
            } else {
                "artist"
            };
            let hit: Option<String> = conn
                .query_row(
                    "SELECT canonical FROM entity_aliases WHERE alias = ?1 AND kind = ?2",
                    rusqlite::params![artist, kind],
                    |r| r.get(0),
                )
                .ok();
            (kind, artist.clone(), hit)
        }
    };
    let (name, was_corrected) = match corrected_name {
        Some(c) => (c, true),
        None => (key, false),
    };
    let flag = if was_corrected { "1" } else { "0" };
    let (xml, json) = match kind {
        "track" => (
            format!("<corrections><correction artistcorrected=\"0\" trackcorrected=\"{flag}\"><track><name>{}</name></track></correction></corrections>", xml_escape(&name)),
            serde_json::json!({ "corrections": { "correction": {
                "@attr": { "trackcorrected": flag }, "track": { "name": name } } } }),
        ),
        _ => (
            format!("<corrections><correction artistcorrected=\"{flag}\"><artist><name>{}</name></artist></correction></corrections>", xml_escape(&name)),
            serde_json::json!({ "corrections": { "correction": {
                "@attr": { "artistcorrected": flag }, "artist": { "name": name } } } }),
        ),
    };
    Ok(ok_envelope(&xml, json, as_json))
}

/// Local top tracks/albums for one artist (our own data, §4.1.1 compat rule).
async fn artist_tops(
    state: &AppState,
    what: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let artist = merged.get("artist").cloned().unwrap_or_default();
    let limit = limit_of(merged, 50);
    let (sql, root, item) = if what == "track" {
        (
            "SELECT l.raw_track, COUNT(*) FROM listens l JOIN users u ON u.id = l.user_id
             WHERE l.raw_artist = ?1 AND l.visibility < 3 AND u.privacy_history = 0
             GROUP BY l.raw_track ORDER BY COUNT(*) DESC LIMIT ?2",
            "toptracks",
            "track",
        )
    } else {
        (
            "SELECT l.raw_album, COUNT(*) FROM listens l JOIN users u ON u.id = l.user_id
             WHERE l.raw_artist = ?1 AND l.raw_album IS NOT NULL
               AND l.visibility < 3 AND u.privacy_history = 0
             GROUP BY l.raw_album ORDER BY COUNT(*) DESC LIMIT ?2",
            "topalbums",
            "album",
        )
    };
    let mut stmt = conn.prepare(sql).map_err(ApiError::from)?;
    let mut xml = format!("<{root} artist=\"{}\">", xml_escape(&artist));
    let mut items = Vec::new();
    if let Ok(rows) = stmt.query_map(rusqlite::params![artist, limit], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    }) {
        for (rank, row) in rows.flatten().enumerate() {
            xml.push_str(&format!(
                "<{item} rank=\"{}\"><name>{}</name><playcount>{}</playcount></{item}>",
                rank + 1,
                xml_escape(&row.0),
                row.1
            ));
            items.push(
                serde_json::json!({ "@attr": { "rank": (rank + 1).to_string() },
                "name": row.0, "playcount": row.1.to_string() }),
            );
        }
    }
    xml.push_str(&format!("</{root}>"));
    let json = serde_json::json!({ root: { "@attr": { "artist": artist }, item: items } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn tag_info(
    state: &AppState,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let tag = merged.get("tag").cloned().unwrap_or_default();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM user_tags WHERE tag = ?1",
            rusqlite::params![tag.trim().to_lowercase()],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let xml = format!(
        "<tag><name>{}</name><total>{count}</total></tag>",
        xml_escape(&tag)
    );
    let json = serde_json::json!({ "tag": {
        "name": tag, "total": count.to_string() } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn tag_tops(
    state: &AppState,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let limit = limit_of(merged, 50);
    let tags = social::global_top_tags(&conn, limit).unwrap_or_default();
    Ok(render_tag_list("toptags", &tags, as_json))
}

async fn tagged_list(
    state: &AppState,
    entity_type: &str,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    let tag = merged.get("tag").cloned().unwrap_or_default();
    let limit = limit_of(merged, 50);
    let rows = social::tagged_entities(&conn, &tag, entity_type, limit).unwrap_or_default();
    let (root, item) = match entity_type {
        "artist" => ("topartists", "artist"),
        "album" => ("topalbums", "album"),
        _ => ("toptracks", "track"),
    };
    let mut xml = format!("<{root} tag=\"{}\">", xml_escape(&tag));
    let mut items = Vec::new();
    for (rank, (artist, name, count)) in rows.iter().enumerate() {
        xml.push_str(&format!(
            "<{item} rank=\"{}\"><name>{}</name><count>{count}</count><artist><name>{}</name></artist></{item}>",
            rank + 1,
            xml_escape(name),
            xml_escape(artist),
        ));
        items.push(
            serde_json::json!({ "@attr": { "rank": (rank + 1).to_string() },
            "name": name, "count": count.to_string() }),
        );
    }
    xml.push_str(&format!("</{root}>"));
    let json = serde_json::json!({ root: {
        "@attr": { "tag": tag }, item: items } });
    Ok(ok_envelope(&xml, json, as_json))
}

async fn taste_compare(
    state: &AppState,
    caller: &Caller,
    merged: &HashMap<String, String>,
    as_json: bool,
) -> Result<Response, ApiError> {
    let conn = state.lock_db()?;
    // type1/type2 are user|artists; support user-vs-user.
    let v1 = merged.get("value1").cloned().unwrap_or_default();
    let v2 = merged.get("value2").cloned().unwrap_or_default();
    let resolve_user = |name: &str| -> Result<(String, bool), ApiError> {
        match users::find_user_by_name(&conn, name) {
            Ok(user) => {
                require_user_visibility(&conn, caller, &user.id, users::PrivacyDomain::History)?;
                let include_private = caller.user_id == user.id;
                Ok((user.id, include_private))
            }
            Err(_) => Ok((caller.user_id.clone(), true)),
        }
    };
    let (u1, include_private_1) = resolve_user(&v1)?;
    let (u2, include_private_2) = resolve_user(&v2)?;
    let artists =
        |uid: &str, include_private: bool| -> Result<std::collections::HashSet<String>, ApiError> {
            let sql = if include_private {
                "SELECT DISTINCT raw_artist FROM listens WHERE user_id = ?1"
            } else {
                "SELECT DISTINCT raw_artist FROM listens WHERE user_id = ?1 AND visibility < 3"
            };
            let mut stmt = conn.prepare(sql).map_err(ApiError::from)?;
            let mut set = std::collections::HashSet::new();
            for row in stmt
                .query_map(rusqlite::params![uid], |r| r.get::<_, String>(0))
                .map_err(ApiError::from)?
            {
                set.insert(row.map_err(ApiError::from)?.to_lowercase());
            }
            Ok(set)
        };
    let (a, b) = (
        artists(&u1, include_private_1)?,
        artists(&u2, include_private_2)?,
    );
    let shared = a.intersection(&b).count();
    let union = a.union(&b).count().max(1);
    let score = shared as f64 / union as f64;
    let xml = format!(
        "<comparison><input><user><name>{}</name></user><user><name>{}</name></user></input>\
         <result><score>{score:.4}</score><artists>{}</artists></result></comparison>",
        xml_escape(&v1),
        xml_escape(&v2),
        shared,
    );
    let json = serde_json::json!({ "comparison": { "result": {
        "score": format!("{score:.4}"), "artists": shared.to_string() } } });
    Ok(ok_envelope(&xml, json, as_json))
}
