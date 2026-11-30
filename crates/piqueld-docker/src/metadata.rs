//! The metadata file `docker buildx build --metadata-file` writes.
//!
//! With `BUILDX_METADATA_PROVENANCE=min`, Buildx records the build's
//! materials even with `--provenance=false`, which keeps them out of the
//! image. Each image the build used is a Package URL with its digest:
//!
//! ```text
//! {"containerimage.digest": "sha256:<64 hex>",
//!  "buildx.build.provenance": {"materials": [
//!    {"uri": "pkg:docker/alpine@3.20?platform=linux%2Famd64",
//!     "digest": {"sha256": "<64 hex>"}}]}}
//! ```
use piqueld_core::RepositoryDigest;
use serde::Deserialize;

/// What piqueld reads of a build's metadata file.
#[derive(Debug, Deserialize)]
pub(crate) struct BuildMetadata {
    /// The built image's digest: its local ID, or the digest it was pushed
    /// under.
    #[serde(rename = "containerimage.digest")]
    pub(crate) digest: String,
    /// The build's provenance, absent when Buildx records none.
    #[serde(rename = "buildx.build.provenance", default)]
    provenance: Option<Provenance>,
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
    /// Materials that are not images, or don't parse, are left out.
    pub(crate) fn base_images(&self) -> Vec<RepositoryDigest> {
        self.provenance
            .iter()
            .flat_map(|provenance| &provenance.materials)
            .filter_map(Material::image)
            .collect()
    }
}

impl Material {
    /// The image this material names, pinned to its digest, if it is one.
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
mod tests {
    use super::*;

    #[test]
    fn base_images_are_the_image_materials_pinned_to_their_digests() {
        let hex = |digit: char| digit.to_string().repeat(64);
        let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
            "containerimage.digest": format!("sha256:{}", hex('f')),
            "buildx.build.provenance": {"materials": [
                {"uri": "pkg:docker/docker/dockerfile@1", "digest": {"sha256": hex('a')}},
                {"uri": "pkg:docker/alpine@3.20?platform=linux%2Famd64", "digest": {"sha256": hex('b')}},
                {
                    "uri": format!("pkg:docker/ghcr.io/team/app?digest=sha256:{}&platform=linux%2Famd64", hex('c')),
                    "digest": {"sha256": hex('c')}
                },
                {"uri": "https://example.com/archive.tar.gz", "digest": {"sha256": hex('d')}},
            ]}
        }))
        .expect("the metadata decodes");
        assert_eq!(
            metadata
                .base_images()
                .iter()
                .map(RepositoryDigest::as_str)
                .collect::<Vec<_>>(),
            [
                format!("docker/dockerfile:1@sha256:{}", hex('a')),
                format!("alpine:3.20@sha256:{}", hex('b')),
                format!("ghcr.io/team/app@sha256:{}", hex('c')),
            ]
        );
    }

    #[test]
    fn a_build_without_provenance_has_no_base_images() {
        let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
            "containerimage.digest": format!("sha256:{}", "f".repeat(64)),
        }))
        .expect("the metadata decodes");
        assert_eq!(metadata.base_images(), []);
    }
}
