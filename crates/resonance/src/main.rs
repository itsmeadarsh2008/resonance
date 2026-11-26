//! `resonance` single binary (SPEC §3.1, §19).
//!
//! `resonance all-in-one` runs every service in one process;
//! `resonance admin …` covers the operator jobs from §17.

use clap::{Parser, Subcommand};
use resonance_server::{AppState, ResConfig};

#[derive(Debug, Parser)]
#[command(name = "resonance", about = "Your last music scrobbler.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run all services in one process (default profile).
    AllInOne {
        #[arg(long, default_value = "127.0.0.1:4040")]
        listen: String,
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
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
        #[arg(long)]
        user: Option<String>,
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
    },
    /// Generate missing Jina track vectors and rebuild taste profiles.
    RebuildRecommendationEmbeddings {
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
    },
    /// Pump the outbound delivery queue once (cron use).
    DeliverOnce {
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
    },
    /// Create a user. First user becomes admin.
    CreateUser {
        username: String,
        password: String,
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
    },
    /// Register an API client (own keys, §4.1.3).
    CreateClient {
        name: String,
        #[arg(long, default_value = "resonance.sqlite")]
        db: String,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::AllInOne {
            listen,
            db,
            relaxed_signature,
            registration_open,
        } => {
            // Outbound delivery pump on a dedicated OS thread with its own
            // connection and runtime: no lock contention with serving (§12.3).
            let pump_db = db.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("pump runtime");
                rt.block_on(async move {
                    let conn = resonance_db::open(&pump_db).expect("open database for pump");
                    loop {
                        let stats = resonance_sync::delivery::pump_once(&conn).await;
                        if stats.delivered + stats.retried + stats.dead_lettered > 0 {
                            println!(
                                "delivery pump: {} delivered, {} retried, {} dead-lettered",
                                stats.delivered, stats.retried, stats.dead_lettered
                            );
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    }
                });
            });
            if relaxed_signature {
                eprintln!("WARNING: relaxed-signature mode is on; api_sig is not verified");
            }
            let conn = resonance_db::open(&db).expect("open database");
            let state = AppState::new(
                conn,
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
            println!("resonance all-in-one listening on {listen} (db: {db})");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .expect("serve");
        }
        Command::Admin { job } => match job {
            AdminJob::DeliverOnce { db } => {
                let conn = resonance_db::open(&db).expect("open database");
                let stats = resonance_sync::delivery::pump_once(&conn).await;
                println!(
                    "delivered: {}, retried: {}, dead-lettered: {}",
                    stats.delivered, stats.retried, stats.dead_lettered
                );
            }
            AdminJob::RebuildStats { user, db } => {
                let conn = resonance_db::open(&db).expect("open database");
                match user {
                    Some(name) => {
                        let u = resonance_db::users::find_user_by_name(&conn, &name)
                            .expect("user lookup");
                        let n = resonance_db::stats::rebuild_user(&conn, &u.id).expect("rebuild");
                        println!("rebuilt {n} aggregate cells for {name}");
                    }
                    None => {
                        let mut total = 0i64;
                        let mut stmt = conn.prepare("SELECT id, username FROM users").unwrap();
                        let rows: Vec<(String, String)> = stmt
                            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                            .unwrap()
                            .filter_map(|r| r.ok())
                            .collect();
                        for (id, name) in rows {
                            let n = resonance_db::stats::rebuild_user(&conn, &id).expect("rebuild");
                            println!("rebuilt {n} aggregate cells for {name}");
                            total += n;
                        }
                        println!("total: {total} cells");
                    }
                }
            }
            AdminJob::RebuildRecommendationEmbeddings { db } => {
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
                username,
                password,
                db,
            } => {
                let conn = resonance_db::open(&db).expect("open database");
                let empty: i64 = conn
                    .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                    .unwrap_or(0);
                let role = if empty == 0 { "admin" } else { "user" };
                match resonance_db::users::create_user(&conn, &username, &username, &password, role)
                {
                    Ok(u) => println!("created user {} with role {role}", u.username),
                    Err(e) => {
                        eprintln!("error: {e}");
                        std::process::exit(1);
                    }
                }
            }
            AdminJob::CreateClient { name, db } => {
                let conn = resonance_db::open(&db).expect("open database");
                let api_key = resonance_core::auth::new_token();
                let secret = resonance_core::auth::new_token();
                conn.execute(
                    "INSERT INTO api_clients (api_key, secret, name) VALUES (?1,?2,?3)",
                    rusqlite::params![api_key, secret, name],
                )
                .expect("insert client");
                println!("api_key: {api_key}\nsecret: {secret}");
            }
        },
    }
}
