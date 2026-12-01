//! User + credential repositories (SPEC §9).
//!
//! Portable SQL (`$N` placeholders, `ON CONFLICT`, no SQLite-only
//! functions) shared by the Solo (SQLite) and Community/Public (Postgres)
//! profiles. All functions are async and take `&Db`; multi-write paths use
//! one transaction instead of the old global mutex.

use chrono::Utc;
use resonance_core::auth;
use sqlx::Row;
use uuid::Uuid;

use crate::{db::Db, DbError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrivacyDomain {
    Profile,
    History,
    NowPlaying,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeletionCategory {
    Listening,
    Social,
    Credentials,
    Integrations,
    EntireAccount,
}

pub struct UserRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub password_hash: String,
    pub role: String,
    pub scrobble_count: i64,
    pub phase: String,
    pub privacy_profile: i64,
    pub privacy_history: i64,
    pub privacy_nowplaying: i64,
    pub suspended_at: Option<i64>,
    /// `None` = pending approval: the account cannot authenticate yet.
    pub approved_at: Option<i64>,
}

/// Persisted appearance customization (SPEC §9, settings panel).
/// `background_url` is only ever an https:// URL (or None): video uploads
/// live in the browser's IndexedDB and image data-URLs stay local, so they
/// are never written here.
#[derive(Clone, Debug, Default)]
pub struct AppearanceRow {
    pub font: String,
    pub font_provider: String,
    pub background_url: Option<String>,
    pub background_kind: String,
    pub background_dim: i64,
    pub card_transparency: i64,
    pub align: String,
}

pub struct AdminAccountRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub created_at: i64,
    pub suspended_at: Option<i64>,
    pub approved_at: Option<i64>,
}

fn now() -> i64 {
    Utc::now().timestamp()
}

/// True for unique-violation errors on either backend (SQLite 2067,
/// Postgres 23505).
fn is_conflict(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == "2067" || c == "23505")
}

/// All web sessions belonging to a user, found by parsing the stored login
/// payload in Rust (portable; the old `json_extract` was SQLite-only).
async fn web_session_ids_for_user(db: &Db, user_id: &str) -> Result<Vec<String>, DbError> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, data FROM web_sessions")
        .fetch_all(db.pool())
        .await?;
    let mut ids = Vec::new();
    for (id, data) in rows {
        let owned = serde_json::from_str::<serde_json::Value>(&data)
            .ok()
            .and_then(|v| v.pointer("/axum-login.data/user_id").cloned())
            .and_then(|v| v.as_str().map(str::to_string));
        if owned.as_deref() == Some(user_id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

async fn delete_web_sessions_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    _user_id: &str,
    session_ids: &[String],
) -> Result<(), DbError> {
    for id in session_ids {
        sqlx::query("DELETE FROM web_sessions WHERE id = $1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub async fn create_user(
    db: &Db,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
) -> Result<UserRow, DbError> {
    create_user_with_avatar(db, username, display_name, password, role, None).await
}

pub async fn create_user_with_avatar(
    db: &Db,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
    avatar: Option<&str>,
) -> Result<UserRow, DbError> {
    let id = Uuid::now_v7().to_string();
    let hash = auth::hash_password(password).map_err(|e| DbError::Auth(e.to_string()))?;
    let ts = now();
    // New accounts start approved; the registration endpoint marks them
    // pending afterwards when the instance requires approval.
    let res = sqlx::query(
        "INSERT INTO users (id, username, display_name, avatar, password_hash, role, created_at, approved_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(username)
    .bind(display_name)
    .bind(avatar)
    .bind(hash)
    .bind(role)
    .bind(ts)
    .bind(ts)
    .execute(db.pool())
    .await;
    match res {
        Ok(_) => find_user_by_id(db, &id).await,
        Err(e) if is_conflict(&e) => Err(DbError::Conflict),
        Err(e) => Err(DbError::Sqlx(e)),
    }
}

/// Update the self-service profile fields. `avatar` is a patch: `None`
/// keeps the current picture, `Some(None)` removes it, `Some(Some(url))`
/// replaces it.
#[allow(clippy::too_many_arguments)]
pub async fn update_profile(
    db: &Db,
    user_id: &str,
    username: Option<&str>,
    display_name: Option<&str>,
    avatar: Option<Option<&str>>,
    privacy_profile: Option<i64>,
    privacy_history: Option<i64>,
    privacy_nowplaying: Option<i64>,
) -> Result<UserRow, DbError> {
    let current = find_user_by_id(db, user_id).await?;
    let picture: Option<String> = match avatar {
        Some(next) => next.map(str::to_string),
        None => current.avatar.clone(),
    };
    let res = sqlx::query(
        "UPDATE users SET username = $1, display_name = $2, avatar = $3,
             privacy_profile = $4, privacy_history = $5, privacy_nowplaying = $6
         WHERE id = $7",
    )
    .bind(username.unwrap_or(&current.username))
    .bind(display_name.unwrap_or(&current.display_name))
    .bind(picture)
    .bind(privacy_profile.unwrap_or(current.privacy_profile))
    .bind(privacy_history.unwrap_or(current.privacy_history))
    .bind(privacy_nowplaying.unwrap_or(current.privacy_nowplaying))
    .bind(user_id)
    .execute(db.pool())
    .await;
    match res {
        Ok(_) => {}
        Err(e) if is_conflict(&e) => return Err(DbError::Conflict),
        Err(e) => return Err(DbError::Sqlx(e)),
    }
    find_user_by_id(db, user_id).await
}

/// Read persisted appearance customization for a user.
pub async fn get_appearance(db: &Db, user_id: &str) -> Result<AppearanceRow, DbError> {
    type AppearanceRowRaw = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<String>,
    );
    let row: Option<AppearanceRowRaw> = sqlx::query_as(
        "SELECT appearance_font, appearance_font_provider, appearance_background_url,
                appearance_background_kind, appearance_background_dim,
                appearance_card_transparency, appearance_align
         FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    row.map(
        |(
            font,
            font_provider,
            background_url,
            background_kind,
            background_dim,
            card_transparency,
            align,
        )| AppearanceRow {
            font: font.unwrap_or_default(),
            font_provider: font_provider.unwrap_or_else(|| "coollabs".into()),
            background_url,
            background_kind: background_kind.unwrap_or_else(|| "image".into()),
            background_dim: background_dim.unwrap_or(60),
            card_transparency: card_transparency.unwrap_or(0),
            align: align.unwrap_or_else(|| "center".into()),
        },
    )
    .ok_or(DbError::NotFound)
}

/// Patch persisted appearance customization. `None` keeps the current value;
/// `Some(None)` clears the background URL, `Some(Some(url))` replaces it.
#[allow(clippy::too_many_arguments)]
pub async fn update_appearance(
    db: &Db,
    user_id: &str,
    font: Option<&str>,
    font_provider: Option<&str>,
    background_url: Option<Option<&str>>,
    background_kind: Option<&str>,
    background_dim: Option<i64>,
    card_transparency: Option<i64>,
    align: Option<&str>,
) -> Result<AppearanceRow, DbError> {
    let current = get_appearance(db, user_id).await?;
    let next_url: Option<String> = match background_url {
        Some(next) => next.map(str::to_string),
        None => current.background_url.clone(),
    };
    sqlx::query(
        "UPDATE users SET appearance_font = $1, appearance_font_provider = $2,
             appearance_background_url = $3, appearance_background_kind = $4,
             appearance_background_dim = $5, appearance_card_transparency = $6,
             appearance_align = $7
         WHERE id = $8",
    )
    .bind(font.unwrap_or(&current.font))
    .bind(font_provider.unwrap_or(&current.font_provider))
    .bind(next_url)
    .bind(background_kind.unwrap_or(&current.background_kind))
    .bind(background_dim.unwrap_or(current.background_dim))
    .bind(card_transparency.unwrap_or(current.card_transparency))
    .bind(align.unwrap_or(&current.align))
    .bind(user_id)
    .execute(db.pool())
    .await?;
    get_appearance(db, user_id).await
}

pub async fn find_user_by_id(db: &Db, id: &str) -> Result<UserRow, DbError> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count,
                phase, privacy_profile, privacy_history, privacy_nowplaying, suspended_at,
                approved_at
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db.pool())
    .await?;
    row.map(row_user).transpose()?.ok_or(DbError::NotFound)
}

/// Username/display-name substring search for people discovery. Only
/// active (approved, unsuspended) accounts match; per-viewer privacy is
/// enforced by the caller via `can_view_user`.
pub struct UserSearchRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub role: String,
}

pub async fn search_users(db: &Db, query: &str, limit: i64) -> Result<Vec<UserSearchRow>, DbError> {
    // Escape LIKE metacharacters so a literal % or _ can't widen the
    // match. Lowered both sides: Postgres LIKE is case-sensitive.
    let esc = query
        .trim()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let like = format!("%{esc}%");
    let rows: Vec<(String, String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT id, username, display_name, avatar, role FROM users
         WHERE approved_at IS NOT NULL AND suspended_at IS NULL
           AND (lower(username) LIKE lower($1) ESCAPE '\\'
                OR lower(display_name) LIKE lower($1) ESCAPE '\\')
         ORDER BY username LIMIT $2",
    )
    .bind(&like)
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, username, display_name, avatar, role)| UserSearchRow {
            id,
            username,
            display_name,
            avatar,
            role,
        })
        .collect())
}

pub async fn find_user_by_name(db: &Db, username: &str) -> Result<UserRow, DbError> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count,
                phase, privacy_profile, privacy_history, privacy_nowplaying, suspended_at,
                approved_at
         FROM users WHERE lower(username) = lower($1)",
    )
    .bind(username)
    .fetch_optional(db.pool())
    .await?;
    row.map(row_user).transpose()?.ok_or(DbError::NotFound)
}

fn row_user(r: sqlx::any::AnyRow) -> Result<UserRow, DbError> {
    Ok(UserRow {
        id: r.try_get(0)?,
        username: r.try_get(1)?,
        display_name: r.try_get(2)?,
        avatar: r.try_get(3)?,
        password_hash: r.try_get(4)?,
        role: r.try_get(5)?,
        scrobble_count: r.try_get(6)?,
        phase: r.try_get(7)?,
        privacy_profile: r.try_get(8)?,
        privacy_history: r.try_get(9)?,
        privacy_nowplaying: r.try_get(10)?,
        suspended_at: r.try_get(11)?,
        approved_at: r.try_get(12)?,
    })
}

/// An account is active when it is neither suspended nor awaiting approval.
/// Gates every credential-issuing path (sessions, PATs, app passwords,
/// API keys).
pub async fn is_active_user(db: &Db, user_id: &str) -> Result<bool, DbError> {
    let active: i64 = sqlx::query_scalar(
        "SELECT CASE WHEN EXISTS(
            SELECT 1 FROM users WHERE id = $1 AND suspended_at IS NULL AND approved_at IS NOT NULL
         ) THEN 1 ELSE 0 END",
    )
    .bind(user_id)
    .fetch_one(db.pool())
    .await?;
    Ok(active != 0)
}

pub async fn can_view_user(
    db: &Db,
    viewer_id: &str,
    target_id: &str,
    domain: PrivacyDomain,
) -> Result<bool, DbError> {
    let target_suspended_at: Option<Option<i64>> =
        sqlx::query_scalar("SELECT suspended_at FROM users WHERE id = $1")
            .bind(target_id)
            .fetch_optional(db.pool())
            .await?;
    let Some(None) = target_suspended_at else {
        return Ok(false);
    };
    if viewer_id == target_id {
        return Ok(true);
    }

    let blocked: i64 = sqlx::query_scalar(
        "SELECT CASE WHEN EXISTS(
            SELECT 1 FROM blocks
            WHERE (blocker_id = $1 AND blocked_id = $2)
               OR (blocker_id = $2 AND blocked_id = $1)
        ) THEN 1 ELSE 0 END",
    )
    .bind(viewer_id)
    .bind(target_id)
    .fetch_one(db.pool())
    .await?;
    if blocked != 0 {
        return Ok(false);
    }

    let privacy: i64 = sqlx::query_scalar(match domain {
        PrivacyDomain::Profile => "SELECT privacy_profile FROM users WHERE id = $1",
        PrivacyDomain::History => "SELECT privacy_history FROM users WHERE id = $1",
        PrivacyDomain::NowPlaying => "SELECT privacy_nowplaying FROM users WHERE id = $1",
    })
    .bind(target_id)
    .fetch_one(db.pool())
    .await?;
    match privacy {
        0 => Ok(true),
        1 => {
            let follows: i64 = sqlx::query_scalar(
                "SELECT CASE WHEN EXISTS(
                    SELECT 1 FROM follows WHERE follower_id = $1 AND followed_id = $2
                 ) THEN 1 ELSE 0 END",
            )
            .bind(viewer_id)
            .bind(target_id)
            .fetch_one(db.pool())
            .await?;
            Ok(follows != 0)
        }
        2 => {
            let mutual: i64 = sqlx::query_scalar(
                "SELECT CASE WHEN EXISTS(
                    SELECT 1 FROM follows f1 JOIN follows f2
                      ON f2.follower_id = f1.followed_id AND f2.followed_id = f1.follower_id
                    WHERE f1.follower_id = $1 AND f1.followed_id = $2
                ) THEN 1 ELSE 0 END",
            )
            .bind(viewer_id)
            .bind(target_id)
            .fetch_one(db.pool())
            .await?;
            Ok(mutual != 0)
        }
        _ => Ok(false),
    }
}

pub async fn can_view_publicly(
    db: &Db,
    target_id: &str,
    domain: PrivacyDomain,
) -> Result<bool, DbError> {
    let privacy_column = match domain {
        PrivacyDomain::Profile => "privacy_profile",
        PrivacyDomain::History => "privacy_history",
        PrivacyDomain::NowPlaying => "privacy_nowplaying",
    };
    // Audited: column is a hardcoded match arm above, never user input.
    let row: Option<(Option<i64>, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT suspended_at, {privacy_column} FROM users WHERE id = $1"
    )))
    .bind(target_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(matches!(row, Some((None, 0))))
}

pub async fn list_admin_accounts(db: &Db) -> Result<Vec<AdminAccountRow>, DbError> {
    type AdminAccountRowRaw = (
        String,
        String,
        String,
        String,
        i64,
        Option<i64>,
        Option<i64>,
    );
    let rows: Vec<AdminAccountRowRaw> = sqlx::query_as(
        "SELECT id, username, display_name, role, created_at, suspended_at, approved_at
         FROM users ORDER BY lower(username)",
    )
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, username, display_name, role, created_at, suspended_at, approved_at)| {
                AdminAccountRow {
                    id,
                    username,
                    display_name,
                    role,
                    created_at,
                    suspended_at,
                    approved_at,
                }
            },
        )
        .collect())
}

/// Accounts waiting for signup approval, oldest first.
pub async fn pending_admin_accounts(db: &Db) -> Result<Vec<AdminAccountRow>, DbError> {
    Ok(list_admin_accounts(db)
        .await?
        .into_iter()
        .filter(|a| a.approved_at.is_none())
        .collect())
}

/// Number of approved admins who can still sign in. Guards role, approval,
/// and deletion changes against removing the last one.
async fn active_admin_count_tx(tx: &mut sqlx::Transaction<'_, sqlx::Any>) -> Result<i64, DbError> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM users
         WHERE role = 'admin' AND suspended_at IS NULL AND approved_at IS NOT NULL",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(DbError::Sqlx)
}

/// The main admin: the earliest-created admin account. Only this account may
/// promote, demote, or delete other admins. If it was ever removed through
/// direct database access, the next-earliest admin takes over.
pub async fn main_admin_id(db: &Db) -> Result<Option<String>, DbError> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT id FROM users WHERE role = 'admin' ORDER BY created_at, id LIMIT 1",
    )
    .fetch_optional(db.pool())
    .await
    .map(|row| row.flatten())
    .map_err(DbError::Sqlx)
}

/// Approve a pending signup (or re-approve).
pub async fn approve_user(db: &Db, user_id: &str) -> Result<UserRow, DbError> {
    sqlx::query("UPDATE users SET approved_at = COALESCE(approved_at, $1) WHERE id = $2")
        .bind(now())
        .bind(user_id)
        .execute(db.pool())
        .await?;
    find_user_by_id(db, user_id).await
}

/// Mark a fresh signup as pending (clears the approved stamp set at creation).
pub async fn mark_pending(db: &Db, user_id: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE users SET approved_at = NULL WHERE id = $1")
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Approve or unapprove an account (admin panel). Unapproving your own
/// account or the last active admin is refused: it would lock the instance
/// out of its own admin panel.
pub async fn set_approval(
    db: &Db,
    actor_id: &str,
    user_id: &str,
    approved: bool,
) -> Result<UserRow, DbError> {
    let web_ids = web_session_ids_for_user(db, user_id).await?;
    let mut tx = db.pool().begin().await?;
    let target = find_user_by_id_tx(&mut tx, user_id).await?;
    if !approved {
        if actor_id == user_id {
            return Err(DbError::Auth("cannot unapprove your own account".into()));
        }
        if target.role == "admin"
            && target.approved_at.is_some()
            && target.suspended_at.is_none()
            && active_admin_count_tx(&mut tx).await? <= 1
        {
            return Err(DbError::Conflict);
        }
    }
    let ts: Option<i64> = approved.then(now);
    sqlx::query("UPDATE users SET approved_at = $1 WHERE id = $2")
        .bind(ts)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    if !approved {
        // Pending accounts hold no valid credentials.
        revoke_all_sessions_tx(&mut tx, user_id).await?;
        delete_web_sessions_tx(&mut tx, user_id, &web_ids).await?;
    }
    tx.commit().await?;
    find_user_by_id(db, user_id).await
}

async fn find_user_by_id_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    id: &str,
) -> Result<UserRow, DbError> {
    let row: Option<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count,
                phase, privacy_profile, privacy_history, privacy_nowplaying, suspended_at,
                approved_at
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    row.map(row_user).transpose()?.ok_or(DbError::NotFound)
}

/// Change an account's role (admin panel). Self-changes and demoting the last
/// active admin are refused.
pub async fn set_role(
    db: &Db,
    actor_id: &str,
    user_id: &str,
    role: &str,
) -> Result<UserRow, DbError> {
    if role != "admin" && role != "user" {
        return Err(DbError::Auth("role must be admin or user".into()));
    }
    let mut tx = db.pool().begin().await?;
    let target = find_user_by_id_tx(&mut tx, user_id).await?;
    if actor_id == user_id {
        return Err(DbError::Auth("cannot change your own role".into()));
    }
    if target.role == "admin"
        && role != "admin"
        && target.suspended_at.is_none()
        && active_admin_count_tx(&mut tx).await? <= 1
    {
        return Err(DbError::Conflict);
    }
    sqlx::query("UPDATE users SET role = $1 WHERE id = $2")
        .bind(role)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    find_user_by_id(db, user_id).await
}

/// Permanently delete an account and all its data (admin panel, e.g.
/// declining a signup). Self-deletion and deleting the last active admin
/// are refused; use the self-service deletion flow for your own account.
pub async fn delete_account(db: &Db, actor_id: &str, user_id: &str) -> Result<(), DbError> {
    let web_ids = web_session_ids_for_user(db, user_id).await?;
    let mut tx = db.pool().begin().await?;
    let target = find_user_by_id_tx(&mut tx, user_id).await?;
    if actor_id == user_id {
        return Err(DbError::Auth("cannot delete your own account here".into()));
    }
    if target.role == "admin"
        && target.suspended_at.is_none()
        && target.approved_at.is_some()
        && active_admin_count_tx(&mut tx).await? <= 1
    {
        return Err(DbError::Conflict);
    }
    delete_web_sessions_tx(&mut tx, user_id, &web_ids).await?;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Revoke every session for a user (admin panel: sign them out everywhere).
/// Returns the number of sessions revoked.
pub async fn revoke_all_sessions(db: &Db, user_id: &str) -> Result<usize, DbError> {
    let n = sqlx::query(
        "UPDATE sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n as usize)
}

async fn revoke_all_sessions_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    user_id: &str,
) -> Result<(), DbError> {
    sqlx::query("UPDATE sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL")
        .bind(now())
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn set_suspended(
    db: &Db,
    actor_id: &str,
    user_id: &str,
    suspended: bool,
) -> Result<(), DbError> {
    let mut tx = db.pool().begin().await?;
    let target = find_user_by_id_tx(&mut tx, user_id).await?;
    if suspended && actor_id == user_id {
        return Err(DbError::Auth("cannot suspend your own account".into()));
    }
    if suspended
        && target.role == "admin"
        && target.suspended_at.is_none()
        && active_admin_count_tx(&mut tx).await? <= 1
    {
        return Err(DbError::Conflict);
    }
    let ts: Option<i64> = suspended.then(now);
    sqlx::query("UPDATE users SET suspended_at = $1 WHERE id = $2")
        .bind(ts)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn change_password(
    db: &Db,
    user_id: &str,
    current_password: &str,
    new_password: &str,
) -> Result<(), DbError> {
    // Verify before opening the transaction: hashing is CPU work and the
    // wrong-password path must not touch any rows.
    let user = find_user_by_id(db, user_id).await?;
    auth::verify_password(current_password, &user.password_hash)
        .map_err(|_| DbError::Auth("current password is incorrect".into()))?;
    let hash = auth::hash_password(new_password).map_err(|e| DbError::Auth(e.to_string()))?;
    let web_ids = web_session_ids_for_user(db, user_id).await?;
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
        .bind(&hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    let timestamp = now();
    sqlx::query(
        "UPDATE personal_access_tokens SET revoked_at = $1
         WHERE user_id = $2 AND revoked_at IS NULL",
    )
    .bind(timestamp)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL")
        .bind(timestamp)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM auth_tokens WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    delete_web_sessions_tx(&mut tx, user_id, &web_ids).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete_user_data(
    db: &Db,
    user_id: &str,
    categories: &[DeletionCategory],
) -> Result<(), DbError> {
    let web_ids = web_session_ids_for_user(db, user_id).await?;
    let mut tx = db.pool().begin().await?;
    let user = find_user_by_id_tx(&mut tx, user_id).await?;
    let is_last_active_admin = user.role == "admin"
        && user.suspended_at.is_none()
        && active_admin_count_tx(&mut tx).await? <= 1;
    if categories.contains(&DeletionCategory::EntireAccount) {
        if is_last_active_admin {
            return Err(DbError::Conflict);
        }
        sqlx::query(
            "DELETE FROM delivery_dlq WHERE destination_id IN
             (SELECT id FROM destinations WHERE user_id = $1)",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM aggregate_daily WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM audit_log WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        delete_web_sessions_tx(&mut tx, user_id, &web_ids).await?;
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    }

    if categories.contains(&DeletionCategory::Listening) {
        sqlx::query(
            "UPDATE imports SET status = 'cancelled', report = $1
             WHERE user_id = $2 AND status IN ('pending', 'running')",
        )
        .bind(r#"{"error":"Import cancelled because listening data was deleted"}"#)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM listens WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE users SET scrobble_count = 0, phase = 'cold' WHERE id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        for table in ["loves", "nowplaying", "aggregate_daily"] {
            // Audited: table is a hardcoded literal above, never user input.
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {table} WHERE user_id = $1"
            )))
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        }
        for table in ["recommendation_profiles", "recommendation_cache"] {
            // Audited: table is a hardcoded literal above, never user input.
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {table} WHERE user_id = $1"
            )))
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    if categories.contains(&DeletionCategory::Social) {
        sqlx::query("DELETE FROM follows WHERE follower_id = $1 OR followed_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM blocks WHERE blocker_id = $1 OR blocked_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM notifications WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM user_tags WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    if categories.contains(&DeletionCategory::Credentials) {
        delete_web_sessions_tx(&mut tx, user_id, &web_ids).await?;
        sqlx::query("DELETE FROM auth_tokens WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM personal_access_tokens WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM api_keys WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM app_passwords WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    if categories.contains(&DeletionCategory::Integrations) {
        sqlx::query(
            "DELETE FROM delivery_dlq WHERE destination_id IN
             (SELECT id FROM destinations WHERE user_id = $1)",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM destinations WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM imports WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM oauth_clients WHERE owner_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Mint a single-use auth token (web/desktop flow, 60 min TTL).
/// Unbound until the user approves it (browser step, §4.1 web auth).
pub async fn mint_auth_token(db: &Db, api_key: &str) -> Result<String, DbError> {
    let token = auth::new_token();
    let ts = now();
    sqlx::query(
        "INSERT INTO auth_tokens (token_hash, user_id, api_key, created_at, expires_at)
         VALUES ($1, NULL, $2, $3, $4)",
    )
    .bind(auth::token_hash(&token))
    .bind(api_key)
    .bind(ts)
    .bind(ts + 3600)
    .execute(db.pool())
    .await?;
    Ok(token)
}

/// Bind a token to the approving user (the `cb` browser step).
pub async fn approve_auth_token(db: &Db, token: &str, user_id: &str) -> Result<(), DbError> {
    if !is_active_user(db, user_id).await? {
        return Err(DbError::NotFound);
    }
    let n = sqlx::query(
        "UPDATE auth_tokens SET user_id = $1 WHERE token_hash = $2 AND consumed_at IS NULL",
    )
    .bind(user_id)
    .bind(auth::token_hash(token))
    .execute(db.pool())
    .await?
    .rows_affected();
    if n == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum TokenState {
    Unapproved,
    Gone,
}

/// Consume a token into a session key. The update is conditional and atomic:
/// exactly one concurrent caller wins, consumed/expired tokens read as gone,
/// and never-approved tokens read as unapproved.
pub async fn consume_auth_token(db: &Db, token: &str) -> Result<(String, String), TokenState> {
    let hash = auth::token_hash(token);
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT user_id FROM auth_tokens WHERE token_hash = $1")
            .bind(&hash)
            .fetch_optional(db.pool())
            .await
            .map_err(|_| TokenState::Gone)?;
    let user_id = match row {
        None => return Err(TokenState::Gone),
        Some((None,)) => return Err(TokenState::Unapproved),
        Some((Some(u),)) => u,
    };
    let now_ts = now();
    let row: Option<(String,)> = sqlx::query_as(
        "UPDATE auth_tokens SET consumed_at = $1
         WHERE token_hash = $2 AND consumed_at IS NULL AND expires_at >= $1
           AND EXISTS(
               SELECT 1 FROM users u WHERE u.id = auth_tokens.user_id
                 AND u.suspended_at IS NULL AND u.approved_at IS NOT NULL
           )
         RETURNING api_key",
    )
    .bind(now_ts)
    .bind(&hash)
    .fetch_optional(db.pool())
    .await
    .map_err(|_| TokenState::Gone)?;
    let Some((api_key,)) = row else {
        return Err(TokenState::Gone);
    };
    let sk = auth::new_token();
    sqlx::query(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(auth::token_hash(&sk))
    .bind(&user_id)
    .bind(&api_key)
    .bind(now_ts)
    .execute(db.pool())
    .await
    .map_err(|_| TokenState::Gone)?;
    Ok((user_id, sk))
}

/// Password/mobile login straight to a session key.
pub async fn login_session(db: &Db, user_id: &str, api_key: &str) -> Result<String, DbError> {
    if !is_active_user(db, user_id).await? {
        return Err(DbError::NotFound);
    }
    let sk = auth::new_token();
    sqlx::query(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(auth::token_hash(&sk))
    .bind(user_id)
    .bind(api_key)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(sk)
}

/// Resolve a session key to its user (revocation-checked).
pub async fn user_for_session(db: &Db, sk: &str) -> Result<String, DbError> {
    sqlx::query_scalar::<_, String>(
        "SELECT s.user_id FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.sk_hash = $1 AND s.revoked_at IS NULL AND u.suspended_at IS NULL
           AND u.approved_at IS NOT NULL",
    )
    .bind(auth::token_hash(sk))
    .fetch_optional(db.pool())
    .await?
    .ok_or(DbError::NotFound)
}

pub struct SessionRow {
    pub prefix: String,
    pub client: String,
    pub created_at: i64,
}

pub async fn list_sessions(db: &Db, user_id: &str) -> Result<Vec<SessionRow>, DbError> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT substr(sk_hash, 1, 12), api_key, created_at FROM sessions
         WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(prefix, client, created_at)| SessionRow {
            prefix,
            client,
            created_at,
        })
        .collect())
}

pub async fn revoke_session(db: &Db, user_id: &str, prefix: &str) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE sessions SET revoked_at = $1
         WHERE user_id = $2 AND substr(sk_hash, 1, 12) = $3 AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .bind(prefix)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

pub async fn revoke_login_credential(db: &Db, user_id: &str, token: &str) -> Result<bool, DbError> {
    let token_hash = auth::token_hash(token);
    let revoked_session = sqlx::query(
        "UPDATE sessions SET revoked_at = $1
         WHERE user_id = $2 AND sk_hash = $3 AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .bind(&token_hash)
    .execute(db.pool())
    .await?
    .rows_affected();
    if revoked_session > 0 {
        return Ok(true);
    }
    let n = sqlx::query(
        "UPDATE personal_access_tokens SET revoked_at = $1
         WHERE user_id = $2 AND token_hash = $3 AND label = 'login' AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .bind(&token_hash)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Create an app password; returns the plaintext once (never stored).
pub async fn create_app_password(db: &Db, user_id: &str, label: &str) -> Result<String, DbError> {
    if !is_active_user(db, user_id).await? {
        return Err(DbError::NotFound);
    }
    let pw = auth::new_token();
    sqlx::query(
        "INSERT INTO app_passwords (id, user_id, label, token_hash, md5_verifier, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(user_id)
    .bind(label)
    .bind(auth::token_hash(&pw))
    .bind(auth::app_password_verifier(&pw))
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(pw)
}

/// All active md5 verifiers for a user (AS 1.2 handshake recomputes
/// `md5(verifier + ts)` without ever seeing the password).
pub async fn app_password_verifiers(db: &Db, user_id: &str) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar(
        "SELECT md5_verifier FROM app_passwords WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Find the md5 verifier for an app password by trying all of a user's rows
/// (token hashes are salted by randomness, so compare hashes).
pub async fn md5_verifier_for(
    db: &Db,
    user_id: &str,
    app_password: &str,
) -> Result<String, DbError> {
    let hash = auth::token_hash(app_password);
    sqlx::query_scalar::<_, String>(
        "SELECT p.md5_verifier FROM app_passwords p JOIN users u ON u.id = p.user_id
         WHERE p.user_id = $1 AND p.token_hash = $2 AND p.revoked_at IS NULL
           AND u.suspended_at IS NULL",
    )
    .bind(user_id)
    .bind(&hash)
    .fetch_optional(db.pool())
    .await?
    .ok_or(DbError::NotFound)
}

/// Mint a personal access / ListenBrainz token.
pub async fn mint_pat(
    db: &Db,
    user_id: &str,
    label: &str,
    scopes: &str,
) -> Result<String, DbError> {
    if !is_active_user(db, user_id).await? {
        return Err(DbError::NotFound);
    }
    let token = auth::new_token();
    sqlx::query(
        "INSERT INTO personal_access_tokens (token_hash, user_id, label, scopes, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(auth::token_hash(&token))
    .bind(user_id)
    .bind(label)
    .bind(scopes)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(token)
}

pub struct PatRow {
    pub prefix: String,
    pub label: String,
    pub scopes: String,
    pub created_at: i64,
}

/// List a user's tokens (prefix only — the secret is shown once at mint).
pub async fn list_pats(db: &Db, user_id: &str) -> Result<Vec<PatRow>, DbError> {
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT substr(token_hash, 1, 12), label, scopes, created_at
         FROM personal_access_tokens
         WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(prefix, label, scopes, created_at)| PatRow {
            prefix,
            label,
            scopes,
            created_at,
        })
        .collect())
}

/// Revoke a token by hash prefix.
pub async fn revoke_pat(db: &Db, user_id: &str, prefix: &str) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE personal_access_tokens SET revoked_at = $1
         WHERE user_id = $2 AND token_hash LIKE $3 || '%' AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .bind(prefix)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

pub async fn revoke_login_pats(
    db: &Db,
    user_id: &str,
    current_token_hash: Option<&str>,
) -> Result<(usize, bool), DbError> {
    let current_revoked = if let Some(token_hash) = current_token_hash {
        let found: i64 = sqlx::query_scalar(
            "SELECT CASE WHEN EXISTS(
                SELECT 1 FROM personal_access_tokens
                WHERE user_id = $1 AND token_hash = $2 AND label = 'login'
                  AND revoked_at IS NULL
            ) THEN 1 ELSE 0 END",
        )
        .bind(user_id)
        .bind(token_hash)
        .fetch_one(db.pool())
        .await?;
        found != 0
    } else {
        false
    };
    let count = sqlx::query(
        "UPDATE personal_access_tokens SET revoked_at = $1
         WHERE user_id = $2 AND label = 'login' AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok((count as usize, current_revoked))
}

/// Resolve a PAT to (user, scopes).
pub async fn user_for_pat(db: &Db, token: &str) -> Result<(String, String), DbError> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT p.user_id, p.scopes FROM personal_access_tokens p
         JOIN users u ON u.id = p.user_id
         WHERE p.token_hash = $1 AND p.revoked_at IS NULL AND u.suspended_at IS NULL
           AND u.approved_at IS NOT NULL",
    )
    .bind(auth::token_hash(token))
    .fetch_optional(db.pool())
    .await?
    .ok_or(DbError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, schema};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn user_and_auth_flows() {
        let db = test_db().await;
        let user = create_user(&db, "adarsh", "Adarsh", "s3cret", "user")
            .await
            .unwrap();
        assert!(create_user(&db, "Adarsh", "Dup", "x", "user")
            .await
            .is_err());
        assert_eq!(user.avatar, None);

        // Optional profile picture round-trips, and avatar is patchable.
        let pic = "data:image/jpeg;base64,AAAA";
        let pictured = create_user_with_avatar(&db, "pico", "Pico", "s3cret", "user", Some(pic))
            .await
            .unwrap();
        assert_eq!(pictured.avatar.as_deref(), Some(pic));
        let renamed = update_profile(
            &db,
            &pictured.id,
            None,
            Some("Pico Jr"),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(renamed.display_name, "Pico Jr");
        assert_eq!(renamed.avatar.as_deref(), Some(pic));
        let cleared = update_profile(&db, &pictured.id, None, None, Some(None), None, None, None)
            .await
            .unwrap();
        assert_eq!(cleared.avatar, None);

        let token = mint_auth_token(&db, "key").await.unwrap();
        // Unapproved tokens cannot be consumed (web auth step pending).
        assert_eq!(
            consume_auth_token(&db, &token).await,
            Err(TokenState::Unapproved)
        );
        approve_auth_token(&db, &token, &user.id).await.unwrap();
        let (uid, sk) = consume_auth_token(&db, &token).await.unwrap();
        assert_eq!(uid, user.id);
        assert_eq!(user_for_session(&db, &sk).await.unwrap(), user.id);
        // Single-use: second consume fails.
        assert!(consume_auth_token(&db, &token).await.is_err());

        let pat = mint_pat(&db, &user.id, "lb", "scrobble").await.unwrap();
        let (puser, scopes) = user_for_pat(&db, &pat).await.unwrap();
        assert_eq!(
            (puser.as_str(), scopes.as_str()),
            (user.id.as_str(), "scrobble")
        );

        let pw = create_app_password(&db, &user.id, "vlc").await.unwrap();
        assert!(md5_verifier_for(&db, &user.id, &pw).await.is_ok());
        assert!(md5_verifier_for(&db, &user.id, "nope").await.is_err());
    }

    #[tokio::test]
    async fn sessions_can_be_listed_revoked_and_legacy_login_pats_cleaned_up() {
        let db = test_db().await;
        let user = create_user(&db, "sessions", "Sessions", "password1", "user")
            .await
            .unwrap();
        let first_session = login_session(&db, &user.id, "native").await.unwrap();
        let second_session = login_session(&db, &user.id, "native").await.unwrap();
        assert_eq!(list_sessions(&db, &user.id).await.unwrap().len(), 2);

        let session_prefix = list_sessions(&db, &user.id).await.unwrap()[0]
            .prefix
            .clone();
        assert!(revoke_session(&db, &user.id, &session_prefix)
            .await
            .unwrap());
        assert_eq!(list_sessions(&db, &user.id).await.unwrap().len(), 1);
        assert_ne!(
            user_for_session(&db, &first_session).await.is_ok(),
            user_for_session(&db, &second_session).await.is_ok()
        );

        let logout_session = login_session(&db, &user.id, "native").await.unwrap();
        assert!(revoke_login_credential(&db, &user.id, &logout_session)
            .await
            .unwrap());
        assert!(user_for_session(&db, &logout_session).await.is_err());

        let logout_legacy = mint_pat(&db, &user.id, "login", "*").await.unwrap();
        assert!(revoke_login_credential(&db, &user.id, &logout_legacy)
            .await
            .unwrap());
        assert!(user_for_pat(&db, &logout_legacy).await.is_err());

        let legacy_login = mint_pat(&db, &user.id, "login", "*").await.unwrap();
        let integration = mint_pat(&db, &user.id, "listenbrainz", "scrobble")
            .await
            .unwrap();
        let legacy_hash = auth::token_hash(&legacy_login);
        let (revoked, current_revoked) = revoke_login_pats(&db, &user.id, Some(&legacy_hash))
            .await
            .unwrap();
        assert_eq!(revoked, 1);
        assert!(current_revoked);
        assert!(user_for_pat(&db, &legacy_login).await.is_err());
        assert!(user_for_pat(&db, &integration).await.is_ok());
    }

    #[tokio::test]
    async fn privacy_rules_and_listening_deletion_cancel_imports() {
        let db = test_db().await;
        let owner = create_user(&db, "owner", "Owner", "password1", "admin")
            .await
            .unwrap();
        let target = create_user(&db, "target", "Target", "password1", "user")
            .await
            .unwrap();

        sqlx::query("UPDATE users SET privacy_profile = 3, privacy_history = 1 WHERE id = $1")
            .bind(&target.id)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(
            !can_view_user(&db, &owner.id, &target.id, PrivacyDomain::Profile)
                .await
                .unwrap()
        );
        assert!(
            !can_view_user(&db, &owner.id, &target.id, PrivacyDomain::History)
                .await
                .unwrap()
        );
        sqlx::query(
            "INSERT INTO follows (follower_id, followed_id, created_at) VALUES ($1, $2, $3)",
        )
        .bind(&owner.id)
        .bind(&target.id)
        .bind(now())
        .execute(db.pool())
        .await
        .unwrap();
        assert!(
            can_view_user(&db, &owner.id, &target.id, PrivacyDomain::History)
                .await
                .unwrap()
        );
        sqlx::query("INSERT INTO blocks (blocker_id, blocked_id, created_at) VALUES ($1, $2, $3)")
            .bind(&target.id)
            .bind(&owner.id)
            .bind(now())
            .execute(db.pool())
            .await
            .unwrap();
        assert!(
            !can_view_user(&db, &owner.id, &target.id, PrivacyDomain::History)
                .await
                .unwrap()
        );

        let import_id = crate::social::create_import(&db, &target.id, "lastfm", false)
            .await
            .unwrap();
        delete_user_data(&db, &target.id, &[DeletionCategory::Listening])
            .await
            .unwrap();
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&import_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "cancelled");
        assert!(
            !crate::social::update_active_import(&db, &import_id, "running", None, None,)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn password_change_and_suspension_revoke_authentication() {
        let db = test_db().await;
        let admin = create_user(&db, "owner", "Owner", "password1", "admin")
            .await
            .unwrap();
        let target = create_user(&db, "target", "Target", "password1", "user")
            .await
            .unwrap();
        let pat = mint_pat(&db, &target.id, "test", "*").await.unwrap();
        let session = login_session(&db, &target.id, "test-key").await.unwrap();
        sqlx::query(
            "INSERT INTO web_sessions (id, data, expiry) VALUES ('web-session-target', $1, $2)",
        )
        .bind(
            serde_json::json!({"axum-login.data": {"user_id": target.id, "auth_hash": []}})
                .to_string(),
        )
        .bind(now() + 3600)
        .execute(db.pool())
        .await
        .unwrap();

        change_password(&db, &target.id, "password1", "password2")
            .await
            .unwrap();
        assert!(user_for_pat(&db, &pat).await.is_err());
        assert!(user_for_session(&db, &session).await.is_err());
        let web_sessions: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM web_sessions WHERE id = 'web-session-target'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(web_sessions, 0);
        let updated = find_user_by_id(&db, &target.id).await.unwrap();
        assert!(auth::verify_password("password2", &updated.password_hash).is_ok());

        let pat = mint_pat(&db, &target.id, "test", "*").await.unwrap();
        set_suspended(&db, &admin.id, &target.id, true)
            .await
            .unwrap();
        assert!(user_for_pat(&db, &pat).await.is_err());
        set_suspended(&db, &admin.id, &target.id, false)
            .await
            .unwrap();
        assert!(user_for_pat(&db, &pat).await.is_ok());
        assert!(set_suspended(&db, &admin.id, &admin.id, true)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn entire_account_deletion_cleans_unlinked_user_data_and_protects_last_admin() {
        let db = test_db().await;
        let admin = create_user(&db, "owner", "Owner", "password1", "admin")
            .await
            .unwrap();
        let target = create_user(&db, "target", "Target", "password1", "user")
            .await
            .unwrap();
        let import = crate::social::create_import(&db, &target.id, "lastfm", false)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
             VALUES ($1, '2026-01-01', 'Artist', 'Track', 1)",
        )
        .bind(&target.id)
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO audit_log (id, user_id, action, created_at) VALUES ('audit-target', $1, 'test', $2)",
        )
        .bind(&target.id)
        .bind(now())
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO destinations (id, user_id, kind, created_at)
             VALUES ('destination-target', $1, 'test', $2)",
        )
        .bind(&target.id)
        .bind(now())
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO delivery_dlq (id, destination_id, payload, last_error, created_at)
             VALUES ('dlq-target', 'destination-target', '{}', 'failed', $1)",
        )
        .bind(now())
        .execute(db.pool())
        .await
        .unwrap();

        assert!(matches!(
            delete_user_data(&db, &admin.id, &[DeletionCategory::EntireAccount]).await,
            Err(DbError::Conflict)
        ));
        delete_user_data(&db, &target.id, &[DeletionCategory::EntireAccount])
            .await
            .unwrap();
        for (table, column, value) in [
            ("imports", "id", import.as_str()),
            ("aggregate_daily", "user_id", target.id.as_str()),
            ("audit_log", "user_id", target.id.as_str()),
            ("users", "id", target.id.as_str()),
        ] {
            // Audited: table/column are hardcoded literals above.
            let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) FROM {table} WHERE {column} = $1"
            )))
            .bind(value)
            .fetch_one(db.pool())
            .await
            .unwrap();
            assert_eq!(count, 0, "{table} still contains data for the deleted user");
        }
        let dlq_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM delivery_dlq WHERE id = 'dlq-target'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(dlq_count, 0);
    }
}
