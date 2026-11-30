//! `resonance` single binary (SPEC §3.1, §19).
//!
//! `resonance all-in-one` runs every service in one process;
//! `resonance admin …` covers the operator jobs from §17.
//!
//! Storage is selected by `--database-url` (`DATABASE_URL` env): a
//! `postgres://…` URL serves the Community/Public profile, anything else a
//! `sqlite:` URL (or a plain file path, the Solo default).

use clap::{Parser, Subcommand};
use resonance_server::{state::open_db, AppState, ResConfig};

#[derive(Debug, Parser)]
#[command(name = "resonance", about = "Your last music scrobbler.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Shared storage flags: `--database-url` wins, otherwise `--db` is treated
/// as a Solo SQLite file path (bare paths get a `sqlite://` URL).
#[derive(Debug, Clone, clap::Args)]
struct Storage {
    /// Full database URL. Postgres selects the Community/Public profile.
    #[arg(long, env = "DATABASE_URL")]
    database_url: Option<String>,
    /// Solo SQLite file (ignored when --database-url is set).
    #[arg(long, default_value = "resonance.sqlite")]
    db: String,
}

fn storage_url(storage: &Storage) -> String {
    if let Some(url) = &storage.database_url {
        return url.clone();
    }
    if storage.db.contains("://") || storage.db == ":memory:" {
        return storage.db.clone();
    }
    format!("sqlite://{}?mode=rwc", storage.db)
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run all services in one process (default profile).
    AllInOne {
        #[command(flatten)]
        storage: Storage,
        #[arg(long, default_value = "127.0.0.1:4040")]
        listen: String,
        /// Accept any api_key and skip api_sig (self-host convenience).
        #[arg(long, default_value_t = false)]
        relaxed_signature: bool,
        /// Allow open registration on native API + web.
        #[arg(long, default_value_t = true)]
        registration_open: bool,
    },
    /// Operator jobs: create users and API clients.
    Admin {
        #[command(subcommand)]
        job: AdminJob,
    },
}

#[derive(Debug, Subcommand)]
enum AdminJob {
    /// Rebuild derived aggregates from the listen log (§13).
    RebuildStats {
        #[command(flatten)]
        storage: Storage,
        #[arg(long)]
        user: Option<String>,
    },
    /// Generate missing Jina track vectors and rebuild taste profiles.
    RebuildRecommendationEmbeddings {
        #[command(flatten)]
        storage: Storage,
    },
    /// Pump the outbound delivery queue once (cron use).
    DeliverOnce {
        #[command(flatten)]
        storage: Storage,
    },
    /// Create a user. First user becomes admin.
    CreateUser {
        #[command(flatten)]
        storage: Storage,
        username: String,
        password: String,
    },
    /// Register an API client (own keys, §4.1.3).
    CreateClient {
        #[command(flatten)]
        storage: Storage,
        name: String,
    },
    /// Copy a Solo SQLite file into the configured database (§7).
    ImportSqlite {
        /// Source Solo SQLite file.
        file: String,
        #[command(flatten)]
        storage: Storage,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::AllInOne {
            storage,
            listen,
            relaxed_signature,
            registration_open,
        } => {
            let url = storage_url(&storage);
            // Outbound delivery pump on its own connection: no contention
            // with serving, on either backend (§12.3).
            let pump_url = url.clone();
            tokio::spawn(async move {
                let pump_db = match resonance_db::db::Db::connect(&pump_url).await {
                    Ok(db) => db,
                    Err(e) => {
                        eprintln!("delivery pump: cannot connect: {e}");
                        return;
                    }
                };
                loop {
                    let stats = resonance_sync::delivery::pump_once(&pump_db).await;
                    if stats.delivered + stats.retried + stats.dead_lettered > 0 {
                        println!(
                            "delivery pump: {} delivered, {} retried, {} dead-lettered",
                            stats.delivered, stats.retried, stats.dead_lettered
                        );
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                }
            });
            if relaxed_signature {
                eprintln!("WARNING: relaxed-signature mode is on; api_sig is not verified");
            }
            let db = open_db(&url, registration_open)
                .await
                .expect("open database");
            let state = AppState::new(
                db,
                ResConfig {
                    relaxed_signature,
                    registration_open,
                    ..ResConfig::default()
                },
            );
            let app = resonance_server::router(state);
            let listener = tokio::net::TcpListener::bind(&listen)
                .await
                .expect("bind listen address");
            println!("resonance all-in-one listening on {listen} (db: {url})");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .expect("serve");
        }
        Command::Admin { job } => match job {
            AdminJob::DeliverOnce { storage } => {
                let db = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open database");
                let stats = resonance_sync::delivery::pump_once(&db).await;
                println!(
                    "delivered: {}, retried: {}, dead-lettered: {}",
                    stats.delivered, stats.retried, stats.dead_lettered
                );
            }
            AdminJob::RebuildStats { storage, user } => {
                let db = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open database");
                match user {
                    Some(name) => {
                        let u = resonance_db::users::find_user_by_name(&db, &name)
                            .await
                            .expect("user lookup");
                        let n = resonance_db::stats::rebuild_user(&db, &u.id)
                            .await
                            .expect("rebuild");
                        println!("rebuilt {n} aggregate cells for {name}");
                    }
                    None => {
                        let rows: Vec<(String, String)> =
                            sqlx::query_as("SELECT id, username FROM users")
                                .fetch_all(db.pool())
                                .await
                                .expect("list users");
                        let mut total = 0i64;
                        for (id, name) in rows {
                            let n = resonance_db::stats::rebuild_user(&db, &id)
                                .await
                                .expect("rebuild");
                            println!("rebuilt {n} aggregate cells for {name}");
                            total += n;
                        }
                        println!("total: {total} cells");
                    }
                }
            }
            AdminJob::RebuildRecommendationEmbeddings { storage } => {
                let db = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open database");
                match resonance_server::recommendation_engine::rebuild_embeddings_for_db(&db).await
                {
                    Ok((tracks, profiles)) => println!(
                        "embedded {tracks} catalog tracks; rebuilt {profiles} taste profiles"
                    ),
                    Err(error) => {
                        eprintln!("recommendation embedding rebuild failed: {error}");
                        std::process::exit(1);
                    }
                }
            }
            AdminJob::CreateUser {
                storage,
                username,
                password,
            } => {
                let db = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open database");
                let empty: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
                    .fetch_one(db.pool())
                    .await
                    .unwrap_or(0);
                let role = if empty == 0 { "admin" } else { "user" };
                match resonance_db::users::create_user(&db, &username, &username, &password, role)
                    .await
                {
                    Ok(u) => println!("created user {} with role {role}", u.username),
                    Err(e) => {
                        eprintln!("error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            AdminJob::CreateClient { storage, name } => {
                let db = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open database");
                let api_key = resonance_core::auth::new_token();
                let secret = resonance_core::auth::new_token();
                sqlx::query("INSERT INTO api_clients (api_key, secret, name) VALUES ($1, $2, $3)")
                    .bind(&api_key)
                    .bind(&secret)
                    .bind(&name)
                    .execute(db.pool())
                    .await
                    .expect("insert client");
                println!("api_key: {api_key}\nsecret: {secret}");
            }
            AdminJob::ImportSqlite { storage, file } => {
                let src_url = if file.contains("://") {
                    file.clone()
                } else {
                    format!("sqlite://{file}?mode=ro")
                };
                let src = resonance_db::db::Db::connect(&src_url)
                    .await
                    .expect("open source SQLite file");
                let dst = open_db(&storage_url(&storage), true)
                    .await
                    .expect("open target database");
                match resonance_db::import_sqlite::import_sqlite_file(&src, &dst).await {
                    Ok(stats) => {
                        for (table, n) in &stats.tables {
                            if *n > 0 {
                                println!("{table}: {n} rows");
                            }
                        }
                        println!("total: {} rows", stats.total_rows);
                    }
                    Err(e) => {
                        eprintln!("import failed: {e}");
                        std::process::exit(1);
                    }
                }
            }
        },
    }
}
