//! `piqueld-relay`: serves the push relay over HTTP on a local address, for
//! a reverse proxy that terminates HTTPS in front of it. It logs at `info`
//! unless `RUST_LOG` says otherwise.

use clap::Parser;
use piqueld_core::ErrorChain as _;
use piqueld_relay::{Relay, Unconfigured};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// How often idle installations are pruned.
const PRUNE_INTERVAL: Duration = Duration::from_hours(1);

/// The push relay that piqueld installations enroll with to alert phones.
#[derive(Parser)]
#[command(version)]
struct Arguments {
    /// The address to serve HTTP on.
    #[arg(long, default_value = "127.0.0.1:8470")]
    listen: SocketAddr,
    /// The `SQLite` database holding installations and subscriptions,
    /// created if missing.
    #[arg(long)]
    database: PathBuf,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(tracing_subscriber::filter::LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();
    let arguments = Arguments::parse();
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&arguments.database)
                .create_if_missing(true)
                .foreign_keys(true)
                .journal_mode(SqliteJournalMode::Wal),
        )
        .await?;
    let relay = Relay::open(pool, Arc::new(Unconfigured)).await?;
    let pruning = relay.clone();
    tokio::spawn(async move {
        let mut ticks = piqueld_core::wait::ticks(PRUNE_INTERVAL);
        loop {
            ticks.tick().await;
            match pruning.prune().await {
                Ok(removed) => tracing::info!(removed, "pruned idle installations"),
                Err(error) => {
                    tracing::error!(error = %error.chain(), "couldn't prune idle installations");
                }
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(arguments.listen).await?;
    tracing::info!(address = %arguments.listen, "serving the push relay");
    axum::serve(listener, relay.router())
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                tracing::error!(error = %error.chain(), "couldn't wait for a shutdown signal");
            }
        })
        .await?;
    Ok(())
}
