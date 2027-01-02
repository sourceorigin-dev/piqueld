//! Isolated UI/API fixture for Playwright. Docker execution is deliberately
//! stubbed: nothing ever deploys, and commands in service `web` run a
//! scripted terminal instead. With `PIQUELD_PLAYWRIGHT_FAKE_DOCKER=1`, the real
//! controller deploys to the in-memory engine of [`piqueld_docker::fake`]
//! instead, so deployments succeed and services report healthy, as the
//! documentation screenshots show them. Its registry lacks [`MISSING_IMAGE`],
//! so deploying that image fails, and notifications are delivered. Webhook
//! URLs show on `hooks.example.com`, as the guides configure it, though
//! nothing listens there. With `PIQUELD_PLAYWRIGHT_HOST_OPERATOR=1`, token-less
//! callers of the Unix socket act as the host operator, as the daemon's own
//! user does; otherwise they are anonymous, as another user would be.
#![expect(
    clippy::print_stdout,
    reason = "the fixture tells Playwright its address on stdout"
)]
#![expect(clippy::expect_used, reason = "A test fixture fails by panicking.")]

#[path = "browser_fixture/mobile.rs"]
mod mobile;

#[path = "browser_fixture/writes.rs"]
mod writes;

use anyhow::Context as _;
use async_trait::async_trait;
use futures_util::StreamExt as _;
use piqueld::{
    api::http::{ApiState, UiAssets, UnixPeer},
    application::{BoundaryError, RuntimeBoundary},
    git::Sources,
    reconcile::Controller,
};
use piqueld_core::{
    EnvironmentId, NormalizedApplication, ObservedApplication, ResolutionSet,
    exec::{ExecInput, ExecOutput, ExecRequest},
    manifest::Hostname,
    resource::ResolvedApplication,
};
use piqueld_docker::{DockerError, Exec, ExecIo, fake::FakeDocker};
use piqueld_store::{Store, StoredEnvironment};
use std::sync::Arc;
use tokio::task::JoinHandle;
/// A runtime boundary that answers every request with an empty result, for dashboard tests that
/// need no engine.
struct Runtime;
#[async_trait]
impl RuntimeBoundary for Runtime {
    async fn logs(
        &self,
        _: &EnvironmentId,
        _: Option<&str>,
        _: u16,
        _: u32,
        _: Option<piqueld_core::api::LogStream>,
    ) -> Result<piqueld_core::api::ApplicationLogs, BoundaryError> {
        Ok(piqueld_core::api::ApplicationLogs::default())
    }
    async fn prepare(
        &self,
        _: &EnvironmentId,
        _: &NormalizedApplication,
        _: &ResolutionSet,
    ) -> Result<ResolvedApplication, BoundaryError> {
        Err(DockerError::Unavailable("browser fixture").into())
    }
    async fn check_available(&self) -> Result<(), BoundaryError> {
        Ok(())
    }
    async fn local_images(&self) -> Result<piqueld_core::LocalImages, BoundaryError> {
        Err(DockerError::Unavailable("browser fixture").into())
    }
    async fn reuse_images(
        &self,
        _: &std::collections::BTreeMap<piqueld_core::ServiceName, piqueld_core::ResolvedSource>,
    ) -> Result<piqueld::reconcile::ImagesInUse, BoundaryError> {
        Err(DockerError::Unavailable("browser fixture").into())
    }
    async fn observe(&self, _: &StoredEnvironment) -> Result<ObservedApplication, BoundaryError> {
        Ok(ObservedApplication::default())
    }
    /// The fixture runs no containers.
    async fn containers(&self) -> Result<Vec<piqueld_docker::ManagedContainer>, BoundaryError> {
        Ok(Vec::new())
    }
    async fn container_usage(
        &self,
        _: &str,
    ) -> Result<Option<piqueld_docker::ContainerUsage>, BoundaryError> {
        Ok(None)
    }
    fn container_logs(&self, _: &str, _: i32) -> piqueld_docker::ContainerLogs {
        futures_util::stream::empty().boxed()
    }
    /// No container ever starts.
    fn container_starts(&self, _: i64) -> piqueld_docker::ContainerStarts {
        futures_util::stream::pending().boxed()
    }
    async fn readiness(&self) -> (bool, bool) {
        (false, false)
    }
    /// Nothing else mutates the fixture's runtime.
    async fn lock_mutations(&self) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::new(tokio::sync::Mutex::new(())).lock_owned().await
    }
    async fn remove_volume(&self, _: &piqueld_store::DockerVolume) -> Result<(), BoundaryError> {
        Ok(())
    }
    async fn remove_secrets(
        &self,
        _: &EnvironmentId,
        names: &[String],
    ) -> Result<(), BoundaryError> {
        if names.is_empty() {
            Ok(())
        } else {
            Err(DockerError::Unavailable("browser fixture").into())
        }
    }
    /// Only `web` has a running task; other services are not running.
    async fn create_exec(
        &self,
        _: &EnvironmentId,
        request: &ExecRequest,
    ) -> Result<Option<Exec>, BoundaryError> {
        Ok((request.service.as_str() == "web").then(|| Exec {
            id: "fixture-exec".into(),
            task: "fixture-task".into(),
            tty: request.tty.is_some(),
        }))
    }
    /// Echoes input, reports resizes, and exits with code 3 at Ctrl-D.
    async fn run_exec(&self, _: &Exec, mut io: ExecIo) -> Result<i64, BoundaryError> {
        let mut output = vec![b"fixture ready\r\n".to_vec()];
        loop {
            for data in output.drain(..) {
                if io.output.send(ExecOutput::Stdout(data)).await.is_err() {
                    return Err(DockerError::Request("client disconnected").into());
                }
            }
            match io.input.recv().await {
                Some(ExecInput::Stdin(data)) if data.contains(&4) => return Ok(3),
                Some(ExecInput::Stdin(data)) => output.push(data),
                Some(ExecInput::Resize(size)) => output.push(
                    format!("\r\nresized to {}x{}\r\n", size.width, size.height).into_bytes(),
                ),
                Some(ExecInput::CloseStdin) => {}
                None => return Err(DockerError::Request("client disconnected").into()),
            }
        }
    }
    fn trigger_reconciliation(&self) {}
}

/// The image the fake registry doesn't have, as for a mistyped tag.
const MISSING_IMAGE: &str = "nginx:missing";

/// What the fixture's API deploys to: the fake Docker engine when
/// `PIQUELD_PLAYWRIGHT_FAKE_DOCKER` is `1` or `true`, nothing otherwise.
enum Backend {
    /// The stubbed [`Runtime`]: nothing ever deploys.
    Stub,
    /// The real controller, deploying to [`FakeDocker`], showing webhook URLs
    /// on `hooks.example.com`.
    FakeDocker,
}

impl Backend {
    /// Chooses the backend from `PIQUELD_PLAYWRIGHT_FAKE_DOCKER`: the fake Docker engine when it is
    /// `1` or `true`, else the stub.
    fn from_env() -> Self {
        match std::env::var("PIQUELD_PLAYWRIGHT_FAKE_DOCKER").as_deref() {
            Ok("1" | "true") => Self::FakeDocker,
            _ => Self::Stub,
        }
    }

    /// The API over `store` and `sources`, and the work behind it, which runs
    /// until aborted and returns only once it fails.
    fn serve(
        self,
        store: Arc<Store>,
        sources: Arc<Sources>,
        origin: &str,
    ) -> anyhow::Result<(ApiState, JoinHandle<anyhow::Result<()>>)> {
        let Self::FakeDocker = self else {
            let state = ApiState::new(store, Arc::new(Runtime), sources)?;
            return Ok((state, tokio::spawn(std::future::pending())));
        };
        let docker = FakeDocker::default();
        docker
            .registry
            .try_lock()
            .expect("the new registry is unshared")
            .missing
            .insert(MISSING_IMAGE.to_owned());
        let controller =
            Controller::new(Arc::new(docker), Arc::clone(&store), Arc::clone(&sources));
        let wake = Arc::new(tokio::sync::Notify::new());
        let state = ApiState::new(store, controller.runtime(Arc::clone(&wake)), sources)?
            .with_image_status(controller.image_status())
            .with_webhook_hostname(Hostname::parse("hooks.example.com").ok());
        let notifications = state.clone().with_public_url(origin);
        let run = tokio::spawn(async move {
            let cancellation = tokio_util::sync::CancellationToken::new();
            let reconcile = async {
                let result = controller.run(wake, None, cancellation.child_token()).await;
                cancellation.cancel();
                result
            };
            let (result, (), (), ()) = tokio::join!(
                reconcile,
                controller.run_build_limit(cancellation.child_token()),
                controller.run_image_cleanup(cancellation.child_token()),
                notifications.deliver_notifications(cancellation.child_token()),
            );
            result.context("reconciling against the fake Docker engine")
        });
        Ok((state, run))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("PIQUELD_PLAYWRIGHT_DATA_DIR")?);
    let store = Arc::new(Store::open_unsynced(dir.join("db")).await?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let mobile_port = std::env::var("PIQUELD_MOBILE_PORT")
        .ok()
        .map(|value| value.parse::<u16>())
        .transpose()?;
    let origin = mobile_port.map_or_else(
        || format!("http://localhost:{port}"),
        |port| format!("https://localhost:{port}"),
    );
    let auth = piqueld::auth::Auth::new(&store, &origin)?;
    let setup = if mobile_port.is_some() {
        if let Ok(name) = std::env::var("PIQUELD_MOBILE_SEED") {
            mobile::seed(&store, &name).await?;
        }
        None
    } else {
        let path = dir.join("setup-link");
        auth.prepare_setup(&path).await?;
        Some(std::fs::read_to_string(path)?.trim().to_owned())
    };
    let config = piqueld_config::DaemonConfig::from_toml(&format!(
        "[server]\ndata_dir = '{}'\nruntime_dir = '{}'\nlisten_mode = 'localhost'\nport = {port}\n\
         [auth]\npublic_url = '{origin}'\n[settings.snapshots]\nmax_upload_bytes = 134217728",
        dir.join("data").display(),
        dir.display()
    ))?;
    store.configure_settings(config.settings.clone(), config.requirements());
    let mut sources = Sources::open(&dir, Arc::clone(&store)).await?;
    if mobile_port.is_some() {
        sources = sources.with_local_github(port, Arc::clone(&store));
    }
    let sources = Arc::new(sources);
    let (state, mut controller) = Backend::from_env().serve(store, sources, &origin)?;
    let telemetry = piqueld::telemetry::Telemetry::new(
        &config.telemetry,
        piqueld::telemetry::Sockets::new(&dir),
    )?;
    let state = state
        .with_telemetry(telemetry)
        .with_configuration(&config)
        .with_public_url(&origin);
    let state = if mobile_port.is_some() && std::env::var_os("PIQUELD_MOBILE_UPDATER").is_some() {
        writes::restart(state, &config)?
    } else {
        state
    };
    let router = state.clone().web_router(UiAssets::resolve(), auth.clone());
    let router = if mobile_port.is_some() {
        router.route(
            "/app-manifests/mobile/conversions",
            axum::routing::post(writes::conversion),
        )
    } else {
        router
    };
    let mut server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });
    let socket = dir.join("api.sock");
    let unix = tokio::net::UnixListener::bind(&socket)?;
    let router = state.api_router(auth);
    let operator = matches!(
        std::env::var("PIQUELD_PLAYWRIGHT_HOST_OPERATOR").as_deref(),
        Ok("1" | "true")
    );
    let mut unix_server = tokio::spawn(async move {
        if operator {
            axum::serve(
                unix,
                router.into_make_service_with_connect_info::<UnixPeer>(),
            )
            .await
        } else {
            axum::serve(unix, router).await
        }
    });
    println!(
        "{}",
        serde_json::json!({"origin": origin, "port": port, "setup": setup, "socket": socket})
    );
    std::io::Write::flush(&mut std::io::stdout())?;
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the receiver is gone once the fixture is already shutting down"
        )]
        let _ = shutdown.send(result);
    });
    let result = tokio::select! {
        result = &mut server => result?.map_err(anyhow::Error::from),
        result = &mut unix_server => result?.map_err(anyhow::Error::from),
        result = &mut controller => result?,
        result = stopped => result?.map(|_| ()).map_err(anyhow::Error::from),
    };
    server.abort();
    unix_server.abort();
    controller.abort();
    result
}
