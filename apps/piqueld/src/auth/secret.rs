//! Secrets the daemon generates, such as session tokens and passkey
//! ceremony bindings.
use super::{Auth, CREDENTIAL_PREFIX, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

/// A secret the daemon generated: unpadded URL-safe base64, after
/// [`CREDENTIAL_PREFIX`] for a credential's, so it goes in a cookie, a header
/// or a link as is. Only [`Self::generate`] and [`Self::credential`] build one.
/// It is wiped from memory when dropped, like the buffer of random bytes it
/// encodes.
pub(crate) struct Secret(Zeroizing<String>);

impl Secret {
    /// Generates 32 random bytes as unpadded URL-safe base64 (43 characters).
    pub(crate) fn generate() -> Result<Self> {
        let bytes = Auth::random::<32>()?;
        let secret = URL_SAFE_NO_PAD.encode(bytes.as_slice());
        Ok(Self(Zeroizing::new(secret)))
    }

    /// Generates a credential's secret, which carries the
    /// [`CREDENTIAL_PREFIX`] so leaked ones are easy to find with secret
    /// scanners:
    ///
    /// ```text
    /// pqd_q2C5Rk9…   (4 + 43 characters)
    /// ```
    pub(super) fn credential() -> Result<Self> {
        let secret = Self::generate()?;
        let mut credential = String::with_capacity(CREDENTIAL_PREFIX.len() + secret.0.len());
        credential.push_str(CREDENTIAL_PREFIX);
        credential.push_str(&secret.0);
        Ok(Self(Zeroizing::new(credential)))
    }

    /// A fixed secret for tests, such as `secret`, which must be unpadded
    /// URL-safe base64.
    #[cfg(test)]
    pub(super) fn fixed(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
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
