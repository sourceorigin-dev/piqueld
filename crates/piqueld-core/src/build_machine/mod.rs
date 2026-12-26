//! A build machine: another machine whose `BuildKit` daemon builds this
//! installation's images and pushes them to a registry, from which this
//! host's Docker Engine pulls them. The daemon's configuration names it, and
//! its Docker boundary builds on it.
use crate::{RepositoryDigest, Sha256Digest};
use serde::{Deserialize, Serialize};

/// A build machine: its `BuildKit` daemon, and where that pushes the images
/// this host then pulls. The two are set together, and the daemon must be
/// reached over TLS unless it is on this host's loopback: build one with
/// [`Self::new`], or deserialize `{"builder": …, "repository": …}`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "RemoteBuildFields")]
pub struct RemoteBuild {
    /// The `BuildKit` daemon that runs the builds, as `tls://host:port`, or
    /// `tcp://host:port` on this host's loopback.
    #[schema(value_type = String, example = "tls://build.example.ts.net:1234")]
    pub builder: BuilderEndpoint,
    /// The image repository the builds are pushed to and this host pulls
    /// from, as `registry-host[:port]/path`, without a tag.
    #[schema(value_type = String, example = "registry.example.ts.net:5000/piqueld")]
    pub repository: BuildRepository,
}

/// A build machine's `BuildKit` daemon reached without TLS on another host,
/// where builds would cross the network unencrypted.
#[derive(Debug, thiserror::Error)]
#[error(
    "build.builder must be tls://host:port: tcp:// is not encrypted, so it is only for a loopback address"
)]
pub struct UnencryptedBuilder;

impl RemoteBuild {
    /// The build machine whose `BuildKit` daemon is `builder`, pushing to
    /// `repository`.
    ///
    /// # Errors
    /// [`UnencryptedBuilder`] when `builder` is `tcp://` off this host's
    /// loopback.
    pub fn new(
        builder: BuilderEndpoint,
        repository: BuildRepository,
    ) -> Result<Self, UnencryptedBuilder> {
        if !builder.is_private() {
            return Err(UnencryptedBuilder);
        }
        Ok(Self {
            builder,
            repository,
        })
    }
}

/// The fields of a [`RemoteBuild`], before [`RemoteBuild::new`] checks them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteBuildFields {
    /// See [`RemoteBuild::builder`].
    builder: BuilderEndpoint,
    /// See [`RemoteBuild::repository`].
    repository: BuildRepository,
}

impl TryFrom<RemoteBuildFields> for RemoteBuild {
    type Error = UnencryptedBuilder;
    fn try_from(fields: RemoteBuildFields) -> Result<Self, Self::Error> {
        Self::new(fields.builder, fields.repository)
    }
}

impl std::fmt::Display for RemoteBuild {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}, pushing to {}",
            self.builder, self.repository
        )
    }
}

/// The part of a build machine a build needs to reach.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildMachinePart {
    /// The `BuildKit` daemon that runs the build.
    Buildkit,
    /// The registry the build pushes its image to, `build.repository`'s.
    Registry,
}

impl std::fmt::Display for BuildMachinePart {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Buildkit => "BuildKit daemon",
            Self::Registry => "build registry",
        })
    }
}

/// What a build does if its build machine is unavailable.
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

impl std::str::FromStr for BuilderEndpoint {
    type Err = InvalidBuilderEndpoint;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.to_owned().try_into()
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

impl std::str::FromStr for BuildRepository {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.to_owned().try_into()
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
    #[must_use]
    pub fn image(&self, digest: &Sha256Digest) -> RepositoryDigest {
        RepositoryDigest::of(&self.0, digest)
    }
}

impl std::fmt::Display for BuildRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests;
