//! `resonance` single binary (SPEC §3.1, §19).
//!
//! `resonance all-in-one` runs every service in one process;
//! `resonance <service>` isolates one. `resonance admin …` covers the
//! operator jobs from §17.

use clap::{Parser, Subcommand};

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
    },
    /// Run one service in isolation.
    Service {
        name: String,
    },
    /// Operator jobs: migrate, rebuild-stats, re-resolve, export, import.
    Admin {
        #[command(subcommand)]
        job: AdminJob,
    },
}

#[derive(Debug, Subcommand)]
enum AdminJob {
    Migrate,
    RebuildStats,
    ReResolve,
    Export { user: String },
    Import { user: String, from: String },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::AllInOne { listen } => {
            let app = resonance_server::router();
            let listener = tokio::net::TcpListener::bind(&listen)
                .await
                .expect("bind listen address");
            println!("resonance all-in-one listening on {listen}");
            axum::serve(listener, app).await.expect("serve");
        }
        Command::Service { name } => {
            println!("starting service: {name}");
        }
        Command::Admin { job } => {
            println!("admin job: {job:?} (not yet implemented)");
        }
    }
}
