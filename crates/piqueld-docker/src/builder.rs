//! A build machine's `BuildKit` daemon, reached through Docker Buildx.
//!
//! Buildx's `remote` driver sends a build's context to the daemon, over TLS
//! unless the daemon is on this host's loopback, verifying its certificate
//! against the system's certificate authorities. The daemon builds the image
//! and pushes it to the build registry under a tag naming this installation
//! (see [`crate::BuildRegistry::new_tag`]). The engine then pulls it from
//! there by digest, like any registry image:
//!
//! ```text
//! docker buildx create --driver=remote --name piqueld
//!     --driver-opt=cacert=/etc/ssl/certs/ca-certificates.crt tcp://build.example.ts.net:1234
//! docker buildx build --builder=piqueld --platform=linux/arm64
//!     --output=type=image,name=registry.example.ts.net:5000/piqueld:<instance ID>.<UUIDv7>,push=true …
//! registry.example.ts.net:5000/piqueld@sha256:<64 hex>
//! ```
use crate::command::{CommandError, LoggedCommand};
use piqueld_core::ErrorChain as _;
use piqueld_core::build_machine::{BuildMachinePart, BuilderEndpoint, RemoteBuild};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

/// Why a build machine check failed, without endpoint addresses or command output.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    /// A port could not be reached before registering the candidate.
    #[error(transparent)]
    Connect(#[from] std::io::Error),
    /// The check ran out of time.
    #[error("no answer within {0} seconds")]
    Timeout(u64),
    /// Buildx could not inspect the remote builder.
    #[error("Buildx inspection failed. Check the Docker CLI and Buildx plugin")]
    Inspect(#[source] Box<CommandError>),
    /// The remote driver did not find a running node.
    #[error("Buildx found no running node. Check the BuildKit endpoint and its TLS certificate")]
    Inactive(#[source] Option<std::io::Error>),
    /// The host could not read the registry's API response.
    #[error("GET /v2/ failed. Check the registry address and its TLS certificate")]
    Registry(#[from] reqwest::Error),
    /// The registry requires credentials or refused access.
    #[error("GET /v2/ returned {0}. The registry must allow access without credentials")]
    Denied(reqwest::StatusCode),
    /// The registry did not return a successful API response.
    #[error("GET /v2/ returned {0}. Check the registry address and port")]
    Status(reqwest::StatusCode),
    /// The service answering on the registry port did not identify itself as a registry.
    #[error("GET /v2/ did not return a registry response. Check the registry address and port")]
    InvalidRegistry,
}

/// Why a build cannot use the selected build machine.
#[derive(Debug, thiserror::Error)]
pub enum BuilderUnavailable {
    /// Buildx could not register the saved machine.
    #[error("the saved build machine could not be registered with Buildx")]
    Registration(#[source] Arc<RegisterError>),
    /// The daemon or registry failed its check.
    #[error("the build machine's {part} at {address} failed its check: {source}")]
    Failed {
        /// Which service failed its check.
        part: BuildMachinePart,
        /// The `host:port` tried.
        address: String,
        /// Why the check failed.
        #[source]
        source: ProbeError,
    },
}

impl BuilderUnavailable {
    /// The reason for the build log, without host addresses or daemon paths.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Registration(_) => self.to_string(),
            Self::Failed { part, source, .. } => format!("{part}: {source}"),
        }
    }
}

/// Why a build machine could not be registered with Buildx.
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// The build registry's HTTP client could not be created.
    #[error("create the build registry's HTTP client")]
    Registry(#[source] reqwest::Error),
    /// The system has no file of certificate authorities to verify the
    /// build machine's certificate against.
    #[error(
        "find the certificate authorities that verify the build machine's certificate: set SSL_CERT_FILE to a PEM file of them"
    )]
    CertificateAuthorities,
    /// The Buildx configuration earlier starts left could not be removed.
    #[error("remove the earlier Buildx configuration")]
    Remove(#[source] std::io::Error),
    /// Buildx refused the registration.
    #[error(transparent)]
    Buildx(#[from] CommandError),
}

/// The build machine images build on, if any, which a change through the
/// API replaces while the daemon runs. Clones share it. A build reads it
/// once, as it starts, and keeps that build machine to its end.
#[derive(Clone, Debug, Default)]
pub struct BuildMachine(Arc<parking_lot::RwLock<Registration>>);

#[derive(Clone, Debug, Default)]
enum Registration {
    #[default]
    Local,
    Remote(Arc<RemoteBuilder>),
    Failed(Arc<RegisterError>),
}

impl BuildMachine {
    /// The build machine for a new build, or `None` for local builds.
    ///
    /// # Errors
    /// Returns the registration failure for a saved machine.
    pub fn current(&self) -> Result<Option<Arc<RemoteBuilder>>, BuilderUnavailable> {
        match self.0.read().clone() {
            Registration::Local => Ok(None),
            Registration::Remote(builder) => Ok(Some(builder)),
            Registration::Failed(error) => Err(BuilderUnavailable::Registration(error)),
        }
    }

    /// The registered builder, if any, for status and registry access.
    #[must_use]
    pub fn registered(&self) -> Option<Arc<RemoteBuilder>> {
        match &*self.0.read() {
            Registration::Remote(builder) => Some(Arc::clone(builder)),
            Registration::Local | Registration::Failed(_) => None,
        }
    }

    /// Checks the registered machine or reports its registration failure.
    /// Returns `None` when no machine is configured.
    pub async fn check(&self) -> Option<piqueld_core::api::BuilderCheck> {
        match self.current() {
            Ok(builder) => {
                let (check, result) = builder?.check().await;
                if let Err(error) = result {
                    tracing::warn!(error = %error.chain_line(), "build machine check failed");
                }
                Some(check)
            }
            Err(error) => Some(Self::report(&Err(error))),
        }
    }

    /// The outcome of a check, without host addresses or daemon paths.
    fn report(result: &Result<(), BuilderUnavailable>) -> piqueld_core::api::BuilderCheck {
        piqueld_core::api::BuilderCheck {
            reachable: result.is_ok(),
            checked_at_ms: crate::now_ns() / 1_000_000,
            message: result.as_ref().err().map(BuilderUnavailable::reason),
            failed: match result {
                Err(BuilderUnavailable::Failed { part, .. }) => Some(*part),
                _ => None,
            },
        }
    }

    /// Records a failed startup registration until reconnect or disconnect.
    pub fn registration_failed(&self, error: RegisterError) {
        *self.0.write() = Registration::Failed(Arc::new(error));
    }

    /// Runs new builds on `builder`, or on this host's Docker Engine when
    /// `None`. Builds already running keep the build machine they started
    /// on.
    pub fn replace(&self, builder: Option<Arc<RemoteBuilder>>) {
        let registration = builder.map_or(Registration::Local, Registration::Remote);
        let previous = std::mem::replace(&mut *self.0.write(), registration);
        drop(previous);
    }
}

/// Why a build machine was not connected.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Buildx refused to register it.
    #[error("Buildx could not register the build machine. Check the daemon log")]
    Register(#[from] RegisterError),
    /// Its `BuildKit` daemon or its build registry didn't answer.
    #[error(transparent)]
    Unavailable(#[from] BuilderUnavailable),
}

/// A build machine registered with Buildx, in a configuration directory of
/// piqueld's own: nothing depends on the daemon user's Docker configuration,
/// or changes it. Each registration has its own directory, which is
/// removed once nothing uses the registration, so replacing the build
/// machine leaves builds running on the earlier one undisturbed.
#[derive(Debug)]
pub struct RemoteBuilder {
    /// Identifies this registration even when the same machine reconnects.
    pub(super) registration: uuid::Uuid,
    /// Buildx's configuration directory, `<data_dir>/buildx/<UUIDv7>`.
    config: PathBuf,
    /// The build machine it registers.
    remote: RemoteBuild,
    /// Where the build machine pushes images, and a client of that
    /// registry.
    pub(super) registry: crate::BuildRegistry,
    /// The latest check of its `BuildKit` daemon and its build registry; see
    /// [`Self::probe`].
    last_check: parking_lot::Mutex<Option<piqueld_core::api::BuilderCheck>>,
}

impl RemoteBuilder {
    /// The data directory's entry holding Buildx's registration of the build
    /// machine.
    pub const DIRECTORY: &str = "buildx";

    /// The builder's name in Buildx.
    const NAME: &str = "piqueld";
    /// Longest a connection to the build machine's `BuildKit` daemon, or to
    /// its build registry, may take before it counts as unreachable. Buildx
    /// itself waits about 20 seconds.
    const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

    /// Removes `<data_dir>/buildx`, the registrations earlier starts left.
    /// Call it once, at startup, before [`Self::register`].
    ///
    /// # Errors
    /// Returns why the directory could not be removed.
    pub async fn remove_registrations(data_dir: &Path) -> Result<(), RegisterError> {
        match tokio::fs::remove_dir_all(data_dir.join(Self::DIRECTORY)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(RegisterError::Remove(error))
            }
            _ => Ok(()),
        }
    }

    /// Registers `remote`'s `BuildKit` daemon in a new directory under
    /// `<data_dir>/buildx`. Buildx only records the endpoint, so the build
    /// machine need not be reachable. A daemon over TLS is verified against
    /// the system's certificate authorities: the file `SSL_CERT_FILE` names,
    /// else the system's own.
    ///
    /// # Errors
    /// Returns that the system has no certificate authorities, or why Buildx
    /// refused.
    pub async fn register(remote: &RemoteBuild, data_dir: &Path) -> Result<Self, RegisterError> {
        let builder = Self::new(remote, data_dir)?;
        builder.create().await?;
        Ok(builder)
    }

    /// Checks both ports before registering `remote` in its own directory,
    /// then verifies the registered builder and the registry API.
    ///
    /// # Errors
    /// Returns which part did not answer, or why it could not be
    /// registered.
    pub async fn register_checked(
        remote: &RemoteBuild,
        data_dir: &Path,
    ) -> Result<Self, ConnectError> {
        let builder = Self::new(remote, data_dir)?;
        builder.preflight().await?;
        builder.create().await?;
        builder.probe().await?;
        Ok(builder)
    }

    /// `remote`, in a new directory under `<data_dir>/buildx` that Buildx
    /// hasn't registered it in yet.
    fn new(remote: &RemoteBuild, data_dir: &Path) -> Result<Self, RegisterError> {
        let registration = uuid::Uuid::now_v7();
        Ok(Self {
            registration,
            config: data_dir
                .join(Self::DIRECTORY)
                .join(registration.simple().to_string()),
            remote: remote.clone(),
            registry: crate::BuildRegistry::new(remote.repository.clone())
                .map_err(RegisterError::Registry)?,
            last_check: parking_lot::Mutex::default(),
        })
    }

    /// Registers its `BuildKit` daemon with Buildx, in its directory.
    async fn create(&self) -> Result<(), RegisterError> {
        let authorities = (self.remote.builder.is_tls())
            .then(|| openssl_probe::probe().cert_file)
            .map(|file| file.ok_or(RegisterError::CertificateAuthorities))
            .transpose()?;
        let mut create = self.docker();
        create
            .args(["buildx", "create", "--driver=remote", "--name", Self::NAME])
            .args(Self::connection(
                &self.remote.builder,
                authorities.as_deref(),
            ));
        LoggedCommand::run_recorded(&mut create, "register the builder", None).await?;
        Ok(())
    }

    /// The `docker buildx create` arguments saying how to reach `endpoint`:
    /// its address, after the option that makes Buildx connect over TLS and
    /// verify the daemon's certificate, for the endpoint's host, against
    /// `authorities`, a PEM file. Without `authorities`, Buildx connects
    /// without TLS.
    ///
    /// ```text
    /// --driver-opt=cacert=/etc/ssl/certs/ca-certificates.crt tcp://build.example.ts.net:1234
    /// ```
    fn connection(endpoint: &BuilderEndpoint, authorities: Option<&Path>) -> Vec<OsString> {
        let verify = authorities.map(|authorities| {
            let mut option = OsString::from("--driver-opt=cacert=");
            option.push(authorities);
            option
        });
        verify
            .into_iter()
            .chain([format!("tcp://{}", endpoint.address()).into()])
            .collect()
    }

    /// Refuses unreachable addresses before creating a Buildx registration.
    async fn preflight(&self) -> Result<(), BuilderUnavailable> {
        let daemon = self.remote.builder.address();
        let registry = self.registry.address();
        tokio::try_join!(
            biased;
            Self::within(BuildMachinePart::Buildkit, daemon, Self::reach(daemon)),
            Self::within(BuildMachinePart::Registry, &registry, Self::reach(&registry)),
        )?;
        Ok(())
    }

    /// Verifies the registered `BuildKit` node and the registry API.
    ///
    /// # Errors
    /// Returns the first failed check.
    pub(crate) async fn probe(&self) -> Result<(), BuilderUnavailable> {
        self.check().await.1
    }

    /// Checks both services concurrently and records the result for status.
    async fn check(
        &self,
    ) -> (
        piqueld_core::api::BuilderCheck,
        Result<(), BuilderUnavailable>,
    ) {
        let registry = self.registry.address();
        let result = tokio::try_join!(
            biased;
            Self::within(BuildMachinePart::Buildkit, self.remote.builder.address(), self.inspect()),
            Self::within(BuildMachinePart::Registry, &registry, self.registry.check()),
        )
        .map(drop);
        let check = BuildMachine::report(&result);
        *self.last_check.lock() = Some(check.clone());
        (check, result)
    }

    /// Inspects this registration without booting a builder. Buildx also exits
    /// successfully when the remote node is inactive or reports an error.
    async fn inspect(&self) -> Result<(), ProbeError> {
        let mut command = self.docker();
        command.args(["buildx", "inspect", Self::NAME]);
        let output = LoggedCommand::output(&mut command, "inspect the remote builder", 64 * 1024)
            .await
            .map_err(|error| ProbeError::Inspect(Box::new(error)))?;
        Self::running(&String::from_utf8_lossy(&output))
    }

    /// Checks the single node's status in the output of `docker buildx inspect`.
    fn running(output: &str) -> Result<(), ProbeError> {
        let mut running = false;
        for line in output.lines() {
            if let Some((key, value)) = line.split_once(':') {
                match (key.trim(), value.trim()) {
                    ("Status", status) => running = status == "running",
                    ("Error", detail) => {
                        return Err(ProbeError::Inactive(Some(std::io::Error::other(
                            detail.to_owned(),
                        ))));
                    }
                    _ => {}
                }
            }
        }
        running.then_some(()).ok_or(ProbeError::Inactive(None))
    }

    /// Bounds a check of `part` and names it on failure.
    async fn within<E: Into<ProbeError>>(
        part: BuildMachinePart,
        address: &str,
        check: impl Future<Output = Result<(), E>>,
    ) -> Result<(), BuilderUnavailable> {
        tokio::time::timeout(Self::PROBE_TIMEOUT, check)
            .await
            .map_err(|_| ProbeError::Timeout(Self::PROBE_TIMEOUT.as_secs()))
            .and_then(|result| result.map_err(Into::into))
            .map_err(|source| BuilderUnavailable::Failed {
                part,
                address: address.to_owned(),
                source,
            })
    }

    /// Where the build machine is, and its latest check.
    #[must_use]
    pub fn status(&self) -> piqueld_core::api::BuilderStatus {
        piqueld_core::api::BuilderStatus {
            endpoint: self.remote.builder.to_string(),
            repository: self.registry.repository.to_string(),
            last_check: self.last_check.lock().clone(),
        }
    }

    /// Connects to `address`, trying every address it resolves to at once,
    /// as Buildx's dialer falls back from one to the next: one that drops
    /// packets, such as an unrouted IPv6 address, must not use up the
    /// timeout while another answers.
    async fn reach(address: &str) -> std::io::Result<()> {
        let attempts: Vec<_> = tokio::net::lookup_host(address)
            .await?
            .map(|resolved| Box::pin(tokio::net::TcpStream::connect(resolved)))
            .collect();
        if attempts.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the address resolves to nothing",
            ));
        }
        futures_util::future::select_ok(attempts).await.map(drop)
    }

    /// A `docker` command that reads this builder's Buildx configuration.
    pub(super) fn docker(&self) -> Command {
        let mut command = Command::new("docker");
        command.env("BUILDX_CONFIG", &self.config);
        command
    }

    /// The `docker buildx build` options that run a build on the build
    /// machine and push the image under `tag`. The build's own options set
    /// the platform, the engine's (see `ImageBuild::options`).
    pub(super) fn options(&self, tag: &str) -> [String; 2] {
        [
            format!("--builder={}", Self::NAME),
            format!(
                "--output=type=image,name={}:{tag},push=true",
                self.registry.repository
            ),
        ]
    }

    /// The repository the build machine pushes to, and its registry.
    #[must_use]
    pub(crate) fn registry(&self) -> &crate::BuildRegistry {
        &self.registry
    }

    /// The build machine it registers.
    #[must_use]
    pub fn remote(&self) -> &RemoteBuild {
        &self.remote
    }
}

impl Drop for RemoteBuilder {
    /// Removes the registration's directory once nothing uses it, logging a
    /// failure: the next start removes what is left.
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.config)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(error = %error.chain_line(), path = %self.config.display(), "failed to remove a Buildx registration");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::build_machine::BuildRepository;
    use std::net::SocketAddr;

    /// Prepares a builder and registry on loopback under `data_dir`.
    fn builder(data_dir: &Path, address: SocketAddr) -> RemoteBuilder {
        let remote = RemoteBuild::new(
            BuilderEndpoint::try_from(format!("tcp://{address}"))
                .expect("the builder endpoint parses"),
            BuildRepository::try_from(format!("{address}/piqueld"))
                .expect("the builder repository parses"),
        )
        .expect("a builder on loopback needs no TLS");
        RemoteBuilder::new(&remote, data_dir).expect("the builder is prepared")
    }

    #[tokio::test]
    async fn reconnecting_the_same_repository_invalidates_a_cleanup_pass() {
        use crate::{BollardDocker, DockerApi, DockerError};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback");
        let address = listener.local_addr().expect("the listener address");
        let dir = tempfile::tempdir().expect("the temporary directory");
        let docker = BollardDocker::connect(&dir.path().join("docker.sock")).expect("client");
        let reconnect = || {
            docker
                .build_machine()
                .replace(Some(Arc::new(builder(dir.path(), address))));
        };
        reconnect();
        let target = docker.registry_target().expect("a registered repository");
        reconnect();
        assert_ne!(docker.registry_target().as_ref(), Some(&target));
        let digest = piqueld_core::Sha256Digest::parse(format!("sha256:{}", "a".repeat(64)))
            .expect("digest");
        let image = target.repository.image(&digest);
        assert!(matches!(
            docker.delete_pushed_image(&target, &image).await,
            Err(DockerError::Validation(_))
        ));
    }

    #[test]
    fn builds_run_on_the_builder_and_push_under_their_tag() {
        let dir = tempfile::tempdir().expect("the temporary directory");
        let address = "127.0.0.1:1234".parse().expect("the address parses");
        assert_eq!(
            builder(dir.path(), address).options("instance-1.0a"),
            [
                "--builder=piqueld",
                "--output=type=image,name=127.0.0.1:1234/piqueld:instance-1.0a,push=true",
            ]
        );
    }

    #[test]
    fn buildx_verifies_a_builder_over_tls_against_the_certificate_authorities() {
        let endpoint = |endpoint: &str| {
            BuilderEndpoint::try_from(endpoint.to_owned()).expect("the builder endpoint parses")
        };
        assert_eq!(
            RemoteBuilder::connection(
                &endpoint("tls://build.example.ts.net:1234"),
                Some(Path::new("/etc/ssl/certs/ca-certificates.crt")),
            ),
            [
                "--driver-opt=cacert=/etc/ssl/certs/ca-certificates.crt",
                "tcp://build.example.ts.net:1234",
            ]
        );
        assert_eq!(
            RemoteBuilder::connection(&endpoint("tcp://127.0.0.1:1234"), None),
            ["tcp://127.0.0.1:1234"]
        );
    }

    #[test]
    fn inspect_must_report_a_running_node_even_on_successful_exit() {
        RemoteBuilder::running("Nodes:\nName: piqueld0\nStatus:   running\n")
            .expect("Buildx reached the node");
        let error = RemoteBuilder::running("Status: running\nError: private node detail")
            .expect_err("Buildx reported a node error");
        assert!(error.chain_line().contains("private node detail"));
        assert!(!error.to_string().contains("private node detail"));
        for output in [
            "",
            "Status: inactive",
            "Error: unavailable\nStatus: running",
        ] {
            assert!(matches!(
                RemoteBuilder::running(output),
                Err(ProbeError::Inactive(_))
            ));
        }
    }
}
