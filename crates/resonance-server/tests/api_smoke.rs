//! Conformance harness v0 (SPEC §18): end-to-end API smoke over an
//! in-memory database. Golden wire shapes are asserted inline.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use resonance_db::{listens, open, users};
use resonance_server::{router, AppState, ResConfig};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use tower::ServiceExt;

fn state() -> AppState {
    let config = ResConfig {
        relaxed_signature: true,
        ..ResConfig::default()
    };
    AppState::new(open(":memory:").unwrap(), config)
}

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec();
    (status, body)
}

fn json_req(method: &str, uri: &str, token: Option<&str>, value: &Value) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    b.header("content-type", "application/json")
        .body(Body::from(value.to_string()))
        .unwrap()
}

fn form_req(uri: &str, params: &HashMap<String, String>) -> Request<Body> {
    let body = serde_urlencoded::to_string(params).unwrap();
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

fn signed(method: &str, extra: &[(&str, &str)]) -> HashMap<String, String> {
    let mut sorted = BTreeMap::from([
        ("method".to_string(), method.to_string()),
        ("api_key".to_string(), "demo".to_string()),
    ]);
    for (k, v) in extra {
        sorted.insert(k.to_string(), v.to_string());
    }
    // Relaxed mode accepts any key; signature still computed for realism.
    let sig = resonance_core::signature::api_sig(&sorted, "demo-secret");
    let mut out: HashMap<String, String> = sorted.into_iter().collect();
    out.insert("api_sig".to_string(), sig);
    out
}

#[tokio::test]
async fn full_loop_register_login_scrobble_read_export() {
    let app = router(state());

    // Register + login.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "harness", "password": "password123",
                "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "harness", "password": "password123"}),
        ),
    )
    .await;
    let pat: String = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Last.fm mobile session → sk.
    let (_, body) = call(
        &app,
        form_req(
            "/2.0/",
            &signed(
                "auth.getMobileSession",
                &[("username", "harness"), ("password", "password123")],
            ),
        ),
    )
    .await;
    let text = String::from_utf8(body).unwrap();
    assert!(text.contains("<key>"), "{text}");
    let sk = text
        .split("<key>")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .to_string();

    // Scrobble batch via 2.0 (golden response shape).
    let ts = chrono::Utc::now().timestamp();
    let (_, body) = call(
        &app,
        form_req(
            "/2.0/",
            &signed(
                "track.scrobble",
                &[
                    ("sk", sk.as_str()),
                    ("artist[0]", "Slowdive"),
                    ("track[0]", "Alison"),
                    ("timestamp[0]", &ts.to_string()),
                ],
            ),
        ),
    )
    .await;
    let text = String::from_utf8(body).unwrap();
    assert!(text.contains(r#"accepted="1" ignored="0""#), "{text}");
    assert!(
        text.contains(r#"<ignoredMessage code="0"></ignoredMessage>"#),
        "{text}"
    );

    // Duplicate retry converges (accepted, not error).
    let (_, body) = call(
        &app,
        form_req(
            "/2.0/",
            &signed(
                "track.scrobble",
                &[
                    ("sk", sk.as_str()),
                    ("artist[0]", "Slowdive"),
                    ("track[0]", "Alison"),
                    ("timestamp[0]", &ts.to_string()),
                ],
            ),
        ),
    )
    .await;
    assert!(String::from_utf8(body).unwrap().contains(r#"accepted="1""#));

    // Recent tracks JSON mirror with @attr envelope.
    let (_, body) = call(
        &app,
        form_req(
            "/2.0/",
            &signed(
                "user.getRecentTracks",
                &[
                    ("sk", sk.as_str()),
                    ("user", "harness"),
                    ("format", "json"),
                    ("limit", "5"),
                ],
            ),
        ),
    )
    .await;
    let v: Value = serde_json::from_slice(&body).unwrap();
    // Upstream JSON has the payload at top level (no lfm wrapper).
    assert_eq!(v["recenttracks"]["track"]["name"], "Alison");

    // Native export + wrapped.
    let (_, body) = call(&app, {
        let mut r = Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/export?format=csv")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap();
        let _ = &mut r;
        r
    })
    .await;
    assert!(String::from_utf8(body).unwrap().contains("Slowdive"));

    let (_, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/wrapped?period=month")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["total_plays"], 1);
    assert_eq!(v["top_artists"][0]["artist"], "Slowdive");

    // User normalization rules apply at ingest (§6.4).
    let (_, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/harness/rules",
            Some(&pat),
            &serde_json::json!({"name": "strip-remaster", "field": "track",
                "pattern": "(?i)\\s+remastered.*$", "replacement": ""}),
        ),
    )
    .await;
    let ts2 = chrono::Utc::now().timestamp();
    call(
        &app,
        form_req(
            "/2.0/",
            &signed(
                "track.scrobble",
                &[
                    ("sk", sk.as_str()),
                    ("artist[0]", "Oasis"),
                    ("track[0]", "Wonderwall Remastered 2011"),
                    ("timestamp[0]", &ts2.to_string()),
                ],
            ),
        ),
    )
    .await;
    let (_, body) = call(&app, {
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/listens?limit=1")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap()
    })
    .await;
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["items"][0]["track"], "Wonderwall");
    // And the earlier scrobble is untouched (rules apply at ingest only).
    let (_, body) = call(&app, {
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/listens?limit=5")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap()
    })
    .await;
    let v: Value = serde_json::from_slice(&body).unwrap();
    let tracks: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"].as_str().unwrap())
        .collect();
    assert!(tracks.contains(&"Wonderwall"), "{tracks:?}");
    assert!(tracks.contains(&"Alison"), "{tracks:?}");
}

#[tokio::test]
async fn recommendation_stream_emits_provisional_and_final_rankings() {
    let conn = open(":memory:").unwrap();
    let target =
        users::create_user(&conn, "stream-target", "Stream Target", "password", "user").unwrap();
    let neighbor = users::create_user(
        &conn,
        "stream-neighbor",
        "Stream Neighbor",
        "password",
        "user",
    )
    .unwrap();
    let token = users::mint_pat(&conn, &target.id, "stream test", "read").unwrap();
    listens::insert_listen(
        &conn,
        &listens::ListenInsert {
            user_id: neighbor.id,
            listened_at: chrono::Utc::now().timestamp(),
            raw_artist: "Public Artist".into(),
            raw_track: "Fresh Track".into(),
            raw_album: None,
            raw_album_artist: None,
            duration_ms: Some(180_000),
            source: "test".into(),
            client: None,
            additional: "{}".into(),
            visibility: 0,
        },
    )
    .unwrap();
    let app = router(AppState::new(
        conn,
        ResConfig {
            relaxed_signature: true,
            ..ResConfig::default()
        },
    ));
    let response = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/users/stream-target/recommendations/stream?limit=50&refresh=true")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/event-stream"
    );
    let body = to_bytes(response.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert!(body.contains(r#""stage":"provisional""#), "{body}");
    assert!(body.contains(r#""stage":"final""#), "{body}");
    assert!(body.contains("Fresh Track"), "{body}");
}

#[tokio::test]
async fn per_account_api_keys_authenticate_and_revoke() {
    let app = router(state());
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "keyuser", "password": "password123",
                "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "keyuser", "password": "password123"}),
        ),
    )
    .await;
    let pat = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Mint a read-only key.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/keyuser/api-keys",
            Some(&pat),
            &serde_json::json!({"label": "laptop", "scopes": "read"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let created: Value = serde_json::from_slice(&body).unwrap();
    let key = created["key"].as_str().unwrap().to_string();
    let key_id = created["id"].as_str().unwrap().to_string();
    assert!(key.starts_with("rk_"));
    assert_eq!(created["scopes"], "read");

    // The key authenticates reads via X-API-Key.
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/keyuser/profile")
            .header("x-api-key", &key)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // ...but a read-only key cannot scrobble.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/keyuser/listens",
            Some(&key),
            &serde_json::json!({"artist": "A", "track": "T"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Listing exposes only the prefix.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/keyuser/api-keys")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let listed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed["items"][0]["id"], key_id);
    assert!(listed["items"][0].get("key").is_none());

    // Revocation takes effect immediately.
    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/users/keyuser/api-keys/{key_id}"))
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/keyuser/profile")
            .header("x-api-key", &key)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn openapi_document_is_served() {
    let app = router(state());
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/openapi.json")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let doc: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
    assert!(doc["paths"]["/api/v1/users/{name}/api-keys"].is_object());
    assert_eq!(
        doc["components"]["securitySchemes"]["apiKeyAuth"]["name"],
        "X-API-Key"
    );

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/docs")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("@scalar/api-reference"));
    assert!(html.contains("/api/v1/openapi.json"));
}

#[tokio::test]
async fn tidal_provider_configuration_and_status_lifecycle() {
    let app = router(state());

    // First registered user is admin; second is regular user.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "tidaladmin",
                "password": "password123",
                "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "tidaladmin", "password": "password123"}),
        ),
    )
    .await;
    let admin_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "tidalmember",
                "password": "password123",
                "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "tidalmember", "password": "password123"}),
        ),
    )
    .await;
    let member_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Initially TIDAL is listed as disabled and internal_only.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/providers")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers: Value = serde_json::from_slice(&body).unwrap();
    let tidal = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "tidal")
        .expect("tidal provider listed");
    assert_eq!(tidal["enabled"], false);
    assert_eq!(tidal["internal_only"], true);

    // Non-admin cannot configure TIDAL.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/tidal",
            Some(&member_token),
            &serde_json::json!({
                "enabled": true,
                "config": {"client_id": "cid", "client_secret": "csec"}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Enabling TIDAL without client_id/client_secret is rejected.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/tidal",
            Some(&admin_token),
            &serde_json::json!({"enabled": true, "config": {"client_id": "  "}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Unconfigured provider=tidal search & lookup return empty candidates cleanly.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/lookup?isrc=USRC17607839&provider=tidal")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lookup: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(lookup["candidates"].as_array().unwrap().len(), 0);

    // Admin configures TIDAL credentials.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/tidal",
            Some(&admin_token),
            &serde_json::json!({
                "enabled": true,
                "config": {
                    "client_id": "demo-client",
                    "client_secret": "demo-secret",
                    "refresh_token": "demo-refresh"
                }
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resp: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(resp["enabled"], true);

    // Now TIDAL is listed as enabled.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/providers")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers: Value = serde_json::from_slice(&body).unwrap();
    let tidal = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "tidal")
        .unwrap();
    assert_eq!(tidal["enabled"], true);

    // Disabling TIDAL preserves config and marks it disabled.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/tidal",
            Some(&admin_token),
            &serde_json::json!({"enabled": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resp: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(resp["enabled"], false);

    // Non-admin cannot rearrange metadata priority.
    let (status, _) = call(
        &app,
        json_req(
            "PUT",
            "/api/v1/metadata/providers/priority",
            Some(&member_token),
            &serde_json::json!({"order": ["tidal", "musicbrainz"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Unknown provider in priority list is rejected.
    let (status, _) = call(
        &app,
        json_req(
            "PUT",
            "/api/v1/metadata/providers/priority",
            Some(&admin_token),
            &serde_json::json!({"order": ["unknown-provider"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Admin rearranges metadata priority and list_providers reflects it.
    let (status, body) = call(
        &app,
        json_req(
            "PUT",
            "/api/v1/metadata/providers/priority",
            Some(&admin_token),
            &serde_json::json!({"order": ["deezer", "tidal", "musicbrainz"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resp: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(resp["order"][0], "deezer");
    assert_eq!(resp["order"][1], "tidal");
    assert_eq!(resp["order"][2], "musicbrainz");

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/providers")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers: Value = serde_json::from_slice(&body).unwrap();
    let ids: Vec<&str> = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec!["deezer", "tidal", "musicbrainz", "qobuz", "apple", "itunes"]
    );
}
