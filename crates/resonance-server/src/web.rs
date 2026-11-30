//! Web session auth: username + password via `axum-login` (§9.1).
//!
//! Passkeys (WebAuthn), OIDC providers and TOTP remain planned (M4);
//! password auth is the stable-crate path from day one. Sessions persist
//! in the `web_sessions` table so logins survive restarts.

use async_trait::async_trait;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Form, Json,
};
use axum_login::{AuthManagerLayerBuilder, AuthUser, AuthnBackend, UserId};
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
    pub db: resonance_db::db::Db,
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
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT id, username, password_hash FROM users
             WHERE lower(username) = lower($1) AND suspended_at IS NULL
               AND approved_at IS NOT NULL",
        )
        .bind(&creds.username)
        .fetch_optional(self.db.pool())
        .await
        .map_err(|_| BackendError::Db)?;
        let Some((id, username, password_hash)) = row else {
            return Ok(None);
        };
        // Argon2 verification runs on the blocking pool so login bursts
        // cannot stall the async reactor.
        let password = creds.password.clone();
        let hash = password_hash.clone();
        let verified = tokio::task::spawn_blocking(move || {
            resonance_core::auth::verify_password(&password, &hash).is_ok()
        })
        .await
        .map_err(|_| BackendError::Db)?;
        if verified {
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
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT id, username, password_hash FROM users
             WHERE id = $1 AND suspended_at IS NULL AND approved_at IS NOT NULL",
        )
        .bind(user_id)
        .fetch_optional(self.db.pool())
        .await
        .map_err(|_| BackendError::Db)?;
        Ok(row.map(|(id, username, password_hash)| DbUser {
            id,
            username,
            password_hash,
        }))
    }
}

pub type AuthSession = axum_login::AuthSession<Backend>;

/// Database-backed `tower-sessions` store over `web_sessions`.
#[derive(Debug, Clone)]
pub struct DbSessionStore {
    db: resonance_db::db::Db,
}

impl DbSessionStore {
    pub fn new(db: resonance_db::db::Db) -> Self {
        Self { db }
    }

    async fn save_inner(&self, record: &Record) -> tower_sessions::session_store::Result<()> {
        // `create` assigns a fresh id/expiry client-side first.
        self.save_record(record).await
    }

    async fn save_record(&self, record: &Record) -> tower_sessions::session_store::Result<()> {
        let data = serde_json::to_string(&record.data)
            .map_err(|e| tower_sessions::session_store::Error::Encode(e.to_string()))?;
        sqlx::query(
            "INSERT INTO web_sessions (id, data, expiry) VALUES ($1, $2, $3)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data, expiry = excluded.expiry",
        )
        .bind(record.id.to_string())
        .bind(data)
        .bind(record.expiry_date.unix_timestamp())
        .execute(self.db.pool())
        .await
        .map_err(|e| tower_sessions::session_store::Error::Backend(e.to_string()))?;
        Ok(())
    }
}

/// Kept under the old name so `lib.rs` route wiring is untouched.
pub type SqliteSessionStore = DbSessionStore;

#[async_trait]
impl SessionStore for DbSessionStore {
    async fn create(&self, record: &mut Record) -> tower_sessions::session_store::Result<()> {
        record.id = Id::default();
        record.expiry_date = OffsetDateTime::now_utc() + Duration::days(30);
        self.save_inner(record).await
    }

    async fn save(&self, record: &Record) -> tower_sessions::session_store::Result<()> {
        self.save_record(record).await
    }

    async fn load(&self, session_id: &Id) -> tower_sessions::session_store::Result<Option<Record>> {
        let row: Option<(String, i64)> =
            sqlx::query_as("SELECT data, expiry FROM web_sessions WHERE id = $1")
                .bind(session_id.to_string())
                .fetch_optional(self.db.pool())
                .await
                .map_err(|e| tower_sessions::session_store::Error::Backend(e.to_string()))?;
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
        sqlx::query("DELETE FROM web_sessions WHERE id = $1")
            .bind(session_id.to_string())
            .execute(self.db.pool())
            .await
            .map_err(|e| tower_sessions::session_store::Error::Backend(e.to_string()))?;
        Ok(())
    }
}

pub fn auth_layer(state: &AppState) -> tower_sessions::SessionManagerLayer<DbSessionStore> {
    let store = DbSessionStore::new(state.db.clone());
    SessionManagerLayer::new(store)
        .with_secure(false)
        .with_expiry(Expiry::OnInactivity(Duration::days(30)))
}

pub fn backend(state: &AppState) -> Backend {
    Backend {
        db: state.db.clone(),
    }
}

pub fn manager_layer(state: &AppState) -> axum_login::AuthManagerLayer<Backend, DbSessionStore> {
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
