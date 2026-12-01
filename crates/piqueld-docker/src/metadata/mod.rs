//! The metadata file `docker buildx build --metadata-file` writes.
//!
//! With `BUILDX_METADATA_PROVENANCE=min`, Buildx records the build's
//! materials even with `--provenance=false`, which keeps them out of the
//! image. Each image the build used is a Package URL with its digest. A
//! build with `BUILDKIT_MULTI_PLATFORM=1` names the key after its platform,
//! `buildx.build.provenance/linux/amd64`:
//!
//! ```text
//! {"containerimage.digest": "sha256:<64 hex>",
//!  "buildx.build.provenance": {"materials": [
//!    {"uri": "pkg:docker/alpine@3.20?platform=linux%2Famd64",
//!     "digest": {"sha256": "<64 hex>"}}]}}
//! ```
use piqueld_core::RepositoryDigest;
use serde::Deserialize;
use std::collections::BTreeMap;

/// What piqueld reads of a build's metadata file.
#[derive(Debug, Deserialize)]
pub(crate) struct BuildMetadata {
    /// The built image's digest: its local ID, or the digest it was pushed
    /// under.
    #[serde(rename = "containerimage.digest")]
    pub(crate) digest: String,
    /// The file's other keys, among them the build's provenance, absent
    /// when Buildx records none.
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

/// The part of `buildx.build.provenance` piqueld reads.
#[derive(Debug, Deserialize)]
struct Provenance {
    /// What the build read: images, Git repositories and URLs.
    #[serde(default)]
    materials: Vec<Material>,
}

/// One input of a build.
#[derive(Debug, Deserialize)]
struct Material {
    /// A Package URL, `pkg:docker/…` for an image.
    #[serde(default)]
    uri: String,
    /// Its digests, by algorithm.
    #[serde(default)]
    digest: Digests,
}

/// A material's digests piqueld reads.
#[derive(Debug, Default, Deserialize)]
struct Digests {
    /// Its SHA-256 digest, in hexadecimal.
    sha256: Option<String>,
}

impl BuildMetadata {
    /// The images the build used, its `FROM` and `COPY --from` images and
    /// its `# syntax` frontend, each pinned to the digest it used, in the
    /// order Buildx lists them:
    ///
    /// ```text
    /// pkg:docker/alpine@3.20?platform=…, <hex>             -> alpine:3.20@sha256:<hex>
    /// pkg:docker/ghcr.io/team/app?digest=…&platform=…, <hex> -> ghcr.io/team/app@sha256:<hex>
    /// ```
    ///
    /// An image listed twice, such as one built for two platforms, is kept
    /// once. Materials that are not images, or don't parse, are left out,
    /// and provenance that doesn't decode is logged and left out: it never
    /// fails a build.
    pub(crate) fn base_images(&self) -> Vec<RepositoryDigest> {
        let mut images = Vec::new();
        for image in self
            .provenance()
            .iter()
            .flat_map(|provenance| &provenance.materials)
            .filter_map(Material::image)
        {
            if !images.contains(&image) {
                images.push(image);
            }
        }
        images
    }

    /// The build's provenance, under `buildx.build.provenance` or, for a
    /// multi-platform build, `buildx.build.provenance/<platform>`.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            string_literal_logic,
            reason = "Buildx's provenance keys are an open set, `buildx.build.provenance` and one `buildx.build.provenance/<platform>` per platform, so the key is matched by its prefix"
        )
    )]
    fn provenance(&self) -> Option<Provenance> {
        let (key, value) = self
            .other
            .iter()
            .find(|(key, _)| key.starts_with("buildx.build.provenance"))?;
        Provenance::deserialize(value)
            .inspect_err(|error| {
                tracing::warn!(key, %error, "the build's provenance does not decode; recording no base images");
            })
            .ok()
    }
}

impl Material {
    /// The image this material names, pinned to its digest, if it is one.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            string_literal_logic,
            reason = "a material's Package URL types are an open set; only a `pkg:docker/` one names an image"
        )
    )]
    fn image(&self) -> Option<RepositoryDigest> {
        let purl = self.uri.strip_prefix("pkg:docker/")?;
        let path = purl.split_once('?').map_or(purl, |(path, _)| path);
        let reference = match path.split_once('@') {
            Some((name, tag)) => format!("{name}:{tag}"),
            None => path.to_owned(),
        };
        let hex = self.digest.sha256.as_deref()?;
        RepositoryDigest::parse(format!("{reference}@sha256:{hex}")).ok()
    }
}

#[cfg(test)]
mod tests;
