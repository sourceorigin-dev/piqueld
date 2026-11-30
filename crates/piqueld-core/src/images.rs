//! Checked requested and immutable image references at the runtime boundary.

use crate::{manifest::ImageParts, names::validated_string, resource::Sha256Digest};

validated_string!(
    /// A syntactically valid requested container image reference.
    ///
    /// It is a lowercase repository path with an optional registry, tag, and
    /// content digest. Registry hostnames are case-insensitive and may include
    /// a valid TCP port. Repository paths follow Docker naming rules,
    /// tags use Docker's 128-character format, and digests use a lowercase
    /// algorithm name with an encoded value of at least 32 characters.
    /// URLs, credentials, IPv6 registry authorities, whitespace, and query or
    /// fragment suffixes are rejected.
    ImageReference,
    ImageReferenceError,
    "image reference must use a supported repository, optional tag, and optional SHA-256 digest",
    |value: &str| ImageParts::parse(value).is_some()
);
validated_string!(
    /// A repository reference pinned to an explicit SHA-256 digest.
    ///
    /// It takes the same registry, repository, and optional tag forms as
    /// [`ImageReference`], but requires a trailing SHA-256 digest containing
    /// exactly 64 lowercase hexadecimal digits.
    RepositoryDigest,
    RepositoryDigestError,
    "repository digest must use repository@sha256:<64 lowercase hexadecimal digits>",
    |value: &str| ImageParts::parse(value).is_some_and(|parts| parts.is_pinned())
);
validated_string!(
    /// An immutable runtime image: a repository digest or a local SHA-256 image ID.
    ///
    /// ```compile_fail
    /// use piqueld_core::{ImageReference, ImmutableImage};
    /// let runtime: ImmutableImage = ImageReference::parse("alpine:latest").unwrap();
    /// ```
    ///
    /// It is either a [`RepositoryDigest`] or a local Docker image ID written
    /// as `sha256:` followed by exactly 64 lowercase hexadecimal digits. Mutable tags and unqualified repository names are rejected.
    ImmutableImage,
    ImmutableImageError,
    "runtime image must be a repository digest or local SHA-256 image ID",
    |value: &str| ImageParts::parse(value).is_some_and(|parts| parts.is_pinned())
        || Sha256Digest::parse(value).is_ok()
);

impl ImageReference {
    /// The canonical repository it names, such as `docker.io/library/nginx`
    /// for `nginx:1.27`; see [`crate::image_repository`].
    #[must_use]
    pub fn repository(&self) -> String {
        ImageParts::split(self.as_str()).repository()
    }

    /// The digest it is pinned to, after `@`, if any.
    #[must_use]
    pub fn digest(&self) -> Option<&str> {
        ImageParts::split(self.as_str()).digest
    }

    /// The reference's repository, as written, pinned to `digest`.
    ///
    /// ```text
    /// "alpine:3.20", sha256:abc…              -> "alpine@sha256:abc…"
    /// "ghcr.io/team/app@sha256:abc…", sha256:abc… -> "ghcr.io/team/app@sha256:abc…"
    /// ```
    #[must_use]
    pub fn pinned(&self, digest: &Sha256Digest) -> RepositoryDigest {
        RepositoryDigest(format!(
            "{}@{digest}",
            ImageParts::split(self.as_str()).name
        ))
    }
}

impl RepositoryDigest {
    /// The canonical repository it pins, such as `ghcr.io/example/notes`; see
    /// [`crate::image_repository`].
    #[must_use]
    pub fn repository(&self) -> String {
        ImageParts::split(self.as_str()).repository()
    }

    /// Its SHA-256 digest, after `@`, which names the same image whatever the
    /// repository's name.
    ///
    /// ```text
    /// "registry.example.ts.net:5000/piqueld@sha256:abc…" -> "sha256:abc…"
    /// ```
    ///
    /// # Panics
    /// Never: a repository digest is validated to end in one.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "A repository digest is validated to end in `@` and a SHA-256 digest."
    )]
    pub fn digest(&self) -> Sha256Digest {
        ImageParts::split(self.as_str())
            .digest
            .and_then(|digest| Sha256Digest::parse(digest).ok())
            .expect("a repository digest ends in a SHA-256 digest")
    }
}

impl From<RepositoryDigest> for ImmutableImage {
    fn from(value: RepositoryDigest) -> Self {
        Self(value.into())
    }
}
impl From<Sha256Digest> for ImmutableImage {
    fn from(value: Sha256Digest) -> Self {
        Self(value.into())
    }
}

/// The image a Git source was built into.
#[derive(Clone, Debug, serde::Deserialize, Eq, PartialEq, serde::Serialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum BuiltImage {
    /// An image only the local engine has, under Docker's content-addressed
    /// image ID. Rebuilding it may produce another one.
    Local(Sha256Digest),
    /// An image a build machine pushed to the build registry, which Docker
    /// pulls it from, again if it goes missing.
    Pushed(RepositoryDigest),
}

impl BuiltImage {
    /// Parses a local image ID or a repository digest.
    ///
    /// # Errors
    /// Rejects anything else, such as a tag.
    #[expect(
        clippy::map_err_ignore,
        reason = "the error type is a fixed marker whose message already says what was rejected"
    )]
    pub fn parse(value: impl Into<String>) -> Result<Self, ImmutableImageError> {
        let value = value.into();
        match Sha256Digest::parse(value.as_str()) {
            Ok(id) => Ok(Self::Local(id)),
            Err(_) => RepositoryDigest::parse(value)
                .map(Self::Pushed)
                .map_err(|_| ImmutableImageError),
        }
    }

    /// The image ID or repository digest, as Docker takes it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Local(id) => id.as_str(),
            Self::Pushed(digest) => digest.as_str(),
        }
    }
}

impl std::fmt::Display for BuiltImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<Sha256Digest> for BuiltImage {
    fn from(id: Sha256Digest) -> Self {
        Self::Local(id)
    }
}

impl From<RepositoryDigest> for BuiltImage {
    fn from(digest: RepositoryDigest) -> Self {
        Self::Pushed(digest)
    }
}

impl From<BuiltImage> for ImmutableImage {
    fn from(image: BuiltImage) -> Self {
        match image {
            BuiltImage::Local(id) => id.into(),
            BuiltImage::Pushed(digest) => digest.into(),
        }
    }
}

/// A registry login an image source pulls with: the value of the stored
/// secret its `credentials` names, JSON `{"username": "...", "password":
/// "..."}`. Its `Debug` output leaves out the password.
#[derive(Clone, serde::Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RegistryCredentials {
    /// The registry user.
    pub username: String,
    /// The user's password or access token.
    pub password: String,
}

/// The value of the secret an image source names as its `credentials` isn't
/// a registry login.
#[derive(Debug, thiserror::Error)]
#[error(
    "secret {secret} doesn't hold registry credentials ({problem}): its value must be JSON {{\"username\": \"...\", \"password\": \"...\"}}, both nonempty"
)]
pub struct RegistryCredentialsError {
    /// The secret's name.
    pub secret: String,
    /// What is wrong with its value.
    pub problem: RegistryCredentialsProblem,
}

/// What is wrong with a registry login's value, without quoting it.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum RegistryCredentialsProblem {
    /// It isn't JSON, or ends early.
    #[error("not JSON: error at line {line}, column {column}")]
    NotJson {
        /// The line of the first error.
        line: usize,
        /// The column of the first error.
        column: usize,
    },
    /// It is JSON, without exactly a string `username` and `password`.
    #[error("wrong fields")]
    Fields,
    /// Its username or password is empty.
    #[error("empty username or password")]
    Empty,
}

impl From<&serde_json::Error> for RegistryCredentialsProblem {
    fn from(error: &serde_json::Error) -> Self {
        match error.classify() {
            serde_json::error::Category::Data => Self::Fields,
            serde_json::error::Category::Syntax
            | serde_json::error::Category::Eof
            | serde_json::error::Category::Io => Self::NotJson {
                line: error.line(),
                column: error.column(),
            },
        }
    }
}

impl RegistryCredentials {
    /// Reads `value`, the value of the secret named `secret`.
    ///
    /// # Errors
    /// `RegistryCredentialsError` when it isn't JSON with exactly a nonempty
    /// `username` and `password`.
    pub fn parse(secret: &str, value: &[u8]) -> Result<Self, RegistryCredentialsError> {
        let invalid = |problem| RegistryCredentialsError {
            secret: secret.to_owned(),
            problem,
        };
        let credentials = serde_json::from_slice::<Self>(value)
            .map_err(|error| invalid(RegistryCredentialsProblem::from(&error)))?;
        if credentials.username.is_empty() || credentials.password.is_empty() {
            return Err(invalid(RegistryCredentialsProblem::Empty));
        }
        Ok(credentials)
    }
}

impl std::fmt::Debug for RegistryCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RegistryCredentials")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutable_references_cannot_be_decoded_as_runtime_images() {
        for value in ["alpine:latest", "ghcr.io/example/app:v1"] {
            ImageReference::parse(value).expect("`ImageReference::parse` should succeed");
            let wire = serde_json::to_string(value).expect("the value serializes");
            serde_json::from_str::<RepositoryDigest>(&wire)
                .expect_err("`serde_json::from_str` should be rejected");
            serde_json::from_str::<ImmutableImage>(&wire)
                .expect_err("`serde_json::from_str` should be rejected");
        }
        let digest = format!("sha256:{}", "a".repeat(64));
        let repository = format!("alpine@{digest}");
        RepositoryDigest::parse(&repository).expect("`RepositoryDigest::parse` should succeed");
        ImmutableImage::parse(&repository).expect("`ImmutableImage::parse` should succeed");
        for (value, pushed) in [(&digest, false), (&repository, true)] {
            let image: BuiltImage =
                serde_json::from_value(value.as_str().into()).expect("the input deserializes");
            assert_eq!(matches!(image, BuiltImage::Pushed(_)), pushed);
            assert_eq!(
                image,
                BuiltImage::parse(value.as_str()).expect("the built image is valid")
            );
            assert_eq!(
                serde_json::to_value(&image).expect("the value serializes"),
                value.as_str()
            );
        }
        BuiltImage::parse("alpine:latest").expect_err("`BuiltImage::parse` should be rejected");
        ImmutableImage::parse(&digest).expect("`ImmutableImage::parse` should succeed");
        RepositoryDigest::parse(&digest).expect_err("`RepositoryDigest::parse` should be rejected");
        assert_eq!(
            RepositoryDigest::parse(&repository)
                .expect("the repository digest is valid")
                .digest()
                .as_str(),
            digest
        );
        ImmutableImage::parse(format!("alpine@sha256:{}", "A".repeat(64)))
            .expect_err("`ImmutableImage::parse` should be rejected");
    }

    #[test]
    fn registry_credentials_need_a_nonempty_username_and_password() {
        let credentials =
            RegistryCredentials::parse("ghcr", br#"{"username":"bot","password":"token"}"#)
                .expect("the login is valid");
        assert_eq!(credentials.username, "bot");
        assert!(!format!("{credentials:?}").contains("token"));
        for (value, problem) in [
            (
                &b"bot:token"[..],
                RegistryCredentialsProblem::NotJson { line: 1, column: 1 },
            ),
            (br#""token""#, RegistryCredentialsProblem::Fields),
            (br#"{"username":"bot"}"#, RegistryCredentialsProblem::Fields),
            (
                br#"{"username":"","password":"token"}"#,
                RegistryCredentialsProblem::Empty,
            ),
        ] {
            let error =
                RegistryCredentials::parse("ghcr", value).expect_err("the value is rejected");
            assert!(!error.to_string().contains("token"));
            assert_eq!(error.problem, problem);
        }
    }
}
