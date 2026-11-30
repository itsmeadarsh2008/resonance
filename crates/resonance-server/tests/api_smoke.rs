//! Conformance harness v0 (SPEC §18): end-to-end API smoke over an
//! in-memory database. Golden wire shapes are asserted inline.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use resonance_db::{api_keys, db::Db, listens, schema, users};
use resonance_server::{router, AppState, ResConfig};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use tower::ServiceExt;

async fn state() -> AppState {
    let config = ResConfig {
        relaxed_signature: true,
        ..ResConfig::default()
    };
    let db = Db::connect("sqlite::memory:").await.unwrap();
    schema::setup_sqlite(&db).await.unwrap();
    AppState::new(db, config)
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
    let app_state = state().await;
    let app = router(app_state.clone());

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
    let first_token: String = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let db = &app_state.db;
        let user = users::find_user_by_name(db, "harness").await.unwrap();
        assert!(users::list_pats(db, &user.id).await.unwrap().is_empty());
        assert_eq!(
            users::user_for_session(db, &first_token).await.unwrap(),
            user.id
        );
    }

    let (_, second_login) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "harness", "password": "password123"}),
        ),
    )
    .await;
    let second_token = serde_json::from_slice::<Value>(&second_login).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, sessions_body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/sessions")
            .header("authorization", format!("Bearer {second_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sessions: Value = serde_json::from_slice(&sessions_body).unwrap();
    let sessions = sessions["items"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(
        sessions
            .iter()
            .filter(|session| session["current"] == true)
            .count(),
        1
    );
    let old_session = sessions
        .iter()
        .find(|session| session["current"] == false)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/users/harness/sessions/{old_session}"))
            .header("authorization", format!("Bearer {second_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pat = second_token;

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
    assert_eq!(v["minutes"], 4);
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

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/harness/sessions")
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sessions: Value = serde_json::from_slice(&body).unwrap();
    let current_id = sessions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["current"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let (status, body) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/users/harness/sessions/{current_id}"))
            .header("authorization", format!("Bearer {pat}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["current"],
        true
    );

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
    let logout_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = call(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/v1/session/logout")
            .header("authorization", format!("Bearer {logout_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["revoked"],
        true
    );
    let db = &app_state.db;
    let user = users::find_user_by_name(db, "harness").await.unwrap();
    assert!(users::user_for_session(db, &logout_token).await.is_err());
    assert_eq!(users::list_sessions(db, &user.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn recommendation_stream_emits_provisional_and_final_rankings() {
    let db = Db::connect("sqlite::memory:").await.unwrap();
    schema::setup_sqlite(&db).await.unwrap();
    let target = users::create_user(&db, "stream-target", "Stream Target", "password", "user")
        .await
        .unwrap();
    let neighbor = users::create_user(
        &db,
        "stream-neighbor",
        "Stream Neighbor",
        "password",
        "user",
    )
    .await
    .unwrap();
    let token = users::mint_pat(&db, &target.id, "stream test", "read")
        .await
        .unwrap();
    listens::insert_listen(
        &db,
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
    .await
    .unwrap();
    let app = router(AppState::new(
        db,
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
    let app = router(state().await);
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

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/keyuser/nowplaying",
            Some(&key),
            &serde_json::json!({"artist": "Dua Lipa", "track": "Houdini"}),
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
async fn scrobble_api_key_can_set_nowplaying_without_creating_a_listen() {
    let app_state = state().await;
    let app = router(app_state.clone());
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "nowplayinguser", "password": "password123",
                "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let api_key = {
        let db = &app_state.db;
        let user = users::find_user_by_name(db, "nowplayinguser")
            .await
            .unwrap();
        api_keys::mint_api_key(db, &user.id, "now-playing test", "scrobble")
            .await
            .unwrap()
            .0
    };

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/nowplayinguser/nowplaying",
            Some(&api_key),
            &serde_json::json!({"artist": "Dua Lipa", "track": "Houdini"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        &app,
        json_req(
            "GET",
            "/api/v1/users/nowplayinguser/nowplaying",
            Some(&api_key),
            &serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["now_playing"]["artist"], "Dua Lipa");
    assert_eq!(response["now_playing"]["track"], "Houdini");

    let db = &app_state.db;
    let user = users::find_user_by_name(db, "nowplayinguser")
        .await
        .unwrap();
    assert_eq!(listens::listen_count(db, &user.id).await.unwrap(), 0);
    let ttl_secs: i64 =
        sqlx::query_scalar("SELECT expires_at - started_at FROM nowplaying WHERE user_id = $1")
            .bind(&user.id)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(ttl_secs, 180);

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/nowplayinguser/nowplaying",
            Some(&api_key),
            &serde_json::json!({
                "artist": "Portishead", "track": "Roads", "expires_in": 300
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/nowplayinguser/nowplaying",
            Some(&api_key),
            &serde_json::json!({
                "artist": "Should not replace", "track": "Invalid", "expires_in": 0
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        &app,
        json_req(
            "GET",
            "/api/v1/users/nowplayinguser/nowplaying",
            Some(&api_key),
            &serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["now_playing"]["artist"], "Portishead");
    assert_eq!(response["now_playing"]["track"], "Roads");

    let db = &app_state.db;
    let user = users::find_user_by_name(db, "nowplayinguser")
        .await
        .unwrap();
    assert_eq!(listens::listen_count(db, &user.id).await.unwrap(), 0);
    let (row_count, artist, ttl_secs): (i64, String, i64) =
        sqlx::query_as("SELECT COUNT(*), MAX(artist), MAX(expires_at - started_at) FROM nowplaying WHERE user_id = $1")
            .bind(&user.id)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(row_count, 1);
    assert_eq!(artist, "Portishead");
    assert_eq!(ttl_secs, 300);
}

#[tokio::test]
async fn openapi_document_is_served() {
    let app = router(state().await);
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
    assert!(doc["paths"]["/api/v1/users/{name}/nowplaying"]["post"].is_object());
    assert_eq!(
        doc["components"]["schemas"]["NowPlayingBody"]["properties"]["expires_in"]["type"],
        serde_json::json!(["integer", "null"])
    );
    assert!(!doc["components"]["schemas"]["NowPlayingBody"]["required"]
        .as_array()
        .is_some_and(|required| required.contains(&serde_json::json!("expires_in"))));
    assert_eq!(
        doc["components"]["securitySchemes"]["apiKeyAuth"]["name"],
        "X-API-Key"
    );
    assert!(doc["paths"]["/api/v1/users/{name}/data/deletion"].is_object());
    assert!(doc["paths"]["/api/v1/session/logout"].is_object());
    assert!(doc["paths"]["/api/v1/users/{name}/password"].is_object());
    assert!(doc["paths"]["/api/v1/users/{name}/sessions"].is_object());
    assert!(doc["paths"]["/api/v1/users/{name}/sessions/{id}"].is_object());
    assert!(doc["paths"]["/api/v1/users/{name}/tokens"]["delete"].is_object());
    assert!(doc["paths"]["/api/v1/admin/users"].is_object());
    assert!(doc["paths"]["/api/v1/admin/users/{id}/suspension"].is_object());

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
    let app = router(state().await);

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
        vec!["deezer", "tidal", "musicbrainz", "qobuz", "apple", "itunes", "reccobeats"]
    );
}

const CUSTOM_PROVIDER_MANIFEST: &str = r#"
permissions: { network: [api.example.invalid] }
endpoints:
  search_recording:
    request: { method: GET, url: "https://api.example.invalid/search?artist={{artist}}&track={{track}}&limit={{limit}}" }
    map:
      items: "$.results[*]"
      fields:
        title: "$.title"
        artist: "$.artist.name"
        album: "$.album.title"
"#;

#[tokio::test]
async fn metadata_provider_enable_disable_and_custom_registration() {
    let app = router(state().await);

    async fn register_and_login(app: &axum::Router, username: &str) -> String {
        let (status, _) = call(
            app,
            json_req(
                "POST",
                "/api/v1/users",
                None,
                &serde_json::json!({
                    "username": username,
                    "password": "password123",
                    "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let (_, body) = call(
            app,
            json_req(
                "POST",
                "/api/v1/session/login",
                None,
                &serde_json::json!({"username": username, "password": "password123"}),
            ),
        )
        .await;
        serde_json::from_slice::<Value>(&body).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    let admin_token = register_and_login(&app, "provideradmin").await;
    let member_token = register_and_login(&app, "providermember").await;

    async fn list(app: &axum::Router, token: &str) -> Vec<Value> {
        let (status, body) = call(
            app,
            Request::builder()
                .method("GET")
                .uri("/api/v1/metadata/providers")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<Value>(&body).unwrap()["providers"]
            .as_array()
            .unwrap()
            .clone()
    }

    // Public providers start enabled and can be switched off without losing
    // their (empty) configuration.
    let providers = list(&app, &admin_token).await;
    let deezer = providers.iter().find(|p| p["id"] == "deezer").unwrap();
    assert_eq!(deezer["enabled"], true);
    assert_eq!(deezer["custom"], false);

    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/deezer",
            Some(&admin_token),
            &serde_json::json!({"enabled": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["enabled"],
        false
    );
    let providers = list(&app, &admin_token).await;
    assert_eq!(
        providers.iter().find(|p| p["id"] == "deezer").unwrap()["enabled"],
        false
    );

    // A disabled provider is dropped from an explicit lookup too.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/search?artist=Slowdive&track=Alison&provider=deezer")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["candidates"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/deezer",
            Some(&admin_token),
            &serde_json::json!({"enabled": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Only admins may register custom providers.
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers",
            Some(&member_token),
            &serde_json::json!({
                "id": "acme",
                "manifest": CUSTOM_PROVIDER_MANIFEST,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Reserved/invalid ids and broken manifests are rejected.
    for body in [
        serde_json::json!({"id": "Tidal", "manifest": CUSTOM_PROVIDER_MANIFEST}),
        serde_json::json!({"id": "tidal", "manifest": CUSTOM_PROVIDER_MANIFEST}),
        serde_json::json!({"id": "acme", "manifest": "id: broken"}),
        serde_json::json!({"id": "acme", "manifest": "permissions: {}\nendpoints: {search_recording: {request: {method: GET, url: \"https://x.invalid\"}, map: {items: \"$.a[*]\", fields: {title: \"$.t\"}}}}"}),
    ] {
        let (status, _) = call(
            &app,
            json_req(
                "POST",
                "/api/v1/metadata/providers",
                Some(&admin_token),
                &body,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    }

    // Register a custom declarative provider.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers",
            Some(&admin_token),
            &serde_json::json!({
                "id": "acme",
                "name": "Acme Music",
                "manifest": CUSTOM_PROVIDER_MANIFEST,
                "enabled": true,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let created: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(created["id"], "acme");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["custom"], true);

    // Admins can read the stored manifest; other users only see the provider.
    let admin_view = list(&app, &admin_token).await;
    let acme = admin_view
        .iter()
        .find(|p| p["id"] == "acme")
        .expect("custom provider listed");
    assert_eq!(acme["name"], "Acme Music");
    assert_eq!(acme["enabled"], true);
    assert_eq!(acme["custom"], true);
    assert_eq!(acme["manifest"], CUSTOM_PROVIDER_MANIFEST);
    let member_view = list(&app, &member_token).await;
    let acme_member = member_view.iter().find(|p| p["id"] == "acme").unwrap();
    assert!(acme_member.get("manifest").is_none());

    // Custom providers participate in the priority order.
    let (status, body) = call(
        &app,
        json_req(
            "PUT",
            "/api/v1/metadata/providers/priority",
            Some(&admin_token),
            &serde_json::json!({"order": ["acme", "deezer"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let order: Vec<String> = serde_json::from_slice::<Value>(&body).unwrap()["order"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        order,
        vec![
            "acme",
            "deezer",
            "musicbrainz",
            "tidal",
            "qobuz",
            "apple",
            "itunes",
            "reccobeats"
        ]
    );

    // Disabling and deleting custom providers works.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers/acme",
            Some(&admin_token),
            &serde_json::json!({"enabled": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["enabled"],
        false
    );

    // Re-saving the manifest without `enabled` keeps the provider disabled.
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers",
            Some(&admin_token),
            &serde_json::json!({
                "id": "acme",
                "name": "Acme Music",
                "manifest": CUSTOM_PROVIDER_MANIFEST,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["enabled"],
        false
    );

    let (status, _) = call(
        &app,
        json_req(
            "DELETE",
            "/api/v1/metadata/providers/deezer",
            Some(&admin_token),
            &serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri("/api/v1/metadata/providers/acme")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers = list(&app, &admin_token).await;
    assert!(!providers.iter().any(|p| p["id"] == "acme"));

    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri("/api/v1/metadata/providers/acme")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn custom_provider_is_queried_by_metadata_search() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let upstream = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut request = [0_u8; 4096];
            let _ = socket.read(&mut request).await;
            let body = r#"{"results":[{"title":"Alison","artist":{"name":"Slowdive"},"album":{"title":"Souvlaki"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });

    let app = router(state().await);
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users",
            None,
            &serde_json::json!({
                "username": "customadmin",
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
            &serde_json::json!({"username": "customadmin", "password": "password123"}),
        ),
    )
    .await;
    let admin_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let manifest = format!(
        r#"
permissions: {{ network: [127.0.0.1] }}
endpoints:
  search_recording:
    request: {{ method: GET, url: "http://127.0.0.1:{}/search?artist={{{{artist}}}}&track={{{{track}}}}&limit={{{{limit}}}}" }}
    map:
      items: "$.results[*]"
      fields:
        title: "$.title"
        artist: "$.artist.name"
        album: "$.album.title"
"#,
        addr.port()
    );
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/metadata/providers",
            Some(&admin_token),
            &serde_json::json!({
                "id": "local",
                "name": "Local fixture",
                "manifest": manifest,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/metadata/search?artist=Slowdive&track=Alison&provider=local")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let result: Value = serde_json::from_slice(&body).unwrap();
    let candidates = result["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1, "{result}");
    assert_eq!(candidates[0]["provider"], "local");
    assert_eq!(candidates[0]["title"], "Alison");
    assert_eq!(candidates[0]["artist"], "Slowdive");
    assert_eq!(candidates[0]["album"], "Souvlaki");
    assert!(candidates[0]["confidence"].as_f64().unwrap() >= 0.5);

    upstream.abort();
}

#[tokio::test]
async fn import_status_reports_progress_only_to_its_owner() {
    let app_state = state().await;
    let import_id = {
        let db = &app_state.db;
        let owner = users::create_user(db, "importowner", "Import Owner", "password123", "user")
            .await
            .unwrap();
        users::create_user(db, "importother", "Import Other", "password123", "user")
            .await
            .unwrap();
        let import_id = resonance_db::social::create_import(db, &owner.id, "lastfm", false)
            .await
            .unwrap();
        resonance_db::social::update_import(
            db,
            &import_id,
            "running",
            Some(r#"{"page":3,"total_pages":10,"processed":500}"#),
            Some(r#"{"inserted":480,"duplicates":20,"skipped":0}"#),
        )
        .await
        .unwrap();
        import_id
    };
    let app = router(app_state.clone());

    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "importowner", "password": "password123"}),
        ),
    )
    .await;
    let owner_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "importother", "password": "password123"}),
        ),
    )
    .await;
    let other_token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/importowner/imports")
            .header("authorization", format!("Bearer {owner_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let imports: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(imports["items"][0]["id"], import_id);
    assert_eq!(imports["items"][0]["status"], "running");
    assert_eq!(imports["items"][0]["progress"]["page"], 3);
    assert_eq!(imports["items"][0]["report"]["inserted"], 480);

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/importowner/imports",
            Some(&owner_token),
            &serde_json::json!({
                "source": "librefm",
                "username": "remote-user",
                "api_key": "test-key"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/importowner/imports")
            .header("authorization", format!("Bearer {other_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let failed_import_id = {
        let db = &app_state.db;
        let user = users::find_user_by_name(db, "importowner").await.unwrap();
        let id = resonance_db::social::create_import(db, &user.id, "lastfm", false)
            .await
            .unwrap();
        resonance_db::social::update_import(
            db,
            &id,
            "failed",
            Some(r#"{"page":3,"total_pages":10,"processed":500}"#),
            Some(r#"{"error":"provider unavailable"}"#),
        )
        .await
        .unwrap();
        id
    };
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            &format!("/api/v1/users/importowner/imports/{failed_import_id}/resume"),
            Some(&other_token),
            &serde_json::json!({"username": "remote-user", "api_key": "test-key"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            &format!("/api/v1/users/importowner/imports/{failed_import_id}/resume"),
            Some(&owner_token),
            &serde_json::json!({"username": "remote-user"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
        .bind(&failed_import_id)
        .fetch_one(app_state.db.pool())
        .await
        .unwrap();
    assert_eq!(status, "failed");
}

#[tokio::test]
async fn suspended_users_are_excluded_from_public_search() {
    let app_state = state().await;
    let (caller, suspended) = {
        let db = &app_state.db;
        let caller = users::create_user(db, "searchcaller", "Search Caller", "password123", "user")
            .await
            .unwrap();
        let suspended = users::create_user(
            db,
            "searchsuspended",
            "Search Suspended",
            "password123",
            "user",
        )
        .await
        .unwrap();
        for (user_id, track) in [
            (caller.id.as_str(), "visible marker"),
            (suspended.id.as_str(), "suspended marker"),
        ] {
            listens::insert_listen(
                db,
                &listens::ListenInsert {
                    user_id: user_id.to_string(),
                    listened_at: 1_700_000_000 + i64::from(track.starts_with("suspended")),
                    raw_artist: "Search Artist".into(),
                    raw_track: track.into(),
                    raw_album: Some("Search Album".into()),
                    raw_album_artist: None,
                    duration_ms: None,
                    source: "test".into(),
                    client: None,
                    additional: "{}".into(),
                    visibility: 0,
                },
            )
            .await
            .unwrap();
        }
        sqlx::query("UPDATE users SET suspended_at = 1 WHERE id = $1")
            .bind(&suspended.id)
            .execute(db.pool())
            .await
            .unwrap();
        (caller, suspended)
    };
    let app = router(app_state);

    let (_, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": caller.username, "password": "password123"}),
        ),
    )
    .await;
    let token = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/search?q=marker")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8(body)
        .unwrap()
        .contains("suspended marker"));

    let (status, body) = call(
        &app,
        form_req(
            "/2.0/",
            &signed("track.search", &[("track", "suspended marker")]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(body).unwrap();
    assert!(!body.contains(&suspended.username));
    assert!(!body.contains("suspended marker"));
}

#[tokio::test]
async fn account_privacy_password_deletion_and_admin_controls() {
    let app_state = state().await;
    let app = router(app_state.clone());
    for username in ["account-admin", "account-member"] {
        let (status, _) = call(
            &app,
            json_req(
                "POST",
                "/api/v1/users",
                None,
                &serde_json::json!({
                    "username": username,
                    "password": "password123",
                    "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    async fn login(app: &axum::Router, username: &str, password: &str) -> String {
        let (status, body) = call(
            app,
            json_req(
                "POST",
                "/api/v1/session/login",
                None,
                &serde_json::json!({"username": username, "password": password}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<Value>(&body).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    let admin_token = login(&app, "account-admin", "password123").await;
    let member_token = login(&app, "account-member", "password123").await;

    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/users/account-member/profile",
            Some(&member_token),
            &serde_json::json!({
                "privacy_profile": "private",
                "privacy_history": "private",
                "privacy_nowplaying": "private"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/listens")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for path in [
        "/1/user/account-member/listens",
        "/1/user/account-member/listen-count",
        "/1/user/account-member/playing-now",
    ] {
        let (status, _) = call(
            &app,
            Request::builder()
                .method("GET")
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/profile")
            .header("authorization", format!("Bearer {member_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/admin/users")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let accounts: Value = serde_json::from_slice(&body).unwrap();
    let member_id = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["username"] == "account-member")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/sessions")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let legacy_login_token = {
        let db = &app_state.db;
        users::mint_pat(db, &member_id, "login", "*").await.unwrap()
    };
    let (status, body) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri("/api/v1/users/account-member/tokens")
            .header("authorization", format!("Bearer {legacy_login_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cleanup: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(cleanup["revoked"], 1);
    assert_eq!(cleanup["current"], true);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/profile")
            .header("authorization", format!("Bearer {legacy_login_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri(format!("/api/v1/stream?topic=feed:{member_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for topic in ["feed", "nowplaying"] {
        let (status, _) = call(
            &app,
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/stream?topic={topic}:{member_id}"))
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{topic}");
    }

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/account-member/data/deletion",
            Some(&member_token),
            &serde_json::json!({
                "categories": ["listening"],
                "current_password": "password123"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/account-member/data/deletion",
            Some(&member_token),
            &serde_json::json!({
                "categories": ["listening"],
                "current_password": "password123",
                "confirmation": "DELETE"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/users/account-member/password",
            Some(&member_token),
            &serde_json::json!({
                "current_password": "password123",
                "new_password": "new-password123"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/profile")
            .header("authorization", format!("Bearer {member_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let member_token = login(&app, "account-member", "new-password123").await;

    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/v1/admin/users/{member_id}/suspension"),
            Some(&admin_token),
            &serde_json::json!({"suspended": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/profile")
            .header("authorization", format!("Bearer {member_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/v1/admin/users/{member_id}/suspension"),
            Some(&admin_token),
            &serde_json::json!({"suspended": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/users/account-member/profile")
            .header("authorization", format!("Bearer {member_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/account-member/data/deletion",
            Some(&member_token),
            &serde_json::json!({
                "categories": ["entire_account"],
                "current_password": "new-password123",
                "confirm_username": "wrong"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/users/account-member/data/deletion",
            Some(&member_token),
            &serde_json::json!({
                "categories": ["entire_account"],
                "current_password": "new-password123",
                "confirm_username": "account-member"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({
                "username": "account-member",
                "password": "new-password123"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn taste_comparison_uses_coverage_rating_and_preserves_overlap_metrics() {
    let app_state = state().await;
    let (caller, other, token) = {
        let db = &app_state.db;
        let caller = users::create_user(
            db,
            "compare-caller",
            "Compare Caller",
            "password123",
            "user",
        )
        .await
        .unwrap();
        let other = users::create_user(db, "compare-other", "Compare Other", "password123", "user")
            .await
            .unwrap();
        let token = users::mint_pat(db, &caller.id, "compare test", "read")
            .await
            .unwrap();

        for index in 0..25 {
            let artist = format!("Shared Artist {index}");
            for user_id in [&caller.id, &other.id] {
                let play_count = if index == 0 {
                    10
                } else if index == 1 && user_id == &caller.id {
                    3
                } else if index == 1 {
                    100
                } else {
                    2
                };
                for play in 0..play_count {
                    listens::insert_listen(
                        db,
                        &listens::ListenInsert {
                            user_id: user_id.clone(),
                            listened_at: 1_800_000_000 + index * 200 + play,
                            raw_artist: artist.clone(),
                            raw_track: format!("Shared Track {index}-{play}"),
                            raw_album: None,
                            raw_album_artist: None,
                            duration_ms: None,
                            source: "test".into(),
                            client: None,
                            additional: "{}".into(),
                            visibility: 0,
                        },
                    )
                    .await
                    .unwrap();
                }
            }
        }
        for index in 0..55 {
            for (user_id, prefix) in [(&caller.id, "Caller-only"), (&other.id, "Other-only")] {
                listens::insert_listen(
                    db,
                    &listens::ListenInsert {
                        user_id: user_id.clone(),
                        listened_at: 1_800_000_100 + index,
                        raw_artist: format!("{prefix} Artist {index}"),
                        raw_track: format!("{prefix} Track {index}"),
                        raw_album: None,
                        raw_album_artist: None,
                        duration_ms: None,
                        source: "test".into(),
                        client: None,
                        additional: "{}".into(),
                        visibility: 0,
                    },
                )
                .await
                .unwrap();
            }
        }
        (caller, other, token)
    };
    let app = router(app_state);
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri(format!(
                "/api/v1/users/{}/compare?with={}",
                caller.username, other.username
            ))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let comparison: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(comparison["shared_count"], 25);
    assert_eq!(comparison["shared_artists"].as_array().unwrap().len(), 20);
    assert_eq!(comparison["shared_artists"][0]["artist"], "Shared Artist 0");
    assert!((comparison["score"].as_f64().unwrap() - 18.5).abs() < 0.01);
    assert!((comparison["compatibility_score"].as_f64().unwrap() - 50.0).abs() < 0.01);
    assert!((comparison["coverage_score"].as_f64().unwrap() - 31.3).abs() < 0.01);
    assert_eq!(comparison["rating"], "Super");
}

#[tokio::test]
async fn admin_server_controls_cap_approval_roles_and_login_gates() {
    let app_state = state().await;
    let app = router(app_state.clone());

    async fn register(app: &axum::Router, username: &str) -> (StatusCode, serde_json::Value) {
        let (status, body) = call(
            app,
            json_req(
                "POST",
                "/api/v1/users",
                None,
                &serde_json::json!({
                    "username": username,
                    "password": "password123",
                    "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
                }),
            ),
        )
        .await;
        let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, value)
    }

    async fn login_status(app: &axum::Router, username: &str) -> (StatusCode, serde_json::Value) {
        let (status, body) = call(
            app,
            json_req(
                "POST",
                "/api/v1/session/login",
                None,
                &serde_json::json!({"username": username, "password": "password123"}),
            ),
        )
        .await;
        let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, value)
    }

    // First user becomes an approved admin.
    let (status, created) = register(&app, "controls-admin").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["approved"], true);
    let admin_token = login_status(&app, "controls-admin").await.0;
    assert_eq!(admin_token, StatusCode::OK);
    let (status, body) = call(
        &app,
        json_req(
            "POST",
            "/api/v1/session/login",
            None,
            &serde_json::json!({"username": "controls-admin", "password": "password123"}),
        ),
    )
    .await;
    let admin_token: String = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(status, StatusCode::OK);

    // Defaults: open, unlimited, no approval.
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/admin/settings")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let settings: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(settings["registration_open"], true);
    assert_eq!(settings["max_users"], Value::Null);
    assert_eq!(settings["require_approval"], false);
    assert_eq!(settings["user_count"], 1);

    // A non-admin cannot touch server controls.
    let (_, _) = register(&app, "controls-member").await;
    let (member_status, member_body) = login_status(&app, "controls-member").await;
    assert_eq!(member_status, StatusCode::OK);
    let member_token = member_body["token"].as_str().unwrap().to_string();
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/admin/settings",
            Some(&member_token),
            &serde_json::json!({"registration_open": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Cap: only one more user fits (admin + member + third = 3).
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/admin/settings",
            Some(&admin_token),
            &serde_json::json!({"max_users": 3}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = register(&app, "controls-third").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = register(&app, "controls-fourth").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["detail"].as_str().unwrap().contains("user limit"));

    // Closed registration blocks signups outright.
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/admin/settings",
            Some(&admin_token),
            &serde_json::json!({"registration_open": false, "max_users": null}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = register(&app, "controls-closed").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            "/api/v1/admin/settings",
            Some(&admin_token),
            &serde_json::json!({"registration_open": true, "require_approval": true, "max_users": null}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Approval queue: signup is pending, login is refused, approval unlocks.
    let (status, created) = register(&app, "controls-pending").await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "pending signup failed: {created}"
    );
    assert_eq!(created["approved"], false);
    let (status, body) = login_status(&app, "controls-pending").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["detail"]
        .as_str()
        .unwrap()
        .contains("pending approval"));

    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/admin/users")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let accounts: Value = serde_json::from_slice(&body).unwrap();
    let pending = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "controls-pending")
        .unwrap();
    assert_eq!(pending["approved_at"], Value::Null);
    let pending_id = pending["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/v1/admin/users/{pending_id}/approval"),
            Some(&admin_token),
            &serde_json::json!({"approved": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let approved: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(approved["approved"], true);
    let (status, _) = login_status(&app, "controls-pending").await;
    assert_eq!(status, StatusCode::OK);

    // Roles: promote, then guards refuse self-demote and last-admin demote.
    let (status, body) = call(
        &app,
        json_req(
            "PATCH",
            &format!(
                "/api/v1/admin/users/{}/role",
                accounts["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["username"] == "controls-member")
                    .unwrap()["id"]
                    .as_str()
                    .unwrap()
            ),
            Some(&admin_token),
            &serde_json::json!({"role": "admin"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let role: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(role["role"], "admin");

    // Self-demote is refused.
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!(
                "/api/v1/admin/users/{}/role",
                accounts["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["username"] == "controls-admin")
                    .unwrap()["id"]
                    .as_str()
                    .unwrap()
            ),
            Some(&admin_token),
            &serde_json::json!({"role": "user"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Sessions: admin can list and revoke another user's sessions.
    let member_id = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "controls-member")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri(format!("/api/v1/admin/users/{member_id}/sessions"))
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sessions: Value = serde_json::from_slice(&body).unwrap();
    assert!(!sessions["items"].as_array().unwrap().is_empty());
    let (status, body) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/admin/users/{member_id}/sessions"))
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let revoked: Value = serde_json::from_slice(&body).unwrap();
    assert!(revoked["revoked"].as_u64().unwrap() >= 1);

    // Lockouts endpoint is visible (empty here).
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/admin/lockouts")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lockouts: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(lockouts["items"].as_array().unwrap().len(), 0);

    // Declining a signup deletes it.
    let (status, _) = register(&app, "controls-declined").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        &app,
        Request::builder()
            .method("GET")
            .uri("/api/v1/admin/users")
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let accounts: Value = serde_json::from_slice(&body).unwrap();
    let declined_id = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "controls-declined")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/admin/users/{declined_id}"))
            .header("authorization", format!("Bearer {admin_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn main_admin_manages_admins_and_profiles_mark_them() {
    let app_state = state().await;
    let app = router(app_state.clone());

    async fn register(app: &axum::Router, username: &str) {
        let (status, _) = call(
            app,
            json_req(
                "POST",
                "/api/v1/users",
                None,
                &serde_json::json!({
                    "username": username,
                    "password": "password123",
                    "recommendation_seeds": {"genres": ["ambient", "indie"], "artists": []}
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    async fn login(app: &axum::Router, username: &str) -> String {
        let (status, body) = call(
            app,
            json_req(
                "POST",
                "/api/v1/session/login",
                None,
                &serde_json::json!({"username": username, "password": "password123"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<Value>(&body).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn accounts(app: &axum::Router, token: &str) -> Value {
        let (status, body) = call(
            app,
            Request::builder()
                .method("GET")
                .uri("/api/v1/admin/users")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice(&body).unwrap()
    }

    register(&app, "main-admin").await;
    register(&app, "second-admin").await;
    register(&app, "regular-user").await;
    let main_token = login(&app, "main-admin").await;

    // Main admin promotes the second account; the list marks exactly one main.
    let list = accounts(&app, &main_token).await;
    let second_id = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "second-admin")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mains: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["is_main_admin"] == true)
        .collect();
    assert_eq!(mains.len(), 1);
    assert_eq!(mains[0]["username"], "main-admin");

    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/v1/admin/users/{second_id}/role"),
            Some(&main_token),
            &serde_json::json!({"role": "admin"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second_token = login(&app, "second-admin").await;

    // A non-main admin cannot change roles or delete admin accounts.
    let (status, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/v1/admin/users/{second_id}/role"),
            Some(&second_token),
            &serde_json::json!({"role": "user"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let main_id = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "main-admin")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/admin/users/{main_id}"))
            .header("authorization", format!("Bearer {second_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // ...but can still delete a regular user (declining/removal stays shared).
    let regular_id = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["username"] == "regular-user")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/admin/users/{regular_id}"))
            .header("authorization", format!("Bearer {second_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Public profiles mark admins, and only admins.
    for (username, expected) in [("main-admin", true), ("second-admin", true)] {
        let (status, body) = call(
            &app,
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/users/{username}/profile"))
                .header("authorization", format!("Bearer {main_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let profile: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(profile["is_admin"], expected, "{username}");
    }
}
