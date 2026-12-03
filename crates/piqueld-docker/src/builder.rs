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
use crate::command::CommandError;
use piqueld_core::build_machine::{BuilderEndpoint, RemoteBuild};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

/// A build machine whose `BuildKit` daemon, or the build registry it pushes
/// to, did not accept a connection before a build.
#[derive(Debug, thiserror::Error)]
#[error("the build machine's {part} at {address} is unreachable")]
pub struct BuilderUnavailable {
    /// Which of the two did not answer.
    pub(crate) part: BuildPart,
    /// The `host:port` tried.
    pub(crate) address: String,
    /// Why connecting failed.
    #[source]
    pub(crate) source: std::io::Error,
}

impl BuilderUnavailable {
    /// What did not answer and why, without its address, which only
    /// `system:read` may see: `build registry: no answer within 5 seconds`.
    pub(crate) fn reason(&self) -> String {
        format!("{}: {}", self.part, self.source)
    }
}

/// A part of a build machine that a build needs to reach.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BuildPart {
    /// The `BuildKit` daemon that runs the build.
    BuildKit,
    /// The registry the build pushes its image to, `build.repository`'s.
    Registry,
}

impl std::fmt::Display for BuildPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BuildKit => "BuildKit daemon",
            Self::Registry => "build registry",
        })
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
    /// The earlier Buildx configuration could not be removed.
    #[error("remove the earlier Buildx configuration")]
    Remove(#[source] std::io::Error),
    /// Buildx refused the registration.
    #[error(transparent)]
    Buildx(#[from] CommandError),
}

/// A build machine registered with Buildx, in a configuration directory of
/// piqueld's own: nothing depends on the daemon user's Docker configuration,
/// or changes it.
#[derive(Debug)]
pub struct RemoteBuilder {
    /// Buildx's configuration directory, `<data_dir>/buildx`.
    config: PathBuf,
    /// Where its `BuildKit` daemon listens.
    pub(super) endpoint: BuilderEndpoint,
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

    /// Registers `remote`'s `BuildKit` daemon in `<data_dir>/buildx`, replacing
    /// what an earlier start registered. Buildx only records the endpoint, so
    /// the build machine need not be reachable. A daemon over TLS is verified
    /// against the system's certificate authorities: the file `SSL_CERT_FILE`
    /// names, else the system's own.
    ///
    /// # Errors
    /// Returns why the directory could not be replaced, that the system has
    /// no certificate authorities, or why Buildx refused.
    pub async fn register(remote: &RemoteBuild, data_dir: &Path) -> Result<Self, RegisterError> {
        let builder = Self {
            config: data_dir.join(Self::DIRECTORY),
            endpoint: remote.builder.clone(),
            registry: crate::BuildRegistry::new(remote.repository.clone())
                .map_err(RegisterError::Registry)?,
            last_check: parking_lot::Mutex::default(),
        };
        match tokio::fs::remove_dir_all(&builder.config).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(RegisterError::Remove(error));
            }
            _ => {}
        }
        let authorities = remote
            .builder
            .is_tls()
            .then(|| openssl_probe::probe().cert_file)
            .map(|file| file.ok_or(RegisterError::CertificateAuthorities))
            .transpose()?;
        let mut create = builder.docker();
        create
            .args(["buildx", "create", "--driver=remote", "--name", Self::NAME])
            .args(Self::connection(&remote.builder, authorities.as_deref()));
        crate::command::LoggedCommand::run_recorded(&mut create, "register the builder", None)
            .await?;
        Ok(builder)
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

    /// Checks that the build machine's `BuildKit` daemon and its build
    /// registry accept a connection, as before a build; see
    /// [`Self::connect`].
    ///
    /// # Errors
    /// Returns why it could not be reached.
    pub(crate) async fn probe(&self) -> Result<(), BuilderUnavailable> {
        self.connect().await.1
    }

    /// Checks the build machine's `BuildKit` daemon and its build registry
    /// on request, returning this check; see [`Self::connect`].
    pub async fn check(&self) -> piqueld_core::api::BuilderCheck {
        self.connect().await.0
    }

    /// Connects to the build machine's `BuildKit` daemon and to its build
    /// registry at once, waiting up to [`Self::PROBE_TIMEOUT`] for each, and
    /// keeps the check as the latest for [`Self::status`]. A build needs
    /// both: the registry is where it pushes its image, and where this host
    /// then pulls it from. The first to fail is reported, without waiting for
    /// the other, and the `BuildKit` daemon when both fail at once, as when
    /// the build machine is off.
    async fn connect(
        &self,
    ) -> (
        piqueld_core::api::BuilderCheck,
        Result<(), BuilderUnavailable>,
    ) {
        let registry = self.registry.address();
        let result = tokio::try_join!(
            biased;
            Self::reach_within(BuildPart::BuildKit, self.endpoint.address()),
            Self::reach_within(BuildPart::Registry, &registry),
        )
        .map(drop);
        let check = piqueld_core::api::BuilderCheck {
            reachable: result.is_ok(),
            checked_at_ms: crate::now_ns() / 1_000_000,
            message: result.as_ref().err().map(BuilderUnavailable::reason),
        };
        *self.last_check.lock() = Some(check.clone());
        (check, result)
    }

    /// Connects to `part` at `address`, waiting up to
    /// [`Self::PROBE_TIMEOUT`]; see [`Self::reach`].
    #[expect(
        clippy::map_err_ignore,
        reason = "`Elapsed` carries nothing the timeout variant does not already say"
    )]
    async fn reach_within(part: BuildPart, address: &str) -> Result<(), BuilderUnavailable> {
        tokio::time::timeout(Self::PROBE_TIMEOUT, Self::reach(address))
            .await
            .map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("no answer within {} seconds", Self::PROBE_TIMEOUT.as_secs()),
                )
            })
            .flatten()
            .map_err(|source| BuilderUnavailable {
                part,
                address: address.to_owned(),
                source,
            })
    }

    /// Where the build machine is, and its latest check.
    #[must_use]
    pub fn status(&self) -> piqueld_core::api::BuilderStatus {
        piqueld_core::api::BuilderStatus {
            endpoint: self.endpoint.to_string(),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::build_machine::BuildRepository;
    use std::net::SocketAddr;

    /// A builder whose `BuildKit` daemon listens at `daemon`, pushing to a
    /// registry at `registry`.
    fn builder(daemon: SocketAddr, registry: SocketAddr) -> RemoteBuilder {
        RemoteBuilder {
            config: PathBuf::from("/var/lib/piqueld/buildx"),
            endpoint: BuilderEndpoint::try_from(format!("tcp://{daemon}"))
                .expect("the builder endpoint parses"),
            registry: crate::BuildRegistry::new(
                BuildRepository::try_from(format!("{registry}/piqueld"))
                    .expect("the builder repository parses"),
            )
            .expect("the build registry builds"),
            last_check: parking_lot::Mutex::default(),
        }
    }

    /// An address that accepts connections, while `listener` lives.
    async fn listening() -> (tokio::net::TcpListener, SocketAddr) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the listener binds");
        let address = listener.local_addr().expect("the listener has an address");
        (listener, address)
    }

    /// An address that refuses connections.
    async fn closed() -> SocketAddr {
        listening().await.1
    }

    #[test]
    fn builds_run_on_the_builder_and_push_under_their_tag() {
        let address = "127.0.0.1:1234".parse().expect("the address parses");
        assert_eq!(
            builder(address, address).options("instance-1.0a"),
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

    #[tokio::test]
    async fn a_build_machine_is_reachable_once_its_daemon_and_its_registry_accept_connections() {
        let (_daemon, daemon) = listening().await;
        let (_registry, registry) = listening().await;
        let reachable = builder(daemon, registry);
        assert_eq!(reachable.status().last_check, None);
        reachable.probe().await.expect("the probe runs");
        assert!(
            reachable
                .status()
                .last_check
                .expect("the probe recorded a check")
                .reachable
        );
        let (closed_daemon, closed_registry) = (closed().await, closed().await);
        for (part, unreachable, closed) in [
            (
                BuildPart::BuildKit,
                builder(closed_daemon, registry),
                closed_daemon,
            ),
            (
                BuildPart::Registry,
                builder(daemon, closed_registry),
                closed_registry,
            ),
            (
                BuildPart::BuildKit,
                builder(closed_daemon, closed_registry),
                closed_daemon,
            ),
        ] {
            let error = unreachable
                .probe()
                .await
                .expect_err("the unreachable part fails the probe");
            assert_eq!(
                error.to_string(),
                format!("the build machine's {part} at {closed} is unreachable")
            );
            let check = unreachable
                .status()
                .last_check
                .expect("the probe recorded a check");
            assert!(!check.reachable);
            assert_eq!(check.message, Some(format!("{part}: {}", error.source)));
        }
    }
}
