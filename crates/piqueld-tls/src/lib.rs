//! The TLS of every connection piqueld and `piquelctl` open: rustls on its
//! aws-lc-rs provider, which offers the hybrid post-quantum key exchange
//! `X25519MLKEM768` first, since this crate turns on rustls's
//! `prefer-post-quantum`.
//!
//! Every HTTPS client is built by [`client_builder`], and clippy's
//! `disallowed-methods` bans reqwest's own constructors everywhere else.
//! Tonic and instant-acme are built on the same provider, the only one
//! compiled in, and use it without being told to.

use rustls::crypto::{CryptoProvider, aws_lc_rs};

/// A builder of an HTTPS client on the process's TLS provider, which this
/// installs on first use. reqwest has no provider of its own, and panics when
/// it builds a client before one is installed.
#[expect(
    clippy::disallowed_methods,
    reason = "`client_builder` is the one place allowed to start a reqwest client."
)]
pub fn client_builder() -> reqwest::ClientBuilder {
    if CryptoProvider::get_default().is_none() {
        drop(aws_lc_rs::default_provider().install_default());
    }
    reqwest::Client::builder()
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;
    use rustls::crypto::CryptoProvider;

    /// Clients send their key share for the first group, so a server picks the
    /// hybrid only while it leads the list.
    #[test]
    fn clients_offer_the_hybrid_key_exchange_first() {
        drop(super::client_builder());
        let provider = CryptoProvider::get_default().expect("client_builder installs a provider");
        assert_eq!(
            provider.kx_groups.first().map(|group| group.name()),
            Some(NamedGroup::X25519MLKEM768)
        );
    }
}
