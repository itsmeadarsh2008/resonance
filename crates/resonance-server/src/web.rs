//! Web session auth: username + password via `axum-login` (§9.1).
//!
//! Passkeys (WebAuthn), OIDC providers and TOTP remain planned (M4);
//! password auth is the stable-crate path from day one. Sessions persist
//! in the `web_sessions` table so logins survive restarts.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Form, Json,
};
use axum_login::{AuthManagerLayerBuilder, AuthUser, AuthnBackend, UserId};
use rusqlite::{params, Connection};
use serde::Deserialize;
use tower_sessions::cookie::time::{Duration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use tower_sessions::{Expiry, SessionManagerLayer, SessionStore};

use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct DbUser {
    pub id: String,
    pub username: String,
    pub password_hash: String,
}

impl AuthUser for DbUser {
    type Id = String;

    fn id(&self) -> Self::Id {
        self.id.clone()
    }

    fn session_auth_hash(&self) -> &[u8] {
        self.password_hash.as_bytes()
    }
}

#[derive(Debug, Clone)]
pub struct Backend {
    pub db: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("database error")]
    Db,
}

#[async_trait]
impl AuthnBackend for Backend {
    type User = DbUser;
    type Credentials = Credentials;
    type Error = BackendError;

    async fn authenticate(
        &self,
        creds: Self::Credentials,
    ) -> Result<Option<Self::User>, Self::Error> {
        let db = self.db.lock().map_err(|_| BackendError::Db)?;
        let row: Option<(String, String, String)> = db
            .query_row(
                "SELECT id, username, password_hash FROM users
                 WHERE username = ?1 AND suspended_at IS NULL
                   AND approved_at IS NOT NULL",
                params![creds.username],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        let Some((id, username, password_hash)) = row else {
            return Ok(None);
        };
        if resonance_core::auth::verify_password(&creds.password, &password_hash).is_ok() {
            Ok(Some(DbUser {
                id,
                username,
                password_hash,
            }))
        } else {
            Ok(None)
        }
    }

    async fn get_user(&self, user_id: &UserId<Self>) -> Result<Option<Self::User>, Self::Error> {
        let db = self.db.lock().map_err(|_| BackendError::Db)?;
        let row: Option<(String, String, String)> = db
            .query_row(
                "SELECT id, username, password_hash FROM users
                 WHERE id = ?1 AND suspended_at IS NULL
                   AND approved_at IS NOT NULL",
                params![user_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        Ok(row.map(|(id, username, password_hash)| DbUser {
            id,
            username,
            password_hash,
        }))
    }
}

pub type AuthSession = axum_login::AuthSession<Backend>;

/// SQLite-backed `tower-sessions` store over `web_sessions`.
#[derive(Debug, Clone)]
pub struct SqliteSessionStore {
    db: Arc<Mutex<Connection>>,
}

impl SqliteSessionStore {
    pub fn new(db: Arc<Mutex<Connection>>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SessionStore for SqliteSessionStore {
    async fn create(&self, record: &mut Record) -> tower_sessions::session_store::Result<()> {
        record.id = Id::default();
        record.expiry_date = OffsetDateTime::now_utc() + Duration::days(30);
        self.save(record).await
    }

    async fn save(&self, record: &Record) -> tower_sessions::session_store::Result<()> {
        let db = self
            .db
            .lock()
            .map_err(|_| tower_sessions::session_store::Error::Decode("db lock".into()))?;
        let data = serde_json::to_string(&record.data)
            .map_err(|e| tower_sessions::session_store::Error::Encode(e.to_string()))?;
        db.execute(
            "INSERT INTO web_sessions (id, data, expiry) VALUES (?1,?2,?3)
             ON CONFLICT(id) DO UPDATE SET data=excluded.data, expiry=excluded.expiry",
            params![
                record.id.to_string(),
                data,
                record.expiry_date.unix_timestamp()
            ],
        )
        .map_err(|e| tower_sessions::session_store::Error::Backend(e.to_string()))?;
        Ok(())
    }

    async fn load(&self, session_id: &Id) -> tower_sessions::session_store::Result<Option<Record>> {
        let db = self
            .db
            .lock()
            .map_err(|_| tower_sessions::session_store::Error::Decode("db lock".into()))?;
        let row: Option<(String, i64)> = db
            .query_row(
                "SELECT data, expiry FROM web_sessions WHERE id = ?1",
                params![session_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let Some((data, expiry)) = row else {
            return Ok(None);
        };
        if expiry < OffsetDateTime::now_utc().unix_timestamp() {
            return Ok(None);
        }
        let data = serde_json::from_str(&data)
            .map_err(|e| tower_sessions::session_store::Error::Decode(e.to_string()))?;
        Ok(Some(Record {
            id: *session_id,
            data,
            expiry_date: OffsetDateTime::from_unix_timestamp(expiry)
                .map_err(|e| tower_sessions::session_store::Error::Decode(e.to_string()))?,
        }))
    }

    async fn delete(&self, session_id: &Id) -> tower_sessions::session_store::Result<()> {
        let db = self
            .db
            .lock()
            .map_err(|_| tower_sessions::session_store::Error::Decode("db lock".into()))?;
        db.execute(
            "DELETE FROM web_sessions WHERE id = ?1",
            params![session_id.to_string()],
        )
        .map_err(|e| tower_sessions::session_store::Error::Backend(e.to_string()))?;
        Ok(())
    }
}

pub fn auth_layer(state: &AppState) -> tower_sessions::SessionManagerLayer<SqliteSessionStore> {
    let store = SqliteSessionStore::new(state.db.clone());
    SessionManagerLayer::new(store)
        .with_secure(false)
        .with_expiry(Expiry::OnInactivity(Duration::days(30)))
}

pub fn backend(state: &AppState) -> Backend {
    Backend {
        db: state.db.clone(),
    }
}

pub fn manager_layer(
    state: &AppState,
) -> axum_login::AuthManagerLayer<Backend, SqliteSessionStore> {
    AuthManagerLayerBuilder::new(backend(state), auth_layer(state)).build()
}

#[derive(Debug, Deserialize)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
}

pub async fn web_login(mut auth: AuthSession, Form(form): Form<LoginForm>) -> Response {
    let creds = Credentials {
        username: form.username,
        password: form.password,
    };
    match auth.authenticate(creds).await {
        Ok(Some(user)) => {
            if auth.login(&user).await.is_ok() {
                (
                    StatusCode::OK,
                    Json(serde_json::json!({ "status": "ok", "user": user.username })),
                )
                    .into_response()
            } else {
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

pub async fn web_logout(mut auth: AuthSession) -> Response {
    let _ = auth.logout().await;
    Json(serde_json::json!({ "status": "ok" })).into_response()
}

pub async fn web_me(auth: AuthSession, State(_state): State<AppState>) -> Response {
    match auth.user {
        Some(user) => Json(serde_json::json!({ "user": user.username })).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}
