//! Portability endpoints: destinations, imports, exports (§12).

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_db::social;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

use crate::{errors::ApiError, native::native_auth, state::AppState};

const MAX_ACTIVE_REMOTE_IMPORTS: i64 = 4;
const REMOTE_IMPORT_TIMEOUT: Duration = Duration::from_secs(45);
const REMOTE_IMPORT_PAGE_DELAY: Duration = Duration::from_millis(250);
/// How many history pages to fetch concurrently per import. Network fetch is
/// the bottleneck (SQLite ingest stays sequential), so a small bounded fan-out
/// speeds large Last.fm histories several-fold while staying polite to the
/// provider. Checkpoints are still written in page order, so resume keeps
/// working unchanged.
const REMOTE_IMPORT_FETCH_CONCURRENCY: u32 = 5;

fn import_conflict_response() -> Response {
    (
        axum::http::StatusCode::CONFLICT,
        Json(serde_json::json!({
            "type": "about:blank",
            "title": "Import unavailable",
            "status": 409,
            "detail": "This import cannot be resumed while another import is active",
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct DestBody {
    pub kind: String,
    pub config: serde_json::Value,
}

pub async fn list_destinations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let dests = social::user_destinations(&db, &user.id).unwrap_or_default();
    Json(serde_json::json!({ "items": dests.iter().map(|d| {
        serde_json::json!({ "id": d.id, "kind": d.kind, "enabled": d.enabled,
            "config": serde_json::from_str::<serde_json::Value>(&d.config).unwrap_or_default() })
    }).collect::<Vec<_>>() }))
    .into_response()
}

pub async fn add_destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<DestBody>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::add_destination(&db, &user.id, &body.kind, &body.config.to_string()) {
        Ok(id) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "id": id })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn remove_destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let n: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM destinations WHERE id = ?1 AND user_id = ?2",
            rusqlite::params![id, user.id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if n == 0 {
        return ApiError::NotFound.into_problem_response();
    }
    db.execute(
        "DELETE FROM destinations WHERE id = ?1",
        rusqlite::params![id],
    )
    .ok();
    Json(serde_json::json!({ "status": "ok" })).into_response()
}

#[derive(Debug, Deserialize)]
pub struct ImportBody {
    pub source: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct ImportProgress {
    page: u32,
    total_pages: u32,
    processed: u64,
    total_tracks: Option<u64>,
    inserted: i64,
    duplicates: i64,
    skipped: i64,
}

#[derive(Debug, Deserialize)]
pub struct RemoteImportCredentials {
    pub username: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

fn provider_base_url(source: &str, requested: Option<&str>) -> Result<&'static str, ApiError> {
    let (host, origin) = match source {
        "lastfm" => ("ws.audioscrobbler.com", "https://ws.audioscrobbler.com"),
        "librefm" => ("libre.fm", "https://libre.fm"),
        _ => return Err(ApiError::BadRequest("unsupported history provider".into())),
    };
    if let Some(requested) = requested {
        let url = reqwest::Url::parse(requested)
            .map_err(|_| ApiError::BadRequest("invalid provider URL".into()))?;
        if url.scheme() != "https"
            || url.host_str() != Some(host)
            || url.port().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(ApiError::BadRequest(
                "provider URL must be the HTTPS origin for the selected service".into(),
            ));
        }
    }
    Ok(origin)
}

pub async fn start_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<ImportBody>,
) -> Response {
    use resonance_sync::importers;
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    // Resolve the user first, then release the lock before any network I/O:
    // the SQLite guard is !Send and must not be held across awaits.
    let (user_id, username) = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        let user = match resonance_db::users::find_user_by_name(&db, &name) {
            Ok(u) => u,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        if caller != user.id {
            return ApiError::Forbidden.into_problem_response();
        }
        (user.id, user.username)
    };

    if matches!(body.source.as_str(), "lastfm" | "librefm") {
        let Some(import_username) = body
            .username
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ApiError::BadRequest(format!("{} needs a username", body.source))
                .into_problem_response();
        };
        let api_key = body
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if body.source == "lastfm" && api_key.is_none() {
            return ApiError::BadRequest(format!("{} needs an API key", body.source))
                .into_problem_response();
        }
        if import_username.len() > 255 || api_key.is_some_and(|key| key.len() > 512) {
            return ApiError::BadRequest("provider credentials are too long".into())
                .into_problem_response();
        }
        let base_url = match provider_base_url(&body.source, body.base_url.as_deref()) {
            Ok(url) => url,
            Err(error) => return error.into_problem_response(),
        };
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        let active_for_user: i64 = match db.query_row(
            "SELECT COUNT(*) FROM imports WHERE user_id = ?1 AND status IN ('pending', 'running')",
            rusqlite::params![user_id],
            |row| row.get(0),
        ) {
            Ok(count) => count,
            Err(_) => return ApiError::Internal.into_problem_response(),
        };
        let active_total: i64 = match db.query_row(
            "SELECT COUNT(*) FROM imports WHERE status IN ('pending', 'running')",
            [],
            |row| row.get(0),
        ) {
            Ok(count) => count,
            Err(_) => return ApiError::Internal.into_problem_response(),
        };
        if active_for_user > 0 || active_total >= MAX_ACTIVE_REMOTE_IMPORTS {
            return (
                axum::http::StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "type": "about:blank",
                    "title": "Import unavailable",
                    "status": 409,
                    "detail": if active_for_user > 0 {
                        "This account already has an import in progress"
                    } else {
                        "The server is processing its maximum number of imports"
                    },
                })),
            )
                .into_response();
        }
        let import_id = match social::create_import(&db, &user_id, &body.source, body.dry_run) {
            Ok(id) => id,
            Err(e) => return ApiError::from(e).into_problem_response(),
        };
        let initial_progress = ImportProgress {
            total_pages: 1,
            ..ImportProgress::default()
        };
        let checkpoint = match serde_json::to_string(&initial_progress) {
            Ok(checkpoint) => checkpoint,
            Err(_) => return ApiError::Internal.into_problem_response(),
        };
        if social::update_import(&db, &import_id, "pending", Some(&checkpoint), Some("{}")).is_err()
        {
            return ApiError::Internal.into_problem_response();
        }
        drop(db);

        let task_state = state.clone();
        let task_import_id = import_id.clone();
        let task_user_id = user_id.clone();
        let task_source = body.source.clone();
        let task_username = import_username.to_string();
        let task_api_key = api_key.map(str::to_string);
        let dry_run = body.dry_run;
        tokio::spawn(async move {
            run_remote_import(
                task_state,
                task_import_id,
                task_user_id,
                task_source,
                task_username,
                task_api_key,
                base_url,
                dry_run,
                initial_progress,
            )
            .await;
        });
        return (
            axum::http::StatusCode::ACCEPTED,
            Json(serde_json::json!({
                "import_id": import_id,
                "source": body.source,
                "status": "pending",
                "user": username,
            })),
        )
            .into_response();
    }

    // Parse supplied export data without holding the database lock.
    let drafts: Result<Vec<importers::Draft>, String> = match body.source.as_str() {
        "listenbrainz" | "spotify" | "csv" | "generic" => {
            let data = body.data.unwrap_or_default();
            match body.source.as_str() {
                "listenbrainz" => importers::parse_listenbrainz(&data, "import:listenbrainz"),
                "spotify" => importers::parse_spotify(&data),
                _ => importers::parse_csv(&data, "import:csv"),
            }
            .map_err(|e| e.to_string())
        }
        other => {
            return ApiError::BadRequest(format!("unknown source {other}")).into_problem_response()
        }
    };
    let drafts = match drafts {
        Ok(d) => d,
        Err(e) => return ApiError::BadRequest(e).into_problem_response(),
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let import_id = match social::create_import(&db, &user_id, &body.source, body.dry_run) {
        Ok(id) => id,
        Err(e) => return ApiError::from(e).into_problem_response(),
    };
    let preview = body.dry_run;
    // run_drafts records the final report (or dry-run zeros) itself.
    match importers::run_drafts(&db, &import_id, &user_id, &drafts, body.dry_run) {
        Ok(report) => Json(serde_json::json!({
            "import_id": import_id, "dry_run": preview, "report": report,
            "user": username,
        }))
        .into_response(),
        Err(e) => ApiError::BadRequest(e.to_string()).into_problem_response(),
    }
}

pub async fn resume_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, import_id)): Path<(String, String)>,
    Json(credentials): Json<RemoteImportCredentials>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(error) => return error.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if caller != user.id {
        return ApiError::Forbidden.into_problem_response();
    }

    let import = match db
        .query_row(
            "SELECT source, dry_run, checkpoint FROM imports
             WHERE id = ?1 AND user_id = ?2",
            rusqlite::params![import_id, user.id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)? != 0,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()
    {
        Ok(Some(import)) => import,
        Ok(None) => return ApiError::NotFound.into_problem_response(),
        Err(_) => return ApiError::Internal.into_problem_response(),
    };
    let (source, dry_run, checkpoint) = import;
    if !matches!(source.as_str(), "lastfm" | "librefm") {
        return ApiError::BadRequest("only remote imports can be resumed".into())
            .into_problem_response();
    }
    let Some(checkpoint) = checkpoint else {
        return ApiError::BadRequest("this import has no resumable checkpoint".into())
            .into_problem_response();
    };
    let progress = match serde_json::from_str::<ImportProgress>(&checkpoint) {
        Ok(progress) if progress.total_pages > 0 && progress.page <= progress.total_pages => {
            progress
        }
        _ => return ApiError::Internal.into_problem_response(),
    };
    let username = credentials.username.trim();
    if username.is_empty() {
        return ApiError::BadRequest(format!("{source} needs a username")).into_problem_response();
    }
    let api_key = credentials
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if source == "lastfm" && api_key.is_none() {
        return ApiError::BadRequest("lastfm needs an API key".into()).into_problem_response();
    }
    if username.len() > 255 || api_key.is_some_and(|key| key.len() > 512) {
        return ApiError::BadRequest("provider credentials are too long".into())
            .into_problem_response();
    }
    let base_url = match provider_base_url(&source, None) {
        Ok(url) => url,
        Err(error) => return error.into_problem_response(),
    };

    let active_for_user: i64 = match db.query_row(
        "SELECT COUNT(*) FROM imports WHERE user_id = ?1 AND status IN ('pending', 'running')",
        rusqlite::params![user.id],
        |row| row.get(0),
    ) {
        Ok(count) => count,
        Err(_) => return ApiError::Internal.into_problem_response(),
    };
    let active_total: i64 = match db.query_row(
        "SELECT COUNT(*) FROM imports WHERE status IN ('pending', 'running')",
        [],
        |row| row.get(0),
    ) {
        Ok(count) => count,
        Err(_) => return ApiError::Internal.into_problem_response(),
    };
    if active_for_user > 0 || active_total >= MAX_ACTIVE_REMOTE_IMPORTS {
        return import_conflict_response();
    }
    match social::resume_failed_import(&db, &import_id, &user.id) {
        Ok(true) => {}
        Ok(false) => return import_conflict_response(),
        Err(error) => return ApiError::from(error).into_problem_response(),
    }
    drop(db);

    let task_api_key = if source == "lastfm" {
        api_key.map(str::to_string)
    } else {
        None
    };
    let task_state = state.clone();
    let task_import_id = import_id.clone();
    let task_user_id = user.id;
    let task_source = source.clone();
    let task_username = username.to_string();
    tokio::spawn(async move {
        run_remote_import(
            task_state,
            task_import_id,
            task_user_id,
            task_source,
            task_username,
            task_api_key,
            base_url,
            dry_run,
            progress,
        )
        .await;
    });
    (
        axum::http::StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "import_id": import_id,
            "source": source,
            "status": "pending",
        })),
    )
        .into_response()
}

fn persist_remote_import(
    state: &AppState,
    import_id: &str,
    status: &str,
    progress: &ImportProgress,
    report: &serde_json::Value,
) -> Result<bool, String> {
    let checkpoint = serde_json::to_string(progress).map_err(|e| e.to_string())?;
    let report = serde_json::to_string(report).map_err(|e| e.to_string())?;
    let db = state.lock_db().map_err(|e| e.to_string())?;
    social::update_active_import(&db, import_id, status, Some(&checkpoint), Some(&report))
        .map_err(|e| e.to_string())
}

fn fail_remote_import(
    state: &AppState,
    import_id: &str,
    progress: &ImportProgress,
    report: &resonance_sync::importers::ImportReport,
    error: String,
) {
    let report = serde_json::json!({
        "inserted": report.inserted,
        "duplicates": report.duplicates,
        "skipped": report.skipped,
        "error": error,
    });
    match persist_remote_import(state, import_id, "failed", progress, &report) {
        Ok(_) => {}
        Err(persist_error) => {
            eprintln!("could not mark import {import_id} as failed: {persist_error}");
        }
    }
}

fn import_is_active(
    db: &rusqlite::Connection,
    import_id: &str,
    user_id: &str,
) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM imports
            WHERE id = ?1 AND user_id = ?2 AND status IN ('pending', 'running')
        )",
        rusqlite::params![import_id, user_id],
        |row| row.get(0),
    )
    .map_err(|error| error.to_string())
}

/// Outcome of ingesting one fetched history page.
enum PageOutcome {
    /// Ingested and checkpointed; more pages remain.
    Continue,
    /// Ingested and checkpointed; the import is complete.
    Done,
    /// The import was cancelled or superseded; stop quietly.
    Cancelled,
}

/// Ingest one fetched page and checkpoint it. Totals, counters, and the
/// checkpoint advance in page order, so a failed or interrupted import can
/// resume from the last contiguous page.
#[allow(clippy::too_many_arguments)]
fn ingest_fetched_page(
    state: &AppState,
    import_id: &str,
    user_id: &str,
    dry_run: bool,
    page: u32,
    fetched: &resonance_sync::importers::LastfmPage,
    progress: &mut ImportProgress,
    report: &mut resonance_sync::importers::ImportReport,
) -> Result<PageOutcome, String> {
    use resonance_sync::importers;
    progress.total_pages = fetched.total_pages;
    if fetched.total_tracks.is_some() {
        progress.total_tracks = fetched.total_tracks;
    }
    let fetched_count = fetched.drafts.len() as u64;
    let page_report = match state.lock_db() {
        Ok(db) => match import_is_active(&db, import_id, user_id) {
            Ok(true) => importers::ingest_drafts(&db, user_id, &fetched.drafts, dry_run)
                .map_err(|error| error.to_string()),
            Ok(false) => return Ok(PageOutcome::Cancelled),
            Err(error) => Err(error),
        },
        Err(error) => Err(error.to_string()),
    };
    let page_report = page_report?;
    progress.page = page;
    progress.processed += fetched_count;
    progress.inserted += page_report.inserted;
    progress.duplicates += page_report.duplicates;
    progress.skipped += page_report.skipped;
    report.inserted += page_report.inserted;
    report.duplicates += page_report.duplicates;
    report.skipped += page_report.skipped;
    let is_complete = page >= progress.total_pages;
    let status = if is_complete { "completed" } else { "running" };
    let report_json = serde_json::json!({
        "inserted": report.inserted,
        "duplicates": report.duplicates,
        "skipped": report.skipped,
    });
    match persist_remote_import(state, import_id, status, progress, &report_json) {
        Ok(true) => {}
        Ok(false) => return Ok(PageOutcome::Cancelled),
        Err(error) => return Err(error),
    }
    Ok(if is_complete {
        PageOutcome::Done
    } else {
        PageOutcome::Continue
    })
}

/// Fetch one history page: thin wrapper so parallel tasks share one call site.
async fn fetch_history_page(
    client: reqwest::Client,
    base_url: &'static str,
    username: String,
    api_key: Option<String>,
    source: String,
    page: u32,
) -> Result<(u32, resonance_sync::importers::LastfmPage), resonance_sync::importers::ImportError>
{
    resonance_sync::importers::fetch_lastfm_page(
        &client,
        base_url,
        &username,
        api_key.as_deref(),
        page,
        &source,
    )
    .await
    .map(|fetched| (page, fetched))
}

/// Inclusive end of the next parallel fetch chunk: `page` is the last
/// checkpointed page, `total_pages` the known total. Callers guarantee
/// `page < total_pages`, so the chunk always holds at least page + 1.
fn chunk_end(page: u32, total_pages: u32) -> u32 {
    page
        .saturating_add(REMOTE_IMPORT_FETCH_CONCURRENCY)
        .min(total_pages)
}

async fn run_remote_import(
    state: AppState,
    import_id: String,
    user_id: String,
    source: String,
    username: String,
    api_key: Option<String>,
    base_url: &'static str,
    dry_run: bool,
    mut progress: ImportProgress,
) {
    use resonance_sync::importers::ImportReport;

    let mut report = ImportReport {
        inserted: progress.inserted,
        duplicates: progress.duplicates,
        skipped: progress.skipped,
    };
    let report_json = serde_json::json!({
        "inserted": report.inserted,
        "duplicates": report.duplicates,
        "skipped": report.skipped,
    });
    match persist_remote_import(&state, &import_id, "running", &progress, &report_json) {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            fail_remote_import(&state, &import_id, &progress, &report, error);
            return;
        }
    }

    let client = match reqwest::Client::builder()
        .timeout(REMOTE_IMPORT_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            fail_remote_import(&state, &import_id, &progress, &report, error.to_string());
            return;
        }
    };

    if progress.page >= progress.total_pages {
        let report_json = serde_json::json!({
            "inserted": report.inserted,
            "duplicates": report.duplicates,
            "skipped": report.skipped,
        });
        if let Err(error) =
            persist_remote_import(&state, &import_id, "completed", &progress, &report_json)
        {
            fail_remote_import(&state, &import_id, &progress, &report, error);
        }
        return;
    }

    // Fetch the next page on its own first: a fresh import learns the real
    // total here, and a resumed one refreshes a possibly stale total before
    // fanning out. Fetching beyond the true total would ingest empty pages
    // and corrupt the contiguous checkpoint, so parallelism starts only once
    // total_pages is known fresh.
    let mut page = progress.page.saturating_add(1).max(1);
    match fetch_history_page(
        client.clone(),
        base_url,
        username.clone(),
        api_key.clone(),
        source.clone(),
        page,
    )
    .await
    {
        Ok((_, fetched)) => {
            match ingest_fetched_page(
                &state,
                &import_id,
                &user_id,
                dry_run,
                page,
                &fetched,
                &mut progress,
                &mut report,
            ) {
                Ok(PageOutcome::Continue) => {}
                Ok(PageOutcome::Done) | Ok(PageOutcome::Cancelled) => return,
                Err(error) => {
                    fail_remote_import(&state, &import_id, &progress, &report, error);
                    return;
                }
            }
        }
        Err(error) => {
            fail_remote_import(&state, &import_id, &progress, &report, error.to_string());
            return;
        }
    }

    // Fetch the remaining pages in bounded parallel chunks, then ingest each
    // chunk in page order so checkpoints stay contiguous and resume works.
    // The SQLite lock is only held for the short sequential ingests, never
    // across network awaits.
    while page < progress.total_pages {
        let end = chunk_end(page, progress.total_pages);
        let mut fetches = tokio::task::JoinSet::new();
        for next in (page + 1)..=end {
            fetches.spawn(fetch_history_page(
                client.clone(),
                base_url,
                username.clone(),
                api_key.clone(),
                source.clone(),
                next,
            ));
        }
        let mut fetched_pages = Vec::with_capacity((end - page) as usize);
        let mut fetch_error: Option<String> = None;
        while let Some(joined) = fetches.join_next().await {
            match joined {
                Ok(Ok((fetched_page, fetched))) => fetched_pages.push((fetched_page, fetched)),
                Ok(Err(error)) => {
                    fetch_error = Some(error.to_string());
                    break;
                }
                Err(join_error) => {
                    fetch_error = Some(join_error.to_string());
                    break;
                }
            }
        }
        if let Some(error) = fetch_error {
            fail_remote_import(&state, &import_id, &progress, &report, error);
            return;
        }
        fetched_pages.sort_by_key(|(fetched_page, _)| *fetched_page);
        for (fetched_page, fetched) in &fetched_pages {
            match ingest_fetched_page(
                &state,
                &import_id,
                &user_id,
                dry_run,
                *fetched_page,
                fetched,
                &mut progress,
                &mut report,
            ) {
                Ok(PageOutcome::Continue) => {}
                Ok(PageOutcome::Done) | Ok(PageOutcome::Cancelled) => return,
                Err(error) => {
                    fail_remote_import(&state, &import_id, &progress, &report, error);
                    return;
                }
            }
            page = *fetched_page;
        }
        tokio::time::sleep(REMOTE_IMPORT_PAGE_DELAY).await;
    }
}

pub async fn list_imports(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if caller != user.id {
        return ApiError::Forbidden.into_problem_response();
    }
    let stmt = db.prepare(
        "SELECT id, source, status, dry_run, checkpoint, report, created_at FROM imports WHERE user_id = ?1 ORDER BY created_at DESC LIMIT 50",
    ).map_err(|_| ApiError::Internal);
    let mut stmt = match stmt {
        Ok(stmt) => stmt,
        Err(error) => return error.into_problem_response(),
    };
    let mut items = Vec::new();
    let rows = match stmt.query_map(rusqlite::params![user.id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, i64>(6)?,
        ))
    }) {
        Ok(rows) => rows,
        Err(_) => return ApiError::Internal.into_problem_response(),
    };
    for row in rows {
        let row = match row {
            Ok(row) => row,
            Err(_) => return ApiError::Internal.into_problem_response(),
        };
        let progress = match row.4 {
            Some(checkpoint) => match serde_json::from_str::<serde_json::Value>(&checkpoint) {
                Ok(value) => Some(value),
                Err(_) => return ApiError::Internal.into_problem_response(),
            },
            None => None,
        };
        let report = match row.5 {
            Some(report) => match serde_json::from_str::<serde_json::Value>(&report) {
                Ok(value) => Some(value),
                Err(_) => return ApiError::Internal.into_problem_response(),
            },
            None => None,
        };
        items.push(serde_json::json!({
            "id": row.0,
            "source": row.1,
            "status": row.2,
            "dry_run": row.3 != 0,
            "progress": progress,
            "report": report,
            "created_at": row.6,
        }));
    }
    Json(serde_json::json!({ "items": items })).into_response()
}

/// Build a fan-out payload and enqueue to the user's destinations.
#[allow(clippy::too_many_arguments)]
pub fn fanout_listen(
    conn: &rusqlite::Connection,
    user_id: &str,
    listen_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    listened_at: i64,
    source: &str,
    private: bool,
) {
    resonance_sync::delivery::fanout(
        conn,
        user_id,
        &serde_json::json!({
            "id": listen_id,
            "artist": artist,
            "track": track,
            "album": album,
            "listened_at": listened_at,
            "source": source,
            "private": private,
        }),
    );
}

pub async fn export_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let format = q.get("format").map(|s| s.as_str()).unwrap_or("jsonl");
    match resonance_sync::exporters::export(&db, &user.username, &user.id, format) {
        Ok((body, ctype)) => ([("content-type", ctype)], body).into_response(),
        Err(e) => ApiError::BadRequest(e.to_string()).into_problem_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{chunk_end, provider_base_url, REMOTE_IMPORT_FETCH_CONCURRENCY};

    #[test]
    fn remote_import_urls_are_limited_to_the_selected_provider() {
        assert_eq!(
            provider_base_url("lastfm", None).unwrap(),
            "https://ws.audioscrobbler.com"
        );
        assert_eq!(
            provider_base_url("librefm", Some("https://libre.fm/")).unwrap(),
            "https://libre.fm"
        );
        assert!(provider_base_url("lastfm", Some("http://ws.audioscrobbler.com")).is_err());
        assert!(provider_base_url("lastfm", Some("https://127.0.0.1")).is_err());
        assert!(provider_base_url("librefm", Some("https://libre.fm.attacker.example")).is_err());
    }

    struct MockHistory {
        current: std::sync::atomic::AtomicUsize,
        max: std::sync::atomic::AtomicUsize,
        pages: u32,
        per_page: u32,
        delay_ms: u64,
    }

    async fn mock_recent_tracks(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<MockHistory>>,
        axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
    ) -> axum::Json<serde_json::Value> {
        use std::sync::atomic::Ordering;
        let in_flight = mock.current.fetch_add(1, Ordering::SeqCst) + 1;
        mock.max.fetch_max(in_flight, Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(mock.delay_ms)).await;
        let page: u32 = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
        let tracks: Vec<serde_json::Value> = (0..mock.per_page)
            .map(|i| {
                let n = (page - 1) * mock.per_page + i;
                serde_json::json!({
                    "artist": {"#text": format!("Parallel Artist {n}")},
                    "name": format!("Parallel Track {n}"),
                    "album": {"#text": ""},
                    "date": {"uts": format!("{}", 1_700_000_000 + n as i64)},
                })
            })
            .collect();
        mock.current.fetch_sub(1, Ordering::SeqCst);
        axum::Json(serde_json::json!({
            "recenttracks": {
                "@attr": {
                    "totalPages": mock.pages.to_string(),
                    "total": (mock.pages * mock.per_page).to_string(),
                },
                "track": tracks,
            }
        }))
    }

    #[tokio::test]
    async fn parallel_import_ingests_every_page_once() {
        use crate::state::{AppState, ResConfig};
        use resonance_db::{open, social, users};

        const PAGES: u32 = 11;
        const PER_PAGE: u32 = 2;
        let mock = std::sync::Arc::new(MockHistory {
            current: std::sync::atomic::AtomicUsize::new(0),
            max: std::sync::atomic::AtomicUsize::new(0),
            pages: PAGES,
            per_page: PER_PAGE,
            delay_ms: 100,
        });
        let app = axum::Router::new()
            .route("/2.0/", axum::routing::get(mock_recent_tracks))
            .with_state(mock.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base_url: &'static str =
            Box::leak(format!("http://127.0.0.1:{port}").into_boxed_str());

        let state = AppState::new(open(":memory:").unwrap(), ResConfig::default());
        let user_id = {
            let db = state.lock_db().unwrap();
            let user = users::create_user(&db, "parallelimport", "Parallel Import", "password123", "user")
                .unwrap();
            social::create_import(&db, &user.id, "lastfm", false).unwrap();
            user.id
        };
        let import_id: String = {
            let db = state.lock_db().unwrap();
            db.query_row("SELECT id FROM imports", [], |r| r.get(0)).unwrap()
        };

        super::run_remote_import(
            state.clone(),
            import_id.clone(),
            user_id.clone(),
            "lastfm".to_string(),
            "mockuser".to_string(),
            None,
            base_url,
            false,
            super::ImportProgress {
                total_pages: 1,
                ..Default::default()
            },
        )
        .await;

        let db = state.lock_db().unwrap();
        let status: String = db
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                rusqlite::params![import_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "completed");
        let inserted: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM listens WHERE user_id = ?1",
                rusqlite::params![user_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(inserted, (PAGES * PER_PAGE) as i64);
        assert!(
            mock.max.load(std::sync::atomic::Ordering::SeqCst) > 1,
            "expected overlapping page fetches"
        );
    }

    #[test]
    fn parallel_chunks_cover_every_page_exactly_once() {
        // Simulate chunking over several totals: every page after the first
        // must appear in exactly one chunk, in order.
        for total in [1u32, 2, 5, 6, 7, 12, 200] {
            let mut covered: Vec<u32> = Vec::new();
            let mut page = 1u32;
            while page < total {
                let end = chunk_end(page, total);
                assert!(end > page && end <= total, "bad chunk {page}..={end} of {total}");
                assert!(
                    end - page <= REMOTE_IMPORT_FETCH_CONCURRENCY,
                    "chunk exceeds concurrency bound"
                );
                covered.extend((page + 1)..=end);
                page = end;
            }
            let expected: Vec<u32> = (2..=total).collect();
            assert_eq!(covered, expected, "pages missed or duplicated for total={total}");
        }
    }
}
