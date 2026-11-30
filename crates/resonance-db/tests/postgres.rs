//! Live-Postgres backend test (migration plan §1).
//!
//! Runs the shared query set against a real PostgreSQL when
//! `TEST_DATABASE_URL` is set (CI `postgres` job); skips silently otherwise
//! so local runs without Docker stay green. `Db::connect` applies the
//! versioned DDL in `migrations/postgres/` automatically.

use resonance_db::{db::Db, db::Dialect};

#[tokio::test]
async fn postgres_backend_runs_the_shared_query_set() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let db = Db::connect(&url).await.unwrap();
    assert_eq!(db.dialect(), Dialect::Postgres);

    resonance_db::settings::seed_defaults(&db, true)
        .await
        .unwrap();
    let settings = resonance_db::settings::get_all(&db).await.unwrap();
    assert!(settings.registration_open);

    let user = resonance_db::users::create_user(&db, "pg-user", "PG User", "password1", "user")
        .await
        .unwrap();
    assert!(user.approved_at.is_some());

    let (id, fresh) = resonance_db::listens::insert_listen(
        &db,
        &resonance_db::listens::ListenInsert {
            user_id: user.id.clone(),
            listened_at: 1_700_000_000,
            raw_artist: "Slowdive".into(),
            raw_track: "Alison".into(),
            raw_album: None,
            raw_album_artist: None,
            duration_ms: Some(200_000),
            source: "test".into(),
            client: None,
            additional: "{}".into(),
            visibility: 0,
        },
    )
    .await
    .unwrap();
    assert!(fresh);
    // Idempotent retry returns the same row.
    let (id2, fresh2) = resonance_db::listens::insert_listen(
        &db,
        &resonance_db::listens::ListenInsert {
            user_id: user.id.clone(),
            listened_at: 1_700_000_000,
            raw_artist: "Slowdive".into(),
            raw_track: "Alison".into(),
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
    assert!(!fresh2 && id2 == id);

    let recent = resonance_db::listens::recent_listens(&db, &user.id, 10, None)
        .await
        .unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].raw_track, "Alison");

    let import_id = resonance_db::social::create_import(&db, &user.id, "test", false)
        .await
        .unwrap();
    assert!(
        resonance_db::social::update_active_import(&db, &import_id, "running", None, None)
            .await
            .unwrap()
    );
    resonance_db::social::follow(&db, &user.id, &user.id)
        .await
        .expect_err("self-follow is refused");

    // Cleanup so reruns stay hermetic.
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(&user.id)
        .execute(db.pool())
        .await
        .unwrap();
}
