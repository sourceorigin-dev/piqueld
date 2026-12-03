//! A build machine: another machine whose `BuildKit` daemon builds this
//! installation's images and pushes them to a registry, from which this
//! host's Docker Engine pulls them. The daemon's configuration names it, and
//! its Docker boundary builds on it.
use crate::{RepositoryDigest, Sha256Digest, machines::TcpEndpoint};
use serde::{Deserialize, Serialize};

/// A build machine: its `BuildKit` daemon, and where that pushes the images
/// this host then pulls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteBuild {
    /// The `BuildKit` daemon that runs the builds.
    pub builder: TcpEndpoint,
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
