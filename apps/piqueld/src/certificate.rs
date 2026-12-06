//! TLS certificate inspection shared by ingress and the daemon's tailnet node.

/// The validity period of a certificate chain's leaf, in Unix milliseconds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Validity {
    /// Start of the validity period.
    pub(crate) not_before_ms: i64,
    /// End of the validity period.
    pub(crate) not_after_ms: i64,
}

/// Why a chain's leaf certificate could not be read. Its text is the parser's;
/// callers keep it as their source and name the failing [`part`](Self::part)
/// after their own verb, as in "invalid certificate PEM: ...".
#[derive(Debug, thiserror::Error)]
pub enum LeafError {
    /// The first PEM block could not be decoded.
    #[error(transparent)]
    Pem(x509_parser::nom::Err<x509_parser::error::PEMError>),
    /// The first PEM block is not an X.509 certificate.
    #[error(transparent)]
    X509(x509_parser::nom::Err<x509_parser::error::X509Error>),
}

impl LeafError {
    /// The part of the chain that failed: `certificate PEM` or `certificate`.
    #[must_use]
    pub const fn part(&self) -> &'static str {
        match self {
            Self::Pem(_) => "certificate PEM",
            Self::X509(_) => "certificate",
        }
    }
}

impl Validity {
    /// Reads the validity of the first certificate in the PEM `chain`.
    ///
    /// # Errors
    /// Returns [`LeafError`] when the first PEM block is not an X.509 certificate.
    pub(crate) fn of_leaf(chain: &[u8]) -> Result<Self, LeafError> {
        let (_, pem) = x509_parser::pem::parse_x509_pem(chain).map_err(LeafError::Pem)?;
        let leaf = pem.parse_x509().map_err(LeafError::X509)?;
        let validity = leaf.validity();
        Ok(Self {
            not_before_ms: validity.not_before.timestamp().saturating_mul(1000),
            not_after_ms: validity.not_after.timestamp().saturating_mul(1000),
        })
    }
}

/// A self-signed X.509 v3 test certificate and its RSA key.
#[cfg(test)]
pub(crate) struct SelfSigned {
    /// The certificate's private key.
    pub(crate) key: openssl::pkey::PKey<openssl::pkey::Private>,
    /// The certificate, signed by [`Self::key`].
    pub(crate) certificate: openssl::x509::X509,
}

#[cfg(test)]
impl SelfSigned {
    /// A certificate valid from `not_before` to `not_after`.
    pub(crate) fn new(
        not_before: &openssl::asn1::Asn1TimeRef,
        not_after: &openssl::asn1::Asn1TimeRef,
    ) -> Self {
        use openssl::{hash::MessageDigest, pkey::PKey, rsa::Rsa, x509::X509Builder};
        let key = PKey::from_rsa(Rsa::generate(2048).expect("the RSA key is generated"))
            .expect("the RSA key is a private key");
        let mut certificate = X509Builder::new().expect("the builder is created");
        certificate.set_version(2).expect("set version succeeds");
        certificate.set_pubkey(&key).expect("set pubkey succeeds");
        certificate
            .set_not_before(not_before)
            .expect("set not before succeeds");
        certificate
            .set_not_after(not_after)
            .expect("set not after succeeds");
        certificate
            .sign(&key, MessageDigest::sha256())
            .expect("sign succeeds");
        Self {
            key,
            certificate: certificate.build(),
        }
    }
}
