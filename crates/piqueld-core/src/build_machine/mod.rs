//! A build machine: another machine whose `BuildKit` daemon builds this
//! installation's images and pushes them to a registry, from which this
//! host's Docker Engine pulls them. The daemon's configuration names it, and
//! its Docker boundary builds on it.
use crate::{RepositoryDigest, Sha256Digest};
use serde::{Deserialize, Serialize};

/// A build machine: its `BuildKit` daemon, and where that pushes the images
/// this host then pulls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteBuild {
    /// The `BuildKit` daemon that runs the builds.
    pub builder: BuilderEndpoint,
    /// The image repository the builds are pushed to.
    pub repository: BuildRepository,
}

/// What a build does while its build machine can't be reached.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhenUnavailable {
    /// Fail the deployment with `builder_unavailable`.
    #[default]
    Fail,
    /// Build on this host's Docker Engine instead.
    Local,
}

/// Where a build machine's `BuildKit` daemon listens, without credentials or
/// a path, which `BuildKit` would not use: `tls://host:port` over TLS, or
/// `tcp://host:port` without it, which the daemon's configuration only takes
/// for a daemon on the host's loopback. Displays as configured.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "String")]
pub struct BuilderEndpoint(String);

/// A build machine endpoint that is neither `tls://host:port` nor
/// `tcp://host:port`.
#[derive(Debug, thiserror::Error)]
#[error("build.builder must be tls://host:port")]
pub struct InvalidBuilderEndpoint;

impl TryFrom<String> for BuilderEndpoint {
    type Error = InvalidBuilderEndpoint;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = Self::split(&value)
            .and_then(|(_, address)| address.rsplit_once(':'))
            .is_some_and(|(host, port)| {
                !host.is_empty()
                    && !host.contains(['/', '@', '?', '#', ' '])
                    && (!host.contains(':') || host.starts_with('[') && host.ends_with(']'))
                    && port.parse::<u16>().is_ok()
            });
        if valid {
            Ok(Self(value))
        } else {
            Err(InvalidBuilderEndpoint)
        }
    }
}

impl BuilderEndpoint {
    /// The scheme of a daemon reached over TLS.
    const TLS: &str = "tls://";
    /// The scheme of a daemon reached without TLS.
    const PLAINTEXT: &str = "tcp://";

    /// Whether `endpoint` is over TLS, and its `host:port`, if it has one of
    /// the two schemes.
    fn split(endpoint: &str) -> Option<(bool, &str)> {
        [(true, Self::TLS), (false, Self::PLAINTEXT)]
            .into_iter()
            .find_map(|(tls, scheme)| Some((tls, endpoint.strip_prefix(scheme)?)))
            .map(|(tls, address)| (tls, address.strip_suffix('/').unwrap_or(address)))
    }

    /// The daemon's `host:port`, to connect to.
    #[must_use]
    pub fn address(&self) -> &str {
        Self::split(&self.0).map_or(&self.0, |(_, address)| address)
    }

    /// Whether the daemon is reached over TLS, which encrypts the builds sent
    /// to it and checks its certificate against its name.
    #[must_use]
    pub fn is_tls(&self) -> bool {
        Self::split(&self.0).is_some_and(|(tls, _)| tls)
    }

    /// Whether builds sent to it stay private: over TLS, or to this host's
    /// loopback, where they cross no network.
    ///
    /// ```text
    /// tls://build.example.ts.net:1234  -> true
    /// tcp://127.0.0.1:1234             -> true
    /// tcp://build.example.ts.net:1234  -> false
    /// ```
    #[must_use]
    pub fn is_private(&self) -> bool {
        self.is_tls()
            || self
                .address()
                .rsplit_once(':')
                .is_some_and(|(host, _)| on_loopback(host))
    }
}

/// Whether `host`, a name or an address without its port, is this host's
/// loopback: `localhost`, or a loopback address, such as `127.0.0.1` or
/// `[::1]`.
#[must_use]
#[cfg_attr(
    dylint_lib = "standard_lints",
    expect(
        string_literal_logic,
        reason = "a host is free text; `localhost` names this host"
    )
)]
pub fn on_loopback(host: &str) -> bool {
    let address = host
        .strip_prefix('[')
        .and_then(|address| address.strip_suffix(']'))
        .unwrap_or(host);
    host == "localhost"
        || address
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

impl std::fmt::Display for BuilderEndpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The image repository a build machine pushes to, on a named registry:
/// `registry-host[:port]/path`. Displays as configured.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String")]
pub struct BuildRepository(String);

impl TryFrom<String> for BuildRepository {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if crate::image_repository(&value).as_deref() == Some(value.as_str()) {
            Ok(Self(value))
        } else {
            Err("build.repository must be registry-host[:port]/path, in lower case, without a tag")
        }
    }
}

impl BuildRepository {
    /// The registry holding it, as `host[:port]`.
    #[must_use]
    pub fn registry(&self) -> &str {
        self.split().0
    }

    /// Its path on the registry, such as `piqueld`.
    #[must_use]
    pub fn path(&self) -> &str {
        self.split().1
    }

    /// The registry and the path: a validated repository names its registry.
    fn split(&self) -> (&str, &str) {
        self.0.split_once('/').unwrap_or(("", &self.0))
    }

    /// The digest of `image`, if it is in this repository.
    #[must_use]
    pub fn digest_of(&self, image: &RepositoryDigest) -> Option<Sha256Digest> {
        let digest = image
            .as_str()
            .strip_prefix(self.0.as_str())?
            .strip_prefix('@')?;
        Sha256Digest::parse(digest).ok()
    }

    /// The image this repository holds under `digest`.
    ///
    /// # Panics
    /// Never: a validated repository and a digest form a repository digest.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "A validated repository and a digest always form a repository digest."
    )]
    pub fn image(&self, digest: &Sha256Digest) -> RepositoryDigest {
        RepositoryDigest::parse(format!("{}@{digest}", self.0))
            .expect("a validated repository and a digest form a repository digest")
    }
}

impl std::fmt::Display for BuildRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests;
