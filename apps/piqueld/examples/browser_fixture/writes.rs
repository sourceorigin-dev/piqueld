//! Loopback substitutes for GitHub and the service manager of a script installation.
use piqueld::{
    api::http::ApiState,
    updater::{REQUEST_FILE, RUN_FILE},
};
use piqueld_core::{
    api::{RequestedAction, UpdateRequest, UpdateRun, UpdateRunState},
    version::{Feed, Version},
};
use std::fs;

/// Exchanges the dashboard's test code for an application with no usable credentials.
pub(super) async fn conversion() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "id": 7, "slug": "mobile-test", "name": "Mobile test",
        "owner": { "login": "example", "type": "User" },
        "pem": "fixture", "webhook_secret": null,
    }))
}

/// Returns the fixture state after completing any pending update or rollback.
/// # Errors
/// Returns an error if the updater files cannot be read or written, the request
/// does not match the run, or it requests a database restore.
pub(super) fn restart(
    state: ApiState,
    config: &piqueld_config::DaemonConfig,
) -> anyhow::Result<ApiState> {
    let directory = &config.server.data_dir;
    fs::create_dir_all(directory)?;
    let request = config.server.runtime_dir.join(REQUEST_FILE);
    let status = directory.join(RUN_FILE);
    let latest = Feed {
        version: Version::numbered("99.0.0"),
        notes_url: "https://example.invalid/notes".into(),
        archive_url: "https://example.invalid/archive".into(),
        archive_sha256: "a".repeat(64),
    };
    let mut current = Version::current();
    if status.try_exists()? {
        let mut run: UpdateRun = serde_json::from_slice(&fs::read(&status)?)?;
        if run.in_progress() {
            let pending: UpdateRequest = serde_json::from_slice(&fs::read(&request)?)?;
            anyhow::ensure!(pending.started_at_ms == Some(run.started_at_ms));
            let target = match pending.action {
                RequestedAction::Update { version } => version,
                RequestedAction::Rollback => current.number.clone(),
                RequestedAction::Restore { .. } => anyhow::bail!("unexpected database restore"),
            };
            anyhow::ensure!(run.version.as_ref() == Some(&target));
            run.state = UpdateRunState::Succeeded.into();
            run.finished_at_ms = Some(piqueld_store::now_ms());
            fs::write(status, serde_json::to_vec(&run)?)?;
            fs::remove_file(request)?;
        }
        if let Some(number) = run.version {
            current = Version::numbered(&number);
        }
    }
    Ok(state.with_fixture_updates(config, current, latest))
}
