//! This server's public addresses, `ingress.public_addresses`, which direct
//! public routes' managed A and AAAA records point at, and the record changes
//! a new set of addresses publishes.
use super::{PublicTraffic, SettingSource};
use crate::names::string_enum;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use utoipa::ToSchema;

/// This server's public addresses, where they come from, and the addresses
/// piqueld suggests, from `GET /api/v1/system/public-dns`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PublicDns {
    /// The addresses direct public routes' managed A and AAAA records point
    /// at; empty when none, which leaves those records to you.
    #[schema(value_type = Vec<String>)]
    pub addresses: Vec<IpAddr>,
    /// Where they come from: none (`default`), saved through the API
    /// (`changed`), or the configuration file's `ingress.public_addresses`
    /// (`configured`), which the API can't change.
    pub source: SettingSource,
    /// Addresses saved through the API that the configuration file
    /// overrides, which apply again once it no longer sets them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub overridden: Option<Vec<IpAddr>>,
    /// How public traffic reaches piqueld now. Only `direct` publishes the
    /// addresses: the tunnel has a CNAME record instead, and while public
    /// traffic is `off` no public route is served.
    pub public_traffic: PublicTraffic,
    /// Addresses this server reaches the internet from, as seen on its own
    /// network interfaces, without asking any outside service. Behind NAT or
    /// a load balancer, the address the internet sees is another one.
    pub candidates: Vec<AddressCandidate>,
}

impl PublicDns {
    /// Whether the configuration file sets the addresses.
    #[must_use]
    pub const fn pinned(&self) -> bool {
        matches!(self.source, SettingSource::Configured)
    }
}

/// An address piqueld suggests as a public address, and how far to trust it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct AddressCandidate {
    /// The address.
    #[schema(value_type = String)]
    pub address: IpAddr,
    /// What kind of address it is.
    pub scope: AddressScope,
}

string_enum! {
    #[serde]
    /// What kind of address an IP address is, which says whether others on
    /// the internet can reach it.
    pub enum AddressScope {
        /// A public address, which the internet can route to.
        Public => "public",
        /// A private, shared (CGNAT or tailnet) or unique local address, which
        /// only its own network reaches.
        Private => "private",
        /// A loopback, link-local, unspecified or multicast address, which
        /// no other machine reaches.
        Local => "local",
    }
}

impl AddressScope {
    /// The scope of `address`, an IPv4-mapped IPv6 address taking its IPv4
    /// address's.
    #[must_use]
    pub const fn of(address: IpAddr) -> Self {
        match address.to_canonical() {
            IpAddr::V4(v4) => {
                let [first, second, ..] = v4.octets();
                if v4.is_loopback()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_multicast()
                    || v4.is_broadcast()
                {
                    Self::Local
                } else if v4.is_private() || (first == 100 && second & 0xc0 == 64) {
                    Self::Private
                } else {
                    Self::Public
                }
            }
            IpAddr::V6(v6) => {
                let first = v6.segments()[0];
                if v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || first & 0xffc0 == 0xfe80
                {
                    Self::Local
                } else if first & 0xfe00 == 0xfc00 {
                    Self::Private
                } else {
                    Self::Public
                }
            }
        }
    }

    /// How sure piqueld is that an address of this scope reaches this
    /// server from the internet, as a sentence for the CLI and the dashboard.
    #[must_use]
    pub const fn advice(self) -> &'static str {
        match self {
            Self::Public => {
                "A public address on this server. A firewall, load balancer or floating IP in front of it can still answer on another: check with your hosting provider."
            }
            Self::Private => {
                "A private address: the internet can't reach it, so this server is probably behind NAT. Use the router's or provider's public address, which piqueld can't see without asking an outside service."
            }
            Self::Local => "No other machine reaches this address.",
        }
    }
}

/// The public addresses to save, or to preview with
/// `POST /api/v1/system/public-dns/addresses/check`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PublicAddressesRequest {
    /// IPv4 and IPv6 addresses, such as `["203.0.113.10", "2001:db8::10"]`.
    /// Duplicates count once. Empty saves no addresses, which leaves direct
    /// public routes' A and AAAA records to you.
    #[schema(value_type = Vec<String>)]
    pub addresses: Vec<IpAddr>,
}

/// Addresses separated by spaces or commas, such as
/// `203.0.113.10, 2001:db8::10`; empty text holds none.
impl std::str::FromStr for PublicAddressesRequest {
    type Err = std::net::AddrParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let addresses = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|address| !address.is_empty())
            .map(str::parse)
            .collect::<Result<_, _>>()?;
        Ok(Self { addresses })
    }
}

impl PublicAddressesRequest {
    /// The addresses in their order, each once, an IPv4-mapped IPv6
    /// address as its IPv4 address.
    #[must_use]
    pub fn unique(self) -> Vec<IpAddr> {
        let mut seen = std::collections::BTreeSet::new();
        self.addresses
            .into_iter()
            .map(|address| address.to_canonical())
            .filter(|address| seen.insert(*address))
            .collect()
    }
}

/// What saving a set of public addresses changes in DNS, from
/// `POST /api/v1/system/public-dns/addresses/check`. Nothing is written.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PublicDnsPreview {
    /// The addresses previewed, without duplicates.
    #[schema(value_type = Vec<String>)]
    pub addresses: Vec<IpAddr>,
    /// How public traffic reaches piqueld now, which decides whether the
    /// addresses are published.
    pub public_traffic: PublicTraffic,
    /// Each public hostname piqueld serves: the webhook and MCP hostnames and
    /// the public routes of applications the caller can read.
    pub hostnames: Vec<HostnameRecords>,
    /// Public route hostnames of applications the caller can't read, which
    /// the change affects too.
    #[serde(default)]
    pub hidden: u32,
    /// Why some addresses may not reach this server, one sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl PublicDnsPreview {
    /// How many hostnames' records piqueld would write.
    #[must_use]
    pub fn writes(&self) -> usize {
        self.hostnames
            .iter()
            .filter(|hostname| hostname.change.writes())
            .count()
    }

    /// What saving the previewed addresses writes, as a sentence for the
    /// CLI and the dashboard, which says when hostnames of applications the
    /// caller can't read may change too.
    #[must_use]
    pub fn summary(&self) -> String {
        let writes = match self.writes() {
            0 => "Saving these addresses writes no DNS record.".to_owned(),
            1 => "Saving these addresses writes the DNS records of 1 hostname.".to_owned(),
            writes => {
                format!("Saving these addresses writes the DNS records of {writes} hostnames.")
            }
        };
        match self.hidden {
            0 => writes,
            1 => format!(
                "{writes} The records of 1 more public route of an application you can't read may change too."
            ),
            hidden => format!(
                "{writes} The records of {hidden} more public routes of applications you can't read may change too."
            ),
        }
    }

    /// How many public routes of applications the caller can't read the
    /// preview leaves out, as a sentence for the CLI; `None` when none.
    #[must_use]
    pub fn hidden_note(&self) -> Option<String> {
        match self.hidden {
            0 => None,
            1 => Some("1 public route of an application you can't read isn't shown.".to_owned()),
            hidden => Some(format!(
                "{hidden} public routes of applications you can't read aren't shown."
            )),
        }
    }

    /// Whether the records in place match the previewed addresses, as a
    /// sentence for the dashboard: how many piqueld updates on its next pass,
    /// how many conflict or couldn't be read, and how many it didn't check
    /// because the caller can't read their applications.
    #[must_use]
    pub fn check_summary(&self) -> String {
        let count = |changes: &[RecordChange]| {
            self.hostnames
                .iter()
                .filter(|hostname| changes.contains(&hostname.change))
                .count()
        };
        let attention = count(&[RecordChange::Conflict, RecordChange::Unavailable]);
        let mut sentences = Vec::new();
        match self.writes() {
            0 => {}
            1 => sentences.push("1 hostname's records don't match yet: piqueld updates them on its next DNS pass.".to_owned()),
            writes => sentences.push(format!("{writes} hostnames' records don't match yet: piqueld updates them on its next DNS pass.")),
        }
        match attention {
            0 => {}
            1 => sentences.push("1 hostname's records conflict or couldn't be read.".to_owned()),
            attention => sentences.push(format!(
                "{attention} hostnames' records conflict or couldn't be read."
            )),
        }
        if sentences.is_empty() && count(&[RecordChange::Unchanged]) > 0 {
            sentences.push("The records piqueld manages match the public addresses.".to_owned());
        } else if sentences.is_empty() && !self.hostnames.is_empty() {
            sentences.push(
                "piqueld publishes no A or AAAA records for these hostnames: see each one's change."
                    .to_owned(),
            );
        }
        match self.hidden {
            0 => {}
            1 => sentences
                .push("1 public route of an application you can't read wasn't checked.".to_owned()),
            hidden => sentences.push(format!(
                "{hidden} public routes of applications you can't read weren't checked."
            )),
        }
        if sentences.is_empty() {
            sentences.push("No public hostname is served.".to_owned());
        }
        sentences.join(" ")
    }
}

/// One public hostname's A and AAAA records once the addresses change.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct HostnameRecords {
    /// The hostname.
    pub hostname: String,
    /// What it serves.
    pub serves: PublicHostnameUse,
    /// What happens to its records.
    pub change: RecordChange,
    /// Its records now, such as `A 203.0.113.10`, where piqueld could read
    /// them: in the zone of a DNS provider that sets `manage_records`.
    #[serde(default)]
    pub current: Vec<String>,
    /// The records it needs, which piqueld writes, or you do when its
    /// records are `manual`.
    #[serde(default)]
    pub desired: Vec<String>,
    /// Why, for the CLI and the dashboard.
    pub message: String,
}

string_enum! {
    #[serde]
    /// What a public hostname serves.
    pub enum PublicHostnameUse {
        /// An application's public route.
        Route => "route",
        /// GitHub webhook deliveries, `ingress.webhook_hostname`.
        Webhooks => "webhooks",
        /// The MCP endpoint, `ingress.mcp_hostname`.
        Mcp => "mcp",
    }
}

impl PublicHostnameUse {
    /// How the CLI and the dashboard name it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Route => "Public route",
            Self::Webhooks => "GitHub webhooks",
            Self::Mcp => "MCP endpoint",
        }
    }
}

string_enum! {
    #[serde]
    /// What happens to a public hostname's A and AAAA records once the
    /// public addresses change.
    pub enum RecordChange {
        /// piqueld claims the name and creates its records.
        Create => "create",
        /// piqueld changes the records it owns.
        Update => "update",
        /// The records already match.
        Unchanged => "unchanged",
        /// piqueld stops keeping the records it owns current, and leaves
        /// them as they are: without addresses, they are yours again.
        Release => "release",
        /// No DNS provider that sets `manage_records` holds the zone, or
        /// there are no addresses: you keep the records yourself.
        Manual => "manual",
        /// Records piqueld doesn't own are already there. piqueld never
        /// overwrites them.
        Conflict => "conflict",
        /// Public traffic is off or goes through the Cloudflare Tunnel, so
        /// the addresses aren't published.
        Unpublished => "unpublished",
        /// The DNS provider couldn't be read, so the change isn't known.
        Unavailable => "unavailable",
    }
}

impl RecordChange {
    /// Whether piqueld writes to the DNS provider for it.
    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::Create | Self::Update)
    }
}
