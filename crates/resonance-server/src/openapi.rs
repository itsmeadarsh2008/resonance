//! Generated OpenAPI 3.1 document for the native API.
//!
//! The spec is produced from `#[utoipa::path]` annotations on the handlers
//! in [`crate::native`], so it cannot drift from the route table without a
//! compile error. Scalar is served at `/docs` and the JSON document at
//! `/api/v1/openapi.json`.

use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Resonance API",
        version = "1.0.0",
        description = "Native REST API for Resonance. Authenticate with a session key from \
                       `POST /api/v1/session/login` or a per-account API key from \
                       `POST /api/v1/users/{name}/api-keys`. Both work as `Authorization: Bearer <key>`; \
                       API keys can also be sent as `X-API-Key: <key>`. Errors use RFC 9457 problem+json.",
        license(name = "AGPL-3.0-or-later")
    ),
    paths(
        crate::native::register,
        crate::native::setup,
        crate::native::login,
        crate::native::logout,
        crate::native::change_password,
        crate::native::delete_user_data,
        crate::native::admin_list_users,
        crate::native::admin_set_suspension,
        crate::native::approve_token,
        crate::native::list_listens,
        crate::native::create_listen,
        crate::native::delete_listen_native,
        crate::native::set_love_native,
        crate::native::list_loves_native,
        crate::native::now_playing_native,
        crate::native::set_now_playing_native,
        crate::native::search_native,
        crate::native::user_stats,
        crate::native::follow_user,
        crate::native::unfollow_user,
        crate::native::block_user,
        crate::native::unblock_user,
        crate::native::list_followers,
        crate::native::friend_feed,
        crate::native::list_notifications,
        crate::native::read_notifications,
        crate::native::list_friends,
        crate::native::recommendations,
        crate::native::stream_recommendations,
        crate::native::get_recommendation_seeds,
        crate::native::set_recommendation_seeds,
        crate::native::wrapped,
        crate::native::user_profile,
        crate::native::update_profile,
        crate::native::user_obsessions,
        crate::native::compare_taste,
        crate::native::list_tokens,
        crate::native::revoke_token,
        crate::native::list_sessions,
        crate::native::revoke_session,
        crate::native::revoke_legacy_login_tokens,
        crate::native::list_api_keys,
        crate::native::create_api_key,
        crate::native::revoke_api_key,
        crate::native::admin_rebuild,
        crate::native::sse_stream,
    ),
    components(
        schemas(
            crate::errors::ProblemDetails,
            crate::native::RegisterBody,
            crate::native::LoginBody,
            crate::native::ApproveBody,
            crate::native::NewListenBody,
            crate::native::NowPlayingBody,
            crate::native::LoveBody,
            crate::native::FollowBody,
            crate::native::UpdateProfileBody,
            crate::native::UserDataCategory,
            crate::native::DeleteUserDataBody,
            crate::native::ChangePasswordBody,
            crate::native::SuspensionBody,
            crate::native::CreateApiKeyBody,
            crate::native::RebuildBody,
            crate::native::FriendEntry,
            crate::native::RecommendationSeedsBody,
        )
    ),
    modifiers(&SecuritySchemes),
    tags(
        (name = "auth", description = "Registration, login and bootstrap"),
        (name = "users", description = "Profiles"),
        (name = "listens", description = "Scrobbles and now playing"),
        (name = "loves", description = "Loved tracks"),
        (name = "stats", description = "Aggregates, Wrapped, recommendations and obsessions"),
        (name = "social", description = "Follows, blocks, feeds and taste comparison"),
        (name = "search", description = "Track search"),
        (name = "tokens", description = "Personal access tokens"),
        (name = "api-keys", description = "Per-account API keys"),
        (name = "admin", description = "Instance administration"),
        (name = "stream", description = "Server-sent events")
    )
)]
pub struct ApiDoc;

/// Adds the two auth schemes referenced by the handler annotations.
struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("PAT, session key or API key")
                    .build(),
            ),
        );
        components.add_security_scheme(
            "apiKeyAuth",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-API-Key"))),
        );
    }
}

/// `GET /api/v1/openapi.json`
pub async fn spec() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

/// `GET /docs` — Scalar API Reference loaded from a CDN.
pub async fn scalar_docs() -> Response {
    Html(SCALAR_HTML).into_response()
}

const SCALAR_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Resonance API</title>
  <meta name="theme-color" content="#111827" />
  <style>html, body { margin: 0; min-height: 100%; }</style>
</head>
<body>
  <script
    id="api-reference"
    data-url="/api/v1/openapi.json"
    data-configuration='{"layout":"modern","persistAuth":true,"theme":"purple"}'
    src="https://cdn.jsdelivr.net/npm/@scalar/api-reference">
  </script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_covers_native_routes_auth_schemes_and_scalar_docs() {
        let doc = ApiDoc::openapi();
        let json = serde_json::to_value(&doc).unwrap();
        let paths = json["paths"].as_object().unwrap();
        for path in [
            "/api/v1/users",
            "/api/v1/session/login",
            "/api/v1/users/{name}/listens",
            "/api/v1/users/{name}/profile",
            "/api/v1/users/{name}/api-keys",
            "/api/v1/users/{name}/api-keys/{id}",
        ] {
            assert!(paths.contains_key(path), "missing {path}");
        }
        let schemes = &json["components"]["securitySchemes"];
        assert_eq!(schemes["bearerAuth"]["scheme"], "bearer");
        assert_eq!(schemes["apiKeyAuth"]["name"], "X-API-Key");
        assert!(SCALAR_HTML.contains("@scalar/api-reference"));
        assert!(SCALAR_HTML.contains("/api/v1/openapi.json"));
    }
}
