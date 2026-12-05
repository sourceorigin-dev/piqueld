//! Secrets the daemon generates, such as session tokens and passkey
//! ceremony bindings.
use super::{Auth, CREDENTIAL_PREFIX, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

/// A secret the daemon generated: unpadded URL-safe base64, after
/// [`CREDENTIAL_PREFIX`] for a credential's, so it goes in a cookie, a header
/// or a link as is. Only [`Self::generate`] and [`Self::credential`] build one.
pub(crate) struct Secret(String);

impl Secret {
    /// Generates 32 random bytes as unpadded URL-safe base64 (43 characters).
    pub(crate) fn generate() -> Result<Self> {
        Ok(Self(URL_SAFE_NO_PAD.encode(Auth::random::<32>()?)))
    }

    /// Generates a credential's secret, which carries the
    /// [`CREDENTIAL_PREFIX`] so leaked ones are easy to find with secret
    /// scanners:
    ///
    /// ```text
    /// pqd_q2C5Rk9…   (4 + 43 characters)
    /// ```
    pub(super) fn credential() -> Result<Self> {
        Ok(Self(format!("{CREDENTIAL_PREFIX}{}", Self::generate()?.0)))
    }

    /// A fixed secret for tests, such as `secret`, which must be unpadded
    /// URL-safe base64.
    #[cfg(test)]
    pub(super) fn fixed(value: &str) -> Self {
        Self(value.to_owned())
    }

    /// The secret's text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Prints `<redacted>`, like `piqueld_core::auth`'s secrets, so a secret
/// never reaches logs or panic messages.
impl std::fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl From<Secret> for String {
    fn from(secret: Secret) -> Self {
        secret.0
    }
}
