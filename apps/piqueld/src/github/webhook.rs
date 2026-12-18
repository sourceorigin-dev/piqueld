//! GitHub App webhook authentication and repository matching.
use super::Repository;
use serde::Deserialize;

/// What a push delivery says, of which only the repository is read.
#[derive(Deserialize)]
pub(crate) struct Push {
    /// The repository pushed to.
    repository: PushedRepository,
}

/// The repository a push names.
#[derive(Deserialize)]
struct PushedRepository {
    /// Its `owner/name`.
    full_name: String,
}

/// A delivery's `X-Hub-Signature-256` header, `sha256=<64 hex digits>`: the
/// HMAC-SHA256 of its body under the app's webhook secret.
pub(crate) struct Signature([u8; 32]);

/// A delivery that fails authentication.
pub(crate) struct InvalidSignature;

impl Signature {
    /// Returns `InvalidSignature` if authentication fails, `Some(Push)` for a
    /// readable push and `None` for other events or malformed push bodies.
    pub(crate) fn verify(
        &self,
        secret: &[u8],
        push: bool,
        body: &[u8],
    ) -> Result<Option<Push>, InvalidSignature> {
        if !self.verifies(secret, body) {
            return Err(InvalidSignature);
        }
        Ok(push.then(|| serde_json::from_slice(body).ok()).flatten())
    }

    /// Parses the header value, or `None` when it is malformed.
    pub(crate) fn parse(header: &str) -> Option<Self> {
        let nibble = |digit: u8| {
            char::from(digit)
                .to_digit(16)
                .and_then(|value| u8::try_from(value).ok())
        };
        let (pairs, []) = header.strip_prefix("sha256=")?.as_bytes().as_chunks::<2>() else {
            return None;
        };
        let digest = pairs
            .iter()
            .map(|&[high, low]| Some(nibble(high)? << 4 | nibble(low)?))
            .collect::<Option<Vec<_>>>()?;
        Some(Self(digest.try_into().ok()?))
    }

    /// The signature of `body` under `secret`.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(map_err_ignore, reason = "the error is the digest itself")
    )]
    pub(crate) fn of(secret: &[u8], body: &[u8]) -> Result<Self, openssl::error::ErrorStack> {
        let key = openssl::pkey::PKey::hmac(secret)?;
        let digest = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key)?
            .sign_oneshot_to_vec(body)?;
        Ok(Self(
            digest
                .try_into()
                .map_err(|_| openssl::error::ErrorStack::get())?,
        ))
    }

    /// Whether this signs `body` under `secret`, compared in constant time.
    fn verifies(&self, secret: &[u8], body: &[u8]) -> bool {
        match Self::of(secret, body) {
            Ok(expected) => openssl::memcmp::eq(&expected.0, &self.0),
            Err(error) => {
                log_error!(ERROR, error, "webhook signature could not be computed");
                false
            }
        }
    }
}

/// The header form, `sha256=<hex>`, for tests sending deliveries.
#[cfg(test)]
impl std::fmt::Display for Signature {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("sha256=")?;
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl crate::repository::Notification for Push {
    fn matches(&self, connection: &piqueld_core::manifest::RepositoryManifest) -> bool {
        Repository::parse(&connection.repository.url).is_some_and(|repository| {
            repository
                .key()
                .eq_ignore_ascii_case(&self.repository.full_name)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// GitHub's documented example: secret "It's a Secret to Everybody",
    /// payload "Hello, World!".
    const EXAMPLE: &str = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

    #[test]
    fn signatures_verify_only_their_secret_and_body() {
        let secret = b"It's a Secret to Everybody";
        let signature = Signature::parse(EXAMPLE).expect("the signature parses");
        assert!(signature.verifies(secret, b"Hello, World!"));
        assert!(!signature.verifies(secret, b"Hello, World?"));
        assert!(!signature.verifies(b"another secret", b"Hello, World!"));
        for malformed in [
            "",
            "sha1=757107ea0eb2509fc211221cce984b8a37570b6d",
            &EXAMPLE[..EXAMPLE.len() - 2],
            &EXAMPLE.replace('7', "g"),
            &EXAMPLE.replacen('7', "+", 1),
        ] {
            assert!(Signature::parse(malformed).is_none(), "{malformed}");
        }
    }
}
