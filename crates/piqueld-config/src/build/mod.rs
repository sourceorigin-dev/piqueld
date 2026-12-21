//! Where images build: this host's Docker Engine or a build machine.
use super::schema_from_raw;
use piqueld_core::build_machine::{BuildRepository, BuilderEndpoint, RemoteBuild};
use serde::Deserialize;
use std::num::NonZeroU8;

/// The `[build]` table. Images build on this host's Docker Engine unless it,
/// or the build machine connected through the API, names a build machine.
/// Its schema is that of its TOML form, `RawBuildConfig`.
///
/// ```toml
/// [build]
/// parallel = 2
/// builder = "tls://build.example.ts.net:1234"
/// repository = "registry.example.ts.net:5000/piqueld"
/// ```
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawBuildConfig")]
pub struct BuildConfig {
    /// The value `[build] parallel` pins `build.parallel` to, if set.
    pub parallel: Option<NonZeroU8>,
    /// The build machine the file pins, if any.
    pub remote: Option<RemoteBuild>,
}

/// Where images build.
///
/// A build machine builds this installation's images instead of this host.
/// piqueld still checks repositories out here, and sends each build to the
/// machine's `BuildKit` daemon, which pushes the image to a registry
/// this host's Docker Engine pulls it from. Set `builder` and `repository`
/// together, or neither. Together they pin the build machine, which
/// `piquelctl builder connect` and the API then can't change. Without
/// them, the build machine connected through the API applies, else images build on
/// this host's Docker Engine.
#[derive(Default, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
struct RawBuildConfig {
    /// Pins the daemon setting `build.parallel`, how many images build at
    /// once, as `[settings.build]` would. The daemon refuses a configuration
    /// that sets both. Omit it to change it from the dashboard or with
    /// `piquelctl settings`.
    #[schema(value_type = Option<u8>, minimum = 1, maximum = 255)]
    parallel: Option<NonZeroU8>,
    /// The build machine's `BuildKit` daemon, as `tls://host:port`. The
    /// connection is over TLS, and the daemon's certificate must be for
    /// that host, from an authority this host trusts, such as the one
    /// Tailscale Serve presents for a tailnet name. TLS doesn't say who
    /// connects, so only this host should be able to reach that port, as
    /// with a tailnet's access rules. `tcp://host:port`, without TLS, is
    /// only for a daemon on this host's loopback.
    #[schema(value_type = Option<String>)]
    builder: Option<BuilderEndpoint>,
    /// The image repository the build machine pushes to and this host pulls
    /// from, as `registry-host[:port]/path`, without a tag. Both reach it
    /// under this name, without credentials, and Docker requires HTTPS of a
    /// registry on another machine. Anyone who can reach the registry can
    /// pull every image, build arguments included, or push to it, so only
    /// this host and the build machine should be able to. Every image goes
    /// to this one repository, so they share their layers, under a tag
    /// naming this installation, by which image cleanup finds it.
    #[schema(value_type = Option<String>)]
    repository: Option<BuildRepository>,
}

impl TryFrom<RawBuildConfig> for BuildConfig {
    type Error = String;
    fn try_from(raw: RawBuildConfig) -> Result<Self, Self::Error> {
        let remote = match (raw.builder, raw.repository) {
            (None, None) => None,
            (Some(builder), Some(repository)) => {
                Some(RemoteBuild::new(builder, repository).map_err(|error| error.to_string())?)
            }
            (Some(_), None) => return Err("build.builder requires build.repository".to_owned()),
            (None, Some(_)) => return Err("build.repository requires build.builder".to_owned()),
        };
        Ok(Self {
            parallel: raw.parallel,
            remote,
        })
    }
}

schema_from_raw!(BuildConfig => RawBuildConfig);

#[cfg(test)]
mod tests;
