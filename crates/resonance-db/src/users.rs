//! User + credential repositories (SPEC §9).

use chrono::Utc;
use resonance_core::auth;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

use crate::DbError;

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

fn delete_web_sessions(conn: &Connection, user_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM web_sessions
         WHERE json_extract(data, '$.\"axum-login.data\".user_id') = ?1",
        params![user_id],
    )?;
    Ok(())
}

pub fn create_user(
    conn: &Connection,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
) -> Result<UserRow, DbError> {
    create_user_with_avatar(conn, username, display_name, password, role, None)
}

pub fn create_user_with_avatar(
    conn: &Connection,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
    avatar: Option<&str>,
) -> Result<UserRow, DbError> {
    let id = Uuid::now_v7().to_string();
    let hash = auth::hash_password(password).map_err(|e| DbError::Auth(e.to_string()))?;
    // New accounts start approved; the registration endpoint marks them
    // pending afterwards when the instance requires approval.
    match conn.execute(
        "INSERT INTO users (id, username, display_name, avatar, password_hash, role, created_at, approved_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![id, username, display_name, avatar, hash, role, now(), now()],
    ) {
        Ok(_) => find_user_by_id(conn, &id),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(DbError::Conflict)
        }
        Err(e) => Err(DbError::Sqlite(e)),
    }
}

/// Update the self-service profile fields. `avatar` is a patch: `None`
/// keeps the current picture, `Some(None)` removes it, `Some(Some(url))`
/// replaces it.
pub fn update_profile(
    conn: &Connection,
    user_id: &str,
    username: Option<&str>,
    display_name: Option<&str>,
    avatar: Option<Option<&str>>,
    privacy_profile: Option<i64>,
    privacy_history: Option<i64>,
    privacy_nowplaying: Option<i64>,
) -> Result<UserRow, DbError> {
    let current = find_user_by_id(conn, user_id)?;
    let username = username.unwrap_or(&current.username);
    let name = display_name.unwrap_or(&current.display_name);
    let picture = match avatar {
        Some(next) => next,
        None => current.avatar.as_deref(),
    };
    let result = conn.execute(
        "UPDATE users SET username = ?1, display_name = ?2, avatar = ?3,
             privacy_profile = ?4, privacy_history = ?5, privacy_nowplaying = ?6
         WHERE id = ?7",
        params![
            username,
            name,
            picture,
            privacy_profile.unwrap_or(current.privacy_profile),
            privacy_history.unwrap_or(current.privacy_history),
            privacy_nowplaying.unwrap_or(current.privacy_nowplaying),
            user_id
        ],
    );
    match result {
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Err(DbError::Conflict);
        }
        Err(e) => return Err(DbError::Sqlite(e)),
    }
    find_user_by_id(conn, user_id)
}

/// Read persisted appearance customization for a user.
pub fn get_appearance(conn: &Connection, user_id: &str) -> Result<AppearanceRow, DbError> {
    conn.query_row(
        "SELECT appearance_font, appearance_font_provider, appearance_background_url,
                appearance_background_kind, appearance_background_dim,
                appearance_card_transparency, appearance_align
         FROM users WHERE id = ?1",
        params![user_id],
        |r| {
            Ok(AppearanceRow {
                font: r.get::<_, String>(0).unwrap_or_default(),
                font_provider: r.get::<_, String>(1).unwrap_or_else(|_| "coollabs".into()),
                background_url: r.get::<_, Option<String>>(2).unwrap_or(None),
                background_kind: r.get::<_, String>(3).unwrap_or_else(|_| "image".into()),
                background_dim: r.get::<_, i64>(4).unwrap_or(60),
                card_transparency: r.get::<_, i64>(5).unwrap_or(0),
                align: r.get::<_, String>(6).unwrap_or_else(|_| "center".into()),
            })
        },
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => DbError::NotFound,
        other => DbError::Sqlite(other),
    })
}

/// Patch persisted appearance customization. `None` keeps the current value;
/// `Some(None)` clears the background URL, `Some(Some(url))` replaces it.
#[allow(clippy::too_many_arguments)]
pub fn update_appearance(
    conn: &Connection,
    user_id: &str,
    font: Option<&str>,
    font_provider: Option<&str>,
    background_url: Option<Option<&str>>,
    background_kind: Option<&str>,
    background_dim: Option<i64>,
    card_transparency: Option<i64>,
    align: Option<&str>,
) -> Result<AppearanceRow, DbError> {
    let current = get_appearance(conn, user_id)?;
    let next = AppearanceRow {
        font: font.unwrap_or(&current.font).to_string(),
        font_provider: font_provider.unwrap_or(&current.font_provider).to_string(),
        background_url: match background_url {
            Some(next) => next.map(str::to_string),
            None => current.background_url.clone(),
        },
        background_kind: background_kind.unwrap_or(&current.background_kind).to_string(),
        background_dim: background_dim.unwrap_or(current.background_dim),
        card_transparency: card_transparency.unwrap_or(current.card_transparency),
        align: align.unwrap_or(&current.align).to_string(),
    };
    conn.execute(
        "UPDATE users SET appearance_font = ?1, appearance_font_provider = ?2,
             appearance_background_url = ?3, appearance_background_kind = ?4,
             appearance_background_dim = ?5, appearance_card_transparency = ?6,
             appearance_align = ?7
         WHERE id = ?8",
        params![
            next.font,
            next.font_provider,
            next.background_url,
            next.background_kind,
            next.background_dim,
            next.card_transparency,
            next.align,
            user_id
        ],
    )?;
    Ok(next)
}

pub fn find_user_by_id(conn: &Connection, id: &str) -> Result<UserRow, DbError> {
    conn.query_row(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count,
                phase, privacy_profile, privacy_history, privacy_nowplaying, suspended_at,
                approved_at
         FROM users WHERE id = ?1",
        params![id],
        row_user,
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

pub fn find_user_by_name(conn: &Connection, username: &str) -> Result<UserRow, DbError> {
    conn.query_row(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count,
                phase, privacy_profile, privacy_history, privacy_nowplaying, suspended_at,
                approved_at
         FROM users WHERE username = ?1",
        params![username],
        row_user,
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

fn row_user(r: &rusqlite::Row) -> Result<UserRow, rusqlite::Error> {
    Ok(UserRow {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        avatar: r.get(3)?,
        password_hash: r.get(4)?,
        role: r.get(5)?,
        scrobble_count: r.get(6)?,
        phase: r.get(7)?,
        privacy_profile: r.get(8)?,
        privacy_history: r.get(9)?,
        privacy_nowplaying: r.get(10)?,
        suspended_at: r.get(11)?,
        approved_at: r.get(12)?,
    })
}

/// An account is active when it is neither suspended nor awaiting approval.
/// Gates every credential-issuing path (sessions, PATs, app passwords,
/// API keys).
pub fn is_active_user(conn: &Connection, user_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1 AND suspended_at IS NULL AND approved_at IS NOT NULL)",
        params![user_id],
        |r| r.get(0),
    )?)
}

pub fn can_view_user(
    conn: &Connection,
    viewer_id: &str,
    target_id: &str,
    domain: PrivacyDomain,
) -> Result<bool, DbError> {
    let target_suspended_at: Option<Option<i64>> = conn
        .query_row(
            "SELECT suspended_at FROM users WHERE id = ?1",
            params![target_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(None) = target_suspended_at else {
        return Ok(false);
    };
    if viewer_id == target_id {
        return Ok(true);
    }

    let blocked: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM blocks
            WHERE (blocker_id = ?1 AND blocked_id = ?2)
               OR (blocker_id = ?2 AND blocked_id = ?1)
        )",
        params![viewer_id, target_id],
        |r| r.get(0),
    )?;
    if blocked {
        return Ok(false);
    }

    let privacy: i64 = conn.query_row(
        match domain {
            PrivacyDomain::Profile => "SELECT privacy_profile FROM users WHERE id = ?1",
            PrivacyDomain::History => "SELECT privacy_history FROM users WHERE id = ?1",
            PrivacyDomain::NowPlaying => "SELECT privacy_nowplaying FROM users WHERE id = ?1",
        },
        params![target_id],
        |r| r.get(0),
    )?;
    match privacy {
        0 => Ok(true),
        1 => Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM follows WHERE follower_id = ?1 AND followed_id = ?2)",
            params![viewer_id, target_id],
            |r| r.get(0),
        )?),
        2 => Ok(conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM follows f1 JOIN follows f2
                  ON f2.follower_id = f1.followed_id AND f2.followed_id = f1.follower_id
                WHERE f1.follower_id = ?1 AND f1.followed_id = ?2
            )",
            params![viewer_id, target_id],
            |r| r.get(0),
        )?),
        _ => Ok(false),
    }
}

pub fn can_view_publicly(
    conn: &Connection,
    target_id: &str,
    domain: PrivacyDomain,
) -> Result<bool, DbError> {
    let privacy_column = match domain {
        PrivacyDomain::Profile => "privacy_profile",
        PrivacyDomain::History => "privacy_history",
        PrivacyDomain::NowPlaying => "privacy_nowplaying",
    };
    let row: Option<(Option<i64>, i64)> = conn
        .query_row(
            &format!("SELECT suspended_at, {privacy_column} FROM users WHERE id = ?1"),
            params![target_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(matches!(row, Some((None, 0))))
}

pub fn list_admin_accounts(conn: &Connection) -> Result<Vec<AdminAccountRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, username, display_name, role, created_at, suspended_at, approved_at
         FROM users ORDER BY username COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(AdminAccountRow {
            id: r.get(0)?,
            username: r.get(1)?,
            display_name: r.get(2)?,
            role: r.get(3)?,
            created_at: r.get(4)?,
            suspended_at: r.get(5)?,
            approved_at: r.get(6)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
}

/// Accounts waiting for signup approval, oldest first.
pub fn pending_admin_accounts(conn: &Connection) -> Result<Vec<AdminAccountRow>, DbError> {
    Ok(list_admin_accounts(conn)?
        .into_iter()
        .filter(|a| a.approved_at.is_none())
        .collect())
}

/// Number of approved admins who can still sign in. Guards role, approval,
/// and deletion changes against removing the last one.
fn active_admin_count(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM users
         WHERE role = 'admin' AND suspended_at IS NULL AND approved_at IS NOT NULL",
        [],
        |r| r.get(0),
    )?)
}

/// The main admin: the earliest-created admin account. Only this account may
/// promote, demote, or delete other admins. If it was ever removed through
/// direct database access, the next-earliest admin takes over.
pub fn main_admin_id(conn: &Connection) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id FROM users WHERE role = 'admin' ORDER BY created_at, id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// Approve a pending signup (or re-approve). Anyone may be approved, including
/// by a non-admin path only through registration itself.
pub fn approve_user(conn: &Connection, user_id: &str) -> Result<UserRow, DbError> {
    conn.execute(
        "UPDATE users SET approved_at = COALESCE(approved_at, ?1) WHERE id = ?2",
        params![now(), user_id],
    )?;
    find_user_by_id(conn, user_id)
}

/// Mark a fresh signup as pending (clears the approved stamp set at creation).
pub fn mark_pending(conn: &Connection, user_id: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE users SET approved_at = NULL WHERE id = ?1",
        params![user_id],
    )?;
    Ok(())
}

/// Approve or unapprove an account (admin panel). Unapproving your own
/// account or the last active admin is refused: it would lock the instance
/// out of its own admin panel.
pub fn set_approval(
    conn: &mut Connection,
    actor_id: &str,
    user_id: &str,
    approved: bool,
) -> Result<UserRow, DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = find_user_by_id(&tx, user_id)?;
    if !approved {
        if actor_id == user_id {
            return Err(DbError::Auth("cannot unapprove your own account".into()));
        }
        if target.role == "admin" && target.approved_at.is_some() && target.suspended_at.is_none()
        {
            if active_admin_count(&tx)? <= 1 {
                return Err(DbError::Conflict);
            }
        }
    }
    tx.execute(
        "UPDATE users SET approved_at = ?1 WHERE id = ?2",
        params![approved.then(now), user_id],
    )?;
    if !approved {
        // Pending accounts hold no valid credentials.
        revoke_all_sessions_tx(&tx, user_id)?;
        delete_web_sessions(&tx, user_id)?;
    }
    tx.commit()?;
    find_user_by_id(conn, user_id)
}

/// Change an account's role (admin panel). Self-changes and demoting the last
/// active admin are refused.
pub fn set_role(
    conn: &mut Connection,
    actor_id: &str,
    user_id: &str,
    role: &str,
) -> Result<UserRow, DbError> {
    if role != "admin" && role != "user" {
        return Err(DbError::Auth("role must be admin or user".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = find_user_by_id(&tx, user_id)?;
    if actor_id == user_id {
        return Err(DbError::Auth("cannot change your own role".into()));
    }
    if target.role == "admin" && role != "admin" && target.suspended_at.is_none() {
        if active_admin_count(&tx)? <= 1 {
            return Err(DbError::Conflict);
        }
    }
    tx.execute(
        "UPDATE users SET role = ?1 WHERE id = ?2",
        params![role, user_id],
    )?;
    tx.commit()?;
    find_user_by_id(conn, user_id)
}

/// Permanently delete an account and all its data (admin panel, e.g.
/// declining a signup). Self-deletion and deleting the last active admin
/// are refused; use the self-service deletion flow for your own account.
pub fn delete_account(
    conn: &mut Connection,
    actor_id: &str,
    user_id: &str,
) -> Result<(), DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = find_user_by_id(&tx, user_id)?;
    if actor_id == user_id {
        return Err(DbError::Auth("cannot delete your own account here".into()));
    }
    if target.role == "admin" && target.suspended_at.is_none() && target.approved_at.is_some() {
        if active_admin_count(&tx)? <= 1 {
            return Err(DbError::Conflict);
        }
    }
    delete_web_sessions(&tx, user_id)?;
    tx.execute("DELETE FROM users WHERE id = ?1", params![user_id])?;
    tx.commit()?;
    Ok(())
}

/// Revoke every session for a user (admin panel: sign them out everywhere).
/// Returns the number of sessions revoked.
pub fn revoke_all_sessions(conn: &Connection, user_id: &str) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL",
        params![now(), user_id],
    )? as usize)
}

fn revoke_all_sessions_tx(conn: &Connection, user_id: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL",
        params![now(), user_id],
    )?;
    Ok(())
}

pub fn set_suspended(
    conn: &mut Connection,
    actor_id: &str,
    user_id: &str,
    suspended: bool,
) -> Result<(), DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = find_user_by_id(&tx, user_id)?;
    if suspended && actor_id == user_id {
        return Err(DbError::Auth("cannot suspend your own account".into()));
    }
    if suspended && target.role == "admin" && target.suspended_at.is_none() {
        if active_admin_count(&tx)? <= 1 {
            return Err(DbError::Conflict);
        }
    }
    tx.execute(
        "UPDATE users SET suspended_at = ?1 WHERE id = ?2",
        params![suspended.then(now), user_id],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn change_password(
    conn: &mut Connection,
    user_id: &str,
    current_password: &str,
    new_password: &str,
) -> Result<(), DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let user = find_user_by_id(&tx, user_id)?;
    auth::verify_password(current_password, &user.password_hash)
        .map_err(|_| DbError::Auth("current password is incorrect".into()))?;
    let hash = auth::hash_password(new_password).map_err(|e| DbError::Auth(e.to_string()))?;
    tx.execute(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![hash, user_id],
    )?;
    let timestamp = now();
    tx.execute(
        "UPDATE personal_access_tokens SET revoked_at = ?1
         WHERE user_id = ?2 AND revoked_at IS NULL",
        params![timestamp, user_id],
    )?;
    tx.execute(
        "UPDATE sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL",
        params![timestamp, user_id],
    )?;
    tx.execute(
        "DELETE FROM auth_tokens WHERE user_id = ?1",
        params![user_id],
    )?;
    delete_web_sessions(&tx, user_id)?;
    tx.commit()?;
    Ok(())
}

pub fn delete_user_data(
    conn: &mut Connection,
    user_id: &str,
    categories: &[DeletionCategory],
) -> Result<(), DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let user = find_user_by_id(&tx, user_id)?;
    if categories.contains(&DeletionCategory::EntireAccount) {
        if user.role == "admin" && user.suspended_at.is_none() {
            if active_admin_count(&tx)? <= 1 {
                return Err(DbError::Conflict);
            }
        }
        tx.execute(
            "DELETE FROM delivery_dlq WHERE destination_id IN
             (SELECT id FROM destinations WHERE user_id = ?1)",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM aggregate_daily WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM audit_log WHERE user_id = ?1", params![user_id])?;
        delete_web_sessions(&tx, user_id)?;
        tx.execute("DELETE FROM users WHERE id = ?1", params![user_id])?;
        tx.commit()?;
        return Ok(());
    }

    if categories.contains(&DeletionCategory::Listening) {
        tx.execute(
            "UPDATE imports SET status = 'cancelled', report = ?1
             WHERE user_id = ?2 AND status IN ('pending', 'running')",
            params![
                r#"{"error":"Import cancelled because listening data was deleted"}"#,
                user_id
            ],
        )?;
        tx.execute("DELETE FROM listens WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "UPDATE users SET scrobble_count = 0, phase = 'cold' WHERE id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM loves WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "DELETE FROM nowplaying WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM aggregate_daily WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM recommendation_profiles WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM recommendation_cache WHERE user_id = ?1",
            params![user_id],
        )?;
    }
    if categories.contains(&DeletionCategory::Social) {
        tx.execute(
            "DELETE FROM follows WHERE follower_id = ?1 OR followed_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM blocks WHERE blocker_id = ?1 OR blocked_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM notifications WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM user_tags WHERE user_id = ?1", params![user_id])?;
    }
    if categories.contains(&DeletionCategory::Credentials) {
        delete_web_sessions(&tx, user_id)?;
        tx.execute(
            "DELETE FROM auth_tokens WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "DELETE FROM personal_access_tokens WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM api_keys WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "DELETE FROM app_passwords WHERE user_id = ?1",
            params![user_id],
        )?;
    }
    if categories.contains(&DeletionCategory::Integrations) {
        tx.execute(
            "DELETE FROM delivery_dlq WHERE destination_id IN
             (SELECT id FROM destinations WHERE user_id = ?1)",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM destinations WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM imports WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "DELETE FROM oauth_clients WHERE owner_id = ?1",
            params![user_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Mint a single-use auth token (web/desktop flow, 60 min TTL).
/// Unbound until the user approves it (browser step, §4.1 web auth).
pub fn mint_auth_token(conn: &Connection, api_key: &str) -> Result<String, DbError> {
    let token = auth::new_token();
    conn.execute(
        "INSERT INTO auth_tokens (token_hash, user_id, api_key, created_at, expires_at) VALUES (?1,NULL,?2,?3,?4)",
        params![auth::token_hash(&token), api_key, now(), now() + 3600],
    )?;
    Ok(token)
}

/// Bind a token to the approving user (the `cb` browser step).
pub fn approve_auth_token(conn: &Connection, token: &str, user_id: &str) -> Result<(), DbError> {
    if !is_active_user(conn, user_id)? {
        return Err(DbError::NotFound);
    }
    let n = conn.execute(
        "UPDATE auth_tokens SET user_id = ?1 WHERE token_hash = ?2 AND consumed_at IS NULL",
        params![user_id, auth::token_hash(token)],
    )?;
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

/// Consume a token into a session key. Single-use, expiry-checked; the
/// token must have been approved by the user first.
pub fn consume_auth_token(conn: &Connection, token: &str) -> Result<(String, String), TokenState> {
    let hash = auth::token_hash(token);
    let row: Option<(Option<String>, String, i64, Option<i64>)> = conn
        .query_row(
            "SELECT user_id, api_key, expires_at, consumed_at FROM auth_tokens WHERE token_hash = ?1",
            params![hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|_| TokenState::Gone)?;
    let (user_id, api_key, expires_at, consumed_at) = match row {
        None => return Err(TokenState::Gone),
        Some(r) => r,
    };
    if consumed_at.is_some() || expires_at < now() {
        return Err(TokenState::Gone);
    }
    let user_id = match user_id {
        Some(u) => u,
        None => return Err(TokenState::Unapproved),
    };
    if !is_active_user(conn, &user_id).unwrap_or(false) {
        return Err(TokenState::Gone);
    }
    conn.execute(
        "UPDATE auth_tokens SET consumed_at = ?1 WHERE token_hash = ?2",
        params![now(), hash],
    )
    .map_err(|_| TokenState::Gone)?;
    let sk = auth::new_token();
    conn.execute(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES (?1,?2,?3,?4)",
        params![auth::token_hash(&sk), user_id, api_key, now()],
    )
    .map_err(|_| TokenState::Gone)?;
    Ok((user_id, sk))
}

/// Password/mobile login straight to a session key.
pub fn login_session(conn: &Connection, user_id: &str, api_key: &str) -> Result<String, DbError> {
    if !is_active_user(conn, user_id)? {
        return Err(DbError::NotFound);
    }
    let sk = auth::new_token();
    conn.execute(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES (?1,?2,?3,?4)",
        params![auth::token_hash(&sk), user_id, api_key, now()],
    )?;
    Ok(sk)
}

/// Resolve a session key to its user (revocation-checked).
pub fn user_for_session(conn: &Connection, sk: &str) -> Result<String, DbError> {
    conn.query_row(
        "SELECT s.user_id FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.sk_hash = ?1 AND s.revoked_at IS NULL AND u.suspended_at IS NULL
           AND u.approved_at IS NOT NULL",
        params![auth::token_hash(sk)],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

pub struct SessionRow {
    pub prefix: String,
    pub client: String,
    pub created_at: i64,
}

pub fn list_sessions(conn: &Connection, user_id: &str) -> Result<Vec<SessionRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT substr(sk_hash, 1, 12), api_key, created_at FROM sessions
         WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )?;
    let mut sessions = Vec::new();
    for row in stmt.query_map(params![user_id], |row| {
        Ok(SessionRow {
            prefix: row.get(0)?,
            client: row.get(1)?,
            created_at: row.get(2)?,
        })
    })? {
        sessions.push(row?);
    }
    Ok(sessions)
}

pub fn revoke_session(conn: &Connection, user_id: &str, prefix: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE sessions SET revoked_at = ?1
         WHERE user_id = ?2 AND substr(sk_hash, 1, 12) = ?3 AND revoked_at IS NULL",
        params![now(), user_id, prefix],
    )? > 0)
}

pub fn revoke_login_credential(
    conn: &Connection,
    user_id: &str,
    token: &str,
) -> Result<bool, DbError> {
    let token_hash = auth::token_hash(token);
    let revoked_session = conn.execute(
        "UPDATE sessions SET revoked_at = ?1
         WHERE user_id = ?2 AND sk_hash = ?3 AND revoked_at IS NULL",
        params![now(), user_id, token_hash],
    )?;
    if revoked_session > 0 {
        return Ok(true);
    }
    Ok(conn.execute(
        "UPDATE personal_access_tokens SET revoked_at = ?1
         WHERE user_id = ?2 AND token_hash = ?3 AND label = 'login' AND revoked_at IS NULL",
        params![now(), user_id, token_hash],
    )? > 0)
}

/// Create an app password; returns the plaintext once (never stored).
pub fn create_app_password(
    conn: &Connection,
    user_id: &str,
    label: &str,
) -> Result<String, DbError> {
    if !is_active_user(conn, user_id)? {
        return Err(DbError::NotFound);
    }
    let pw = auth::new_token();
    conn.execute(
        "INSERT INTO app_passwords (id, user_id, label, token_hash, md5_verifier, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            Uuid::now_v7().to_string(),
            user_id,
            label,
            auth::token_hash(&pw),
            auth::app_password_verifier(&pw),
            now()
        ],
    )?;
    Ok(pw)
}

/// Find the md5 verifier for an app password by trying all of a user's rows
/// (token hashes are salted by randomness, so compare hashes).
pub fn md5_verifier_for(
    conn: &Connection,
    user_id: &str,
    app_password: &str,
) -> Result<String, DbError> {
    let hash = auth::token_hash(app_password);
    conn.query_row(
        "SELECT p.md5_verifier FROM app_passwords p JOIN users u ON u.id = p.user_id
         WHERE p.user_id = ?1 AND p.token_hash = ?2 AND p.revoked_at IS NULL
           AND u.suspended_at IS NULL",
        params![user_id, hash],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

/// Mint a personal access / ListenBrainz token.
pub fn mint_pat(
    conn: &Connection,
    user_id: &str,
    label: &str,
    scopes: &str,
) -> Result<String, DbError> {
    if !is_active_user(conn, user_id)? {
        return Err(DbError::NotFound);
    }
    let token = auth::new_token();
    conn.execute(
        "INSERT INTO personal_access_tokens (token_hash, user_id, label, scopes, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![auth::token_hash(&token), user_id, label, scopes, now()],
    )?;
    Ok(token)
}

pub struct PatRow {
    pub prefix: String,
    pub label: String,
    pub scopes: String,
    pub created_at: i64,
}

/// List a user's tokens (prefix only — the secret is shown once at mint).
pub fn list_pats(conn: &Connection, user_id: &str) -> Result<Vec<PatRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT substr(token_hash, 1, 12), label, scopes, created_at FROM personal_access_tokens
         WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id], |r| {
        Ok(PatRow {
            prefix: r.get(0)?,
            label: r.get(1)?,
            scopes: r.get(2)?,
            created_at: r.get(3)?,
        })
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// Revoke a token by hash prefix.
pub fn revoke_pat(conn: &Connection, user_id: &str, prefix: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE personal_access_tokens SET revoked_at = ?1
         WHERE user_id = ?2 AND token_hash LIKE ?3 || '%' AND revoked_at IS NULL",
        params![now(), user_id, prefix],
    )? > 0)
}

pub fn revoke_login_pats(
    conn: &Connection,
    user_id: &str,
    current_token_hash: Option<&str>,
) -> Result<(usize, bool), DbError> {
    let current_revoked = if let Some(token_hash) = current_token_hash {
        conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM personal_access_tokens
                WHERE user_id = ?1 AND token_hash = ?2 AND label = 'login'
                  AND revoked_at IS NULL
            )",
            params![user_id, token_hash],
            |row| row.get::<_, bool>(0),
        )?
    } else {
        false
    };
    let count = conn.execute(
        "UPDATE personal_access_tokens SET revoked_at = ?1
         WHERE user_id = ?2 AND label = 'login' AND revoked_at IS NULL",
        params![now(), user_id],
    )?;
    Ok((count, current_revoked))
}

/// Resolve a PAT to (user, scopes).
pub fn user_for_pat(conn: &Connection, token: &str) -> Result<(String, String), DbError> {
    conn.query_row(
        "SELECT p.user_id, p.scopes FROM personal_access_tokens p
         JOIN users u ON u.id = p.user_id
         WHERE p.token_hash = ?1 AND p.revoked_at IS NULL AND u.suspended_at IS NULL
           AND u.approved_at IS NOT NULL",
        params![auth::token_hash(token)],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;

    #[test]
    fn user_and_auth_flows() {
        let conn = open(":memory:").unwrap();
        let user = create_user(&conn, "adarsh", "Adarsh", "s3cret", "user").unwrap();
        assert!(create_user(&conn, "Adarsh", "Dup", "x", "user").is_err());
        assert_eq!(user.avatar, None);

        // Optional profile picture round-trips, and avatar is patchable.
        let pic = "data:image/jpeg;base64,AAAA";
        let pictured =
            create_user_with_avatar(&conn, "pico", "Pico", "s3cret", "user", Some(pic)).unwrap();
        assert_eq!(pictured.avatar.as_deref(), Some(pic));
        let renamed = update_profile(
            &conn,
            &pictured.id,
            None,
            Some("Pico Jr"),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(renamed.display_name, "Pico Jr");
        assert_eq!(renamed.avatar.as_deref(), Some(pic));
        let cleared = update_profile(
            &conn,
            &pictured.id,
            None,
            None,
            Some(None),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(cleared.avatar, None);

        let token = mint_auth_token(&conn, "key").unwrap();
        // Unapproved tokens cannot be consumed (web auth step pending).
        assert_eq!(
            consume_auth_token(&conn, &token),
            Err(TokenState::Unapproved)
        );
        approve_auth_token(&conn, &token, &user.id).unwrap();
        let (uid, sk) = consume_auth_token(&conn, &token).unwrap();
        assert_eq!(uid, user.id);
        assert_eq!(user_for_session(&conn, &sk).unwrap(), user.id);
        // Single-use: second consume fails.
        assert!(consume_auth_token(&conn, &token).is_err());

        let pat = mint_pat(&conn, &user.id, "lb", "scrobble").unwrap();
        let (puser, scopes) = user_for_pat(&conn, &pat).unwrap();
        assert_eq!(
            (puser.as_str(), scopes.as_str()),
            (user.id.as_str(), "scrobble")
        );

        let pw = create_app_password(&conn, &user.id, "vlc").unwrap();
        assert!(md5_verifier_for(&conn, &user.id, &pw).is_ok());
        assert!(md5_verifier_for(&conn, &user.id, "nope").is_err());
    }

    #[test]
    fn sessions_can_be_listed_revoked_and_legacy_login_pats_cleaned_up() {
        let conn = open(":memory:").unwrap();
        let user = create_user(&conn, "sessions", "Sessions", "password1", "user").unwrap();
        let first_session = login_session(&conn, &user.id, "native").unwrap();
        let second_session = login_session(&conn, &user.id, "native").unwrap();
        assert_eq!(list_sessions(&conn, &user.id).unwrap().len(), 2);

        let session_prefix = list_sessions(&conn, &user.id).unwrap()[0].prefix.clone();
        assert!(revoke_session(&conn, &user.id, &session_prefix).unwrap());
        assert_eq!(list_sessions(&conn, &user.id).unwrap().len(), 1);
        assert_ne!(
            user_for_session(&conn, &first_session).is_ok(),
            user_for_session(&conn, &second_session).is_ok()
        );

        let logout_session = login_session(&conn, &user.id, "native").unwrap();
        assert!(revoke_login_credential(&conn, &user.id, &logout_session).unwrap());
        assert!(user_for_session(&conn, &logout_session).is_err());

        let logout_legacy = mint_pat(&conn, &user.id, "login", "*").unwrap();
        assert!(revoke_login_credential(&conn, &user.id, &logout_legacy).unwrap());
        assert!(user_for_pat(&conn, &logout_legacy).is_err());

        let legacy_login = mint_pat(&conn, &user.id, "login", "*").unwrap();
        let integration = mint_pat(&conn, &user.id, "listenbrainz", "scrobble").unwrap();
        let legacy_hash = auth::token_hash(&legacy_login);
        let (revoked, current_revoked) =
            revoke_login_pats(&conn, &user.id, Some(&legacy_hash)).unwrap();
        assert_eq!(revoked, 1);
        assert!(current_revoked);
        assert!(user_for_pat(&conn, &legacy_login).is_err());
        assert!(user_for_pat(&conn, &integration).is_ok());
    }

    #[test]
    fn privacy_rules_and_listening_deletion_cancel_imports() {
        let mut conn = open(":memory:").unwrap();
        let owner = create_user(&conn, "owner", "Owner", "password1", "admin").unwrap();
        let target = create_user(&conn, "target", "Target", "password1", "user").unwrap();

        conn.execute(
            "UPDATE users SET privacy_profile = 3, privacy_history = 1 WHERE id = ?1",
            params![target.id],
        )
        .unwrap();
        assert!(!can_view_user(&conn, &owner.id, &target.id, PrivacyDomain::Profile).unwrap());
        assert!(!can_view_user(&conn, &owner.id, &target.id, PrivacyDomain::History).unwrap());
        conn.execute(
            "INSERT INTO follows (follower_id, followed_id, created_at)
             VALUES (?1, ?2, ?3)",
            params![owner.id, target.id, now()],
        )
        .unwrap();
        assert!(can_view_user(&conn, &owner.id, &target.id, PrivacyDomain::History).unwrap());
        conn.execute(
            "INSERT INTO blocks (blocker_id, blocked_id, created_at) VALUES (?1, ?2, ?3)",
            params![target.id, owner.id, now()],
        )
        .unwrap();
        assert!(!can_view_user(&conn, &owner.id, &target.id, PrivacyDomain::History).unwrap());

        let import_id = crate::social::create_import(&conn, &target.id, "lastfm", false).unwrap();
        delete_user_data(&mut conn, &target.id, &[DeletionCategory::Listening]).unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                params![import_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "cancelled");
        assert!(
            !crate::social::update_active_import(&conn, &import_id, "running", None, None,)
                .unwrap()
        );
    }

    #[test]
    fn password_change_and_suspension_revoke_authentication() {
        let mut conn = open(":memory:").unwrap();
        let admin = create_user(&conn, "owner", "Owner", "password1", "admin").unwrap();
        let target = create_user(&conn, "target", "Target", "password1", "user").unwrap();
        let pat = mint_pat(&conn, &target.id, "test", "*").unwrap();
        let session = login_session(&conn, &target.id, "test-key").unwrap();
        conn.execute(
            "INSERT INTO web_sessions (id, data, expiry)
             VALUES ('web-session-target',
                     json_object('axum-login.data',
                         json_object('user_id', ?1, 'auth_hash', json_array())),
                     ?2)",
            params![target.id, now() + 3600],
        )
        .unwrap();

        change_password(&mut conn, &target.id, "password1", "password2").unwrap();
        assert!(user_for_pat(&conn, &pat).is_err());
        assert!(user_for_session(&conn, &session).is_err());
        let web_sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM web_sessions WHERE id = 'web-session-target'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(web_sessions, 0);
        let updated = find_user_by_id(&conn, &target.id).unwrap();
        assert!(auth::verify_password("password2", &updated.password_hash).is_ok());

        let pat = mint_pat(&conn, &target.id, "test", "*").unwrap();
        set_suspended(&mut conn, &admin.id, &target.id, true).unwrap();
        assert!(user_for_pat(&conn, &pat).is_err());
        set_suspended(&mut conn, &admin.id, &target.id, false).unwrap();
        assert!(user_for_pat(&conn, &pat).is_ok());
        assert!(set_suspended(&mut conn, &admin.id, &admin.id, true).is_err());
    }

    #[test]
    fn entire_account_deletion_cleans_unlinked_user_data_and_protects_last_admin() {
        let mut conn = open(":memory:").unwrap();
        let admin = create_user(&conn, "owner", "Owner", "password1", "admin").unwrap();
        let target = create_user(&conn, "target", "Target", "password1", "user").unwrap();
        let import = crate::social::create_import(&conn, &target.id, "lastfm", false).unwrap();
        conn.execute(
            "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
             VALUES (?1, '2026-01-01', 'Artist', 'Track', 1)",
            params![target.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO audit_log (id, user_id, action, created_at)
             VALUES ('audit-target', ?1, 'test', ?2)",
            params![target.id, now()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO destinations (id, user_id, kind, created_at)
             VALUES ('destination-target', ?1, 'test', ?2)",
            params![target.id, now()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO delivery_dlq (id, destination_id, payload, last_error, created_at)
             VALUES ('dlq-target', 'destination-target', '{}', 'failed', ?1)",
            params![now()],
        )
        .unwrap();

        assert!(matches!(
            delete_user_data(&mut conn, &admin.id, &[DeletionCategory::EntireAccount]),
            Err(DbError::Conflict)
        ));
        delete_user_data(&mut conn, &target.id, &[DeletionCategory::EntireAccount]).unwrap();
        for (table, column) in [
            ("imports", "id"),
            ("aggregate_daily", "user_id"),
            ("audit_log", "user_id"),
            ("users", "id"),
        ] {
            let count: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1"),
                    params![if table == "imports" {
                        &import
                    } else {
                        &target.id
                    }],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0, "{table} still contains data for the deleted user");
        }
        let dlq_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM delivery_dlq WHERE id = 'dlq-target'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(dlq_count, 0);
    }
}
