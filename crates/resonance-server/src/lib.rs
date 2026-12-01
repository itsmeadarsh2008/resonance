//! Protocol adapters (SPEC §4): one host, path-based surfaces.

pub mod as12;
pub mod authn;
pub mod embeddings;
pub mod errors;
pub mod hygiene;
pub mod lastfm;
pub mod lastfm_read;
pub mod listenbrainz;
pub mod metadata;
pub mod native;
pub mod oauth;
pub mod openapi;
pub mod portability;
pub mod ratelimit;
pub mod recommendation_engine;
pub mod sse;
pub mod state;
pub mod typesafe;
pub mod web;

pub use errors::ApiError;
pub use state::{AppState, ResConfig};

use axum::{
    middleware,
    routing::{delete, get, patch, post},
    Router,
};

/// Build the full adapter router.
pub fn router(state: AppState) -> Router {
    let manager = web::manager_layer(&state);
    let metrics_state = state.clone();
    let ratelimit = state.ratelimit.clone();
    Router::new()
        // Last.fm 2.0 (§4.1)
        .route("/2.0/", get(lastfm::handle_2_0).post(lastfm::handle_2_0))
        .route("/2.0", get(lastfm::handle_2_0).post(lastfm::handle_2_0))
        // Audioscrobbler 1.2 / GNU FM (§4.2)
        .route("/scrobbler/", get(as12::handshake))
        .route("/scrobbler/np", post(as12::now_playing))
        .route("/scrobbler/submit", post(as12::submit))
        // ListenBrainz (§4.3)
        .route("/1/submit-listens", post(listenbrainz::submit_listens))
        .route("/1/validate-token", get(listenbrainz::validate_token))
        .route("/1/user/{name}/listens", get(listenbrainz::user_listens))
        .route(
            "/1/user/{name}/listen-count",
            get(listenbrainz::listen_count),
        )
        .route("/1/user/{name}/playing-now", get(listenbrainz::playing_now))
        .route("/1/delete-listen", post(listenbrainz::delete_listen))
        .route(
            "/1/feedback/recording-feedback",
            post(listenbrainz::feedback),
        )
        // Native v1 (§4.4)
        .route("/api/v1/setup", get(native::setup))
        .route("/api/v1/openapi.json", get(openapi::spec))
        .route("/docs", get(openapi::scalar_docs))
        .route("/api/v1/users", post(native::register))
        .route("/api/v1/session/login", post(native::login))
        .route("/api/v1/session/logout", post(native::logout))
        .route(
            "/api/v1/users/{name}/data/deletion",
            post(native::delete_user_data),
        )
        .route(
            "/api/v1/users/{name}/password",
            patch(native::change_password),
        )
        .route("/api/v1/admin/users", get(native::admin_list_users))
        .route(
            "/api/v1/admin/users/{id}/suspension",
            patch(native::admin_set_suspension),
        )
        .route(
            "/api/v1/admin/users/{id}/approval",
            patch(native::admin_set_approval),
        )
        .route(
            "/api/v1/admin/users/{id}/role",
            patch(native::admin_set_role),
        )
        .route(
            "/api/v1/admin/users/{id}",
            delete(native::admin_delete_user),
        )
        .route(
            "/api/v1/admin/users/{id}/sessions",
            get(native::admin_list_user_sessions).delete(native::admin_revoke_user_sessions),
        )
        .route(
            "/api/v1/admin/settings",
            get(native::admin_get_settings).patch(native::admin_update_settings),
        )
        .route("/api/v1/admin/lockouts", get(native::admin_list_lockouts))
        .route(
            "/api/v1/admin/lockouts/{username}",
            delete(native::admin_clear_lockout),
        )
        .route(
            "/api/v1/users/{name}/tokens",
            get(native::list_tokens).delete(native::revoke_legacy_login_tokens),
        )
        .route(
            "/api/v1/users/{name}/tokens/{id}",
            delete(native::revoke_token),
        )
        .route("/api/v1/users/search", get(native::search_users))
        .route("/api/v1/users/{name}/sessions", get(native::list_sessions))
        .route(
            "/api/v1/users/{name}/sessions/{id}",
            delete(native::revoke_session),
        )
        .route(
            "/api/v1/users/{name}/api-keys",
            get(native::list_api_keys).post(native::create_api_key),
        )
        .route(
            "/api/v1/users/{name}/api-keys/{id}",
            delete(native::revoke_api_key),
        )
        .route("/api/v1/admin/rebuild-stats", post(native::admin_rebuild))
        .route("/api/v1/auth/approve", post(native::approve_token))
        .route(
            "/api/v1/users/{name}/listens",
            get(native::list_listens).post(native::create_listen),
        )
        .route(
            "/api/v1/users/{name}/listens/{id}",
            delete(native::delete_listen_native),
        )
        .route(
            "/api/v1/users/{name}/loves",
            post(native::set_love_native).get(native::list_loves_native),
        )
        .route(
            "/api/v1/users/{name}/nowplaying",
            get(native::now_playing_native).post(native::set_now_playing_native),
        )
        .route("/api/v1/search", get(native::search_native))
        .route("/api/v1/users/{name}/stats/{kind}", get(native::user_stats))
        .route("/api/v1/follow", post(native::follow_user))
        .route("/api/v1/unfollow", post(native::unfollow_user))
        .route("/api/v1/block", post(native::block_user))
        .route("/api/v1/unblock", post(native::unblock_user))
        .route("/api/v1/users/{name}/friends", get(native::list_friends))
        .route(
            "/api/v1/users/{name}/followers",
            get(native::list_followers),
        )
        .route(
            "/api/v1/users/{name}/following",
            get(native::list_following),
        )
        .route("/api/v1/users/{name}/feed", get(native::friend_feed))
        .route(
            "/api/v1/users/{name}/appearance",
            get(native::get_appearance).patch(native::update_appearance),
        )
        .route(
            "/api/v1/users/{name}/notifications",
            get(native::list_notifications).post(native::read_notifications),
        )
        // OAuth2 (§11.7)
        .route("/api/v1/oauth/apps", post(oauth::register_app))
        .route("/oauth/authorize", get(oauth::authorize))
        .route("/oauth/token", post(oauth::token))
        // Public metadata API (§8.6)
        .route("/api/v1/metadata/search", get(metadata::metadata_search))
        .route("/api/v1/metadata/lookup", get(metadata::metadata_lookup))
        .route("/api/v1/metadata/artwork", get(metadata::metadata_artwork))
        .route(
            "/api/v1/metadata/providers",
            get(metadata::list_providers).post(metadata::create_custom_provider),
        )
        .route(
            "/api/v1/metadata/providers/priority",
            post(metadata::set_provider_priority).put(metadata::set_provider_priority),
        )
        .route(
            "/api/v1/metadata/providers/{id}",
            post(metadata::configure_provider).delete(metadata::delete_custom_provider),
        )
        // Stats widgets: Wrapped for any period (§11.3)
        .route("/api/v1/users/{name}/wrapped", get(native::wrapped))
        // Scrobble hygiene + aliases + app passwords + backfill + DLQ (§6, §9, §12)
        .route(
            "/api/v1/users/{name}/rules",
            get(hygiene::list_rules).post(hygiene::add_rule),
        )
        .route(
            "/api/v1/users/{name}/rules/{id}",
            delete(hygiene::delete_rule),
        )
        .route("/api/v1/aliases", post(hygiene::upsert_alias))
        .route(
            "/api/v1/users/{name}/app-passwords",
            get(hygiene::list_app_passwords).post(hygiene::create_app_password),
        )
        .route(
            "/api/v1/users/{name}/app-passwords/{id}",
            delete(hygiene::revoke_app_password),
        )
        .route(
            "/api/v1/users/{name}/destinations/{id}/backfill",
            post(hygiene::backfill_destination),
        )
        .route(
            "/api/v1/dlq",
            get(hygiene::list_dlq).post(hygiene::replay_dlq),
        )
        // UI extension slots (§7.7)
        .route(
            "/api/v1/ui/slots",
            get(|| async {
                axum::Json(serde_json::json!({ "slots": [
                    "dashboard.widget", "profile.tab", "track.actions",
                    "artist.sidebar", "settings.panel", "feed.item", "admin.panel",
                ] }))
            }),
        )
        .route(
            "/api/v1/users/{name}/recommendations",
            get(native::recommendations),
        )
        .route(
            "/api/v1/users/{name}/recommendations/stream",
            get(native::stream_recommendations),
        )
        .route(
            "/api/v1/users/{name}/recommendation-seeds",
            get(native::get_recommendation_seeds).put(native::set_recommendation_seeds),
        )
        .route("/api/v1/users/{name}/compare", get(native::compare_taste))
        .route(
            "/api/v1/users/{name}/profile",
            get(native::user_profile).patch(native::update_profile),
        )
        .route(
            "/api/v1/users/{name}/obsessions",
            get(native::user_obsessions),
        )
        .route("/api/v1/stream", get(native::sse_stream))
        // Portability (§12)
        .route(
            "/api/v1/users/{name}/destinations",
            get(portability::list_destinations).post(portability::add_destination),
        )
        .route(
            "/api/v1/users/{name}/destinations/{id}",
            delete(portability::remove_destination),
        )
        .route(
            "/api/v1/users/{name}/imports",
            get(portability::list_imports).post(portability::start_import),
        )
        .route(
            "/api/v1/users/{name}/imports/{id}/resume",
            post(portability::resume_import),
        )
        .route("/api/v1/users/{name}/export", get(portability::export_data))
        // Web session auth (axum-login, username + password)
        .route("/web/login", post(web::web_login))
        .route("/web/logout", post(web::web_logout))
        .route("/web/me", get(web::web_me))
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/metrics",
            get(
                |axum::extract::State(s): axum::extract::State<AppState>| async move {
                    (
                        [("content-type", "text/plain; version=0.0.4")],
                        s.render_metrics(),
                    )
                },
            ),
        )
        .layer(manager)
        // Browsers call the API cross-origin (web UI on another port/host);
        // Bearer-token auth means a wildcard policy is safe here (§15).
        .layer(tower_http::cors::CorsLayer::permissive())
        .layer(middleware::from_fn_with_state(
            ratelimit,
            ratelimit::rate_limit_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            metrics_state,
            ratelimit::metrics_middleware,
        ))
        .with_state(state)
}
