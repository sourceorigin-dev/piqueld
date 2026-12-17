//! This server's public addresses, which direct public routes' managed A and
//! AAAA records point at: suggesting them, previewing the record changes a
//! new set makes, and saving them, which applies without a restart.
use super::{ApplicationError, ApplicationService, Author};
use crate::ingress::Ingress;
use piqueld_core::access::Scope;
use piqueld_core::api::{
    AddressCandidate, AddressScope, PublicAddressesRequest, PublicDns, PublicDnsPreview,
    PublicTraffic, SettingSource,
};
use piqueld_store::{Store, StoreError};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// What the configuration file calls the public addresses, in a refusal.
const PINNED: &str = "Public addresses";

impl ApplicationService {
    /// The configuration file's `ingress.public_addresses`, which pins them.
    fn pinned_public_addresses(&self) -> Option<&[IpAddr]> {
        self.configuration
            .as_ref()?
            .daemon
            .ingress
            .public_addresses
            .as_deref()
    }

    /// Applies the saved public addresses to `ingress` unless the
    /// configuration file sets them, as the daemon starts.
    ///
    /// # Errors
    /// Returns storage errors.
    pub(super) async fn restore_public_addresses(
        ingress: &Ingress,
        store: &Store,
        pinned: bool,
    ) -> Result<(), StoreError> {
        if !pinned && let Some(addresses) = store.public_addresses().await? {
            ingress.set_public_addresses(addresses);
        }
        Ok(())
    }

    /// The public addresses, where they come from, saved ones the
    /// configuration file overrides, how public traffic reaches piqueld, and
    /// the addresses this server reaches the internet from.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn public_dns(&self) -> Result<PublicDns, ApplicationError> {
        let stored = self.store.public_addresses().await?;
        let (addresses, source, overridden) = match (self.pinned_public_addresses(), stored) {
            (Some(pinned), stored) => (
                PublicAddressesRequest {
                    addresses: pinned.to_vec(),
                }
                .unique(),
                SettingSource::Configured,
                stored,
            ),
            (None, Some(stored)) => (stored, SettingSource::Changed, None),
            (None, None) => (Vec::new(), SettingSource::Default, None),
        };
        Ok(PublicDns {
            addresses,
            source,
            overridden,
            public_traffic: self.public_traffic(),
            candidates: Self::address_candidates().await,
        })
    }

    /// How public traffic reaches piqueld now; `off` without ingress.
    fn public_traffic(&self) -> PublicTraffic {
        self.ingress
            .as_ref()
            .map_or(PublicTraffic::Off, |ingress| ingress.public_traffic())
    }

    /// The addresses the host's routing table picks to reach the internet,
    /// one IPv4 and one IPv6 at most, without a loopback or link-local one.
    /// Connecting a UDP socket only looks the route up: nothing is sent, and
    /// no outside service is asked.
    async fn address_candidates() -> Vec<AddressCandidate> {
        let routes = [
            (
                IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
            ),
            (
                IpAddr::V6(Ipv6Addr::UNSPECIFIED),
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)),
            ),
        ];
        let mut candidates = Vec::new();
        for (local, remote) in routes {
            let Ok(socket) = tokio::net::UdpSocket::bind(SocketAddr::new(local, 0)).await else {
                continue;
            };
            if socket.connect(SocketAddr::new(remote, 9)).await.is_err() {
                continue;
            }
            let Ok(address) = socket.local_addr().map(|address| address.ip()) else {
                continue;
            };
            let scope = AddressScope::of(address);
            if scope != AddressScope::Local {
                candidates.push(AddressCandidate { address, scope });
            }
        }
        candidates
    }

    /// What saving `addresses` would change in each public hostname's DNS
    /// records, naming only the routes of `readable` applications and
    /// counting the others. Writes nothing.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn preview_public_addresses(
        &self,
        readable: &Scope,
        addresses: Vec<IpAddr>,
    ) -> Result<PublicDnsPreview, ApplicationError> {
        let public_traffic = self.public_traffic();
        let previews = match &self.ingress {
            Some(ingress) => {
                ingress
                    .preview_public_records(&addresses, public_traffic)
                    .await?
            }
            None => Vec::new(),
        };
        let environments = self.store.readable_environments(readable).await?;
        let (hostnames, hidden): (Vec<_>, Vec<_>) =
            previews.into_iter().partition(|(environment, _)| {
                environment.as_ref().is_none_or(|environment| {
                    environments
                        .as_ref()
                        .is_none_or(|readable| readable.contains(environment.as_str()))
                })
            });
        let warnings = addresses
            .iter()
            .map(|&address| (address, AddressScope::of(address)))
            .filter(|(_, scope)| *scope != AddressScope::Public)
            .map(|(address, scope)| format!("{address}: {}", scope.advice()))
            .collect();
        Ok(PublicDnsPreview {
            addresses,
            public_traffic,
            hostnames: hostnames.into_iter().map(|(_, records)| records).collect(),
            hidden: u32::try_from(hidden.len()).unwrap_or(u32::MAX),
            warnings,
        })
    }

    /// Saves `addresses` as the public addresses, or forgets the saved ones
    /// with `None`, which the author needs `settings:manage` for, and points
    /// direct public routes' managed records at them from the next DNS pass.
    /// Public traffic stays as it is.
    ///
    /// # Errors
    /// Returns 409 `integration_pinned` while the configuration file sets
    /// them, 400 `public_address_invalid` for an address no other machine
    /// reaches, or the store's refusal.
    pub async fn set_public_addresses(
        &self,
        author: Author<'_>,
        addresses: Option<Vec<IpAddr>>,
    ) -> Result<PublicDns, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if self.pinned_public_addresses().is_some() {
            return Err(ApplicationError::IntegrationPinned(PINNED));
        }
        if let Some(&local) = addresses
            .iter()
            .flatten()
            .find(|&&address| AddressScope::of(address) == AddressScope::Local)
        {
            return Err(ApplicationError::PublicAddressLocal(local));
        }
        self.store
            .set_public_addresses(author, addresses.as_deref())
            .await?;
        if let Some(ingress) = &self.ingress {
            ingress.set_public_addresses(addresses.unwrap_or_default());
        }
        self.public_dns().await
    }
}
