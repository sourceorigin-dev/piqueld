//! `just test-playwright`: the browser suite, with Chromium in a pinned
//! container and the Rust fixture and test runner on the host.

use std::process::ExitCode;

use anyhow::{Context, Result};
use bollard::models::{ContainerCreateBody, HostConfig};
use bollard::query_parameters::InspectImageOptions;
use tokio::process::Command;

use crate::Workspace;
use crate::docker::Engine;
use crate::process::{Job, Shutdown, exit_code};

impl Workspace {
    /// Runs `playwright test` with `args` against Chromium in its pinned container, and returns the tests' exit code.
    pub(crate) async fn playwright(&self, args: &[String]) -> Result<ExitCode> {
        let tests = self.root().join("tests/playwright");
        let package: serde_json::Value = serde_json::from_slice(
            &std::fs::read(tests.join("package.json")).context("read package.json")?,
        )?;
        let version = package["devDependencies"]["@playwright/test"]
            .as_str()
            .context("package.json does not pin @playwright/test")?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let engine = Engine::host().await?;
        let mut shutdown = Shutdown::listen()?;
        let mount =
            |path: &str| format!("{}:/workspace/{path}:ro", self.root().join(path).display());
        let image = format!("mcr.microsoft.com/playwright:v{version}-noble");
        Engine::found(
            engine
                .inspect_image(&image, None::<InspectImageOptions>)
                .await,
        )
        .context("inspect the browser's image")?
        .with_context(|| format!("no image {image}: `just setup-playwright` pulls it"))?;
        let browser = ContainerCreateBody {
            image: Some(image),
            cmd: Some(
                [
                    "node",
                    "node_modules/@playwright/test/cli.js",
                    "run-server",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &port.to_string(),
                ]
                .map(str::to_owned)
                .to_vec(),
            ),
            working_dir: Some("/workspace/tests/playwright".to_owned()),
            host_config: Some(HostConfig {
                init: Some(true),
                network_mode: Some("host".to_owned()),
                ipc_mode: Some("host".to_owned()),
                binds: Some(vec![mount("tests/playwright"), mount("node_modules")]),
                ..HostConfig::default()
            }),
            ..ContainerCreateBody::default()
        };
        engine
            .with_container(browser, async |container| {
                engine.wait_for_port(container, port).await?;
                let status = Job::spawn(
                    Command::new("pnpm")
                        .args(["exec", "playwright", "test"])
                        .args(args)
                        .env(
                            "PW_TEST_CONNECT_WS_ENDPOINT",
                            format!("ws://127.0.0.1:{port}/"),
                        )
                        .env("TZ", "UTC")
                        .current_dir(&tests),
                )?
                .finish(None, &mut shutdown)
                .await?;
                Ok(exit_code(status))
            })
            .await
    }
}
