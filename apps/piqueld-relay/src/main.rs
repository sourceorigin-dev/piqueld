//! `piqueld-relay`: serves the push relay over HTTP on a local address, for
//! a reverse proxy that terminates HTTPS in front of it. It logs at `info`
//! unless `RUST_LOG` says otherwise.

use clap::Parser;
use piqueld_core::ErrorChain as _;
use piqueld_relay::{Apns, ApnsKey, Provider, Relay, Unconfigured};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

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
    /// Apple's push key; without one the relay refuses every alert.
    #[command(flatten)]
    apns: Option<ApnsArguments>,
    /// The bundle ID of the app whose phones are alerted.
    #[arg(long, default_value = "dev.piqueld.mobile")]
    apns_topic: String,
}

/// The key Apple issued to send alerts with, named by all three or none.
#[derive(clap::Args)]
struct ApnsArguments {
    /// The key's `.p8` file, as Apple offers it for download.
    #[arg(long = "apns-key", required = false, requires_all = ["key_id", "team"])]
    key: PathBuf,
    /// The key's ID.
    #[arg(long = "apns-key-id", required = false, requires = "key")]
    key_id: String,
    /// The Apple developer team that owns the key.
    #[arg(long = "apns-team", required = false, requires = "key")]
    team: String,
}

impl Arguments {
    /// The provider that delivers alerts.
    ///
    /// # Errors
    /// The key can't be read, or the HTTP client can't be built.
    fn provider(&self) -> Result<Arc<dyn Provider>, Box<dyn std::error::Error>> {
        let Some(apns) = &self.apns else {
            tracing::warn!("no --apns-key, so every alert is refused");
            return Ok(Arc::new(Unconfigured));
        };
        let pem = std::fs::read(&apns.key)
            .map_err(|error| format!("couldn't read {}: {error}", apns.key.display()))?;
        let key = ApnsKey::new(apns.team.clone(), apns.key_id.clone(), &pem).map_err(|error| {
            format!("{} isn't a push key: {}", apns.key.display(), error.chain())
        })?;
        Ok(Arc::new(Apns::new(key, self.apns_topic.clone())?))
    }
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
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&arguments.database)
                .create_if_missing(true)
                .foreign_keys(true)
                .journal_mode(SqliteJournalMode::Wal),
        )
        .await?;
    let relay = Relay::open(pool, arguments.provider()?).await?;
    let monitoring = relay.clone();
    tokio::spawn(async move { monitoring.monitor().await });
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
    let (mut interrupt, mut terminate) = (
        signal(SignalKind::interrupt())?,
        signal(SignalKind::terminate())?,
    );
    axum::serve(listener, relay.router())
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        })
        .await?;
    Ok(())
}
