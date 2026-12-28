//! TCP ports a service publishes on the host, and the checks they need.

use super::Service;
use super::ValidationError;
use super::variables::Typed;
use crate::ApiErrorCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::num::NonZeroU16;
use utoipa::ToSchema;

/// A host TCP port that forwards to a port of the service's container, once
/// an account with `ports:publish` grants the port to the environment.
/// The application handles any TLS itself.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishedPort {
    /// Host TCP port, from 1 to 65,535, unique in the application. Use a
    /// variable to publish another port in each environment.
    pub published: Typed<u16>,
    /// Container port the connections go to, from 1 to 65,535, reached by
    /// no other host port of the service. `published` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Typed<u16>>,
    /// Send the client address in a PROXY v2 header before the data.
    /// Off by default. Without it the backend sees the gateway address.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proxy_protocol: bool,
}

/// A validated [`PublishedPort`].
#[derive(
    Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, ToSchema,
)]
#[serde(deny_unknown_fields)]
pub struct ValidatedPublishedPort {
    /// Host TCP port.
    #[schema(value_type = u16, minimum = 1)]
    pub published: NonZeroU16,
    /// Container port.
    #[schema(value_type = u16, minimum = 1)]
    pub target: NonZeroU16,
    /// Whether the public gateway sends the client address using PROXY v2.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proxy_protocol: bool,
}

impl std::str::FromStr for PublishedPort {
    type Err = std::num::ParseIntError;

    /// Parses `PUBLISHED[:TARGET][+proxy]`, with ports or templates
    /// referencing variables.
    ///
    /// ```text
    /// "25" -> published 25 | "2525:25" -> published 2525, target 25
    /// ```
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let raw = value.strip_suffix("+proxy");
        let value = raw.unwrap_or(value);
        let (published, target) = value
            .split_once(':')
            .map_or((value, None), |(published, target)| {
                (published, Some(target))
            });
        Ok(Self {
            proxy_protocol: raw.is_some(),
            published: published.parse()?,
            target: target.map(str::parse).transpose()?,
        })
    }
}

impl std::fmt::Display for PublishedPort {
    /// Writes `PUBLISHED[:TARGET][+proxy]`.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.target {
            Some(target) => write!(formatter, "{}:{target}", self.published),
            None => write!(formatter, "{}", self.published),
        }?;
        if self.proxy_protocol {
            formatter.write_str("+proxy")?;
        }
        Ok(())
    }
}

impl ValidatedPublishedPort {
    /// Most ports one service may publish.
    pub const MAX_PER_SERVICE: usize = 16;

    /// Converts back to the editable input shape, omitting a target equal to
    /// the published port.
    #[must_use]
    pub fn to_input(self) -> PublishedPort {
        PublishedPort {
            proxy_protocol: self.proxy_protocol,
            published: Typed::Literal(self.published.get()),
            target: (self.target != self.published).then_some(Typed::Literal(self.target.get())),
        }
    }

    /// The `port_invalid` error of a zero port at `path`.
    pub(super) fn zero(path: &str) -> ValidationError {
        ValidationError::new(
            ApiErrorCode::PortInvalid,
            path,
            "a port must be between 1 and 65535",
        )
    }
}

impl Service {
    /// Checks the ports the service at `base` publishes: at most
    /// [`ValidatedPublishedPort::MAX_PER_SERVICE`], nonzero literals, a host
    /// port no earlier service of the application in `taken` publishes, one
    /// host port per container port.
    pub(super) fn validate_ports(
        &self,
        base: &str,
        taken: &mut BTreeSet<u16>,
        errors: &mut Vec<ValidationError>,
    ) {
        if self.ports.is_empty() {
            return;
        }
        if self.ports.len() > ValidatedPublishedPort::MAX_PER_SERVICE {
            errors.push(ValidationError::new(
                ApiErrorCode::PortCountExcessive,
                format!("{base}.ports"),
                format!(
                    "a service publishes at most {} ports",
                    ValidatedPublishedPort::MAX_PER_SERVICE
                ),
            ));
        }
        let mut targets = BTreeSet::new();
        for (index, port) in self.ports.iter().enumerate() {
            let path = format!("{base}.ports[{index}]");
            let mut duplicate = false;
            if port.published.literal() == Some(&0) {
                errors.push(ValidatedPublishedPort::zero(&format!("{path}.published")));
            } else if let Some(published) = port.published.literal()
                && !taken.insert(*published)
            {
                duplicate = true;
                errors.push(ValidationError::new(
                    ApiErrorCode::PortDuplicate,
                    format!("{path}.published"),
                    format!("host port {published} is published more than once"),
                ));
            }
            if let Some(target) = port
                .target
                .as_ref()
                .map_or(port.published.literal(), Typed::literal)
                .filter(|target| **target != 0)
                && !targets.insert(*target)
                && !duplicate
            {
                errors.push(ValidationError::new(
                    ApiErrorCode::PortDuplicate,
                    format!("{path}.target"),
                    format!("container port {target} receives more than one host port"),
                ));
            }
            if port
                .target
                .as_ref()
                .and_then(Typed::literal)
                .is_some_and(|target| *target == 0)
            {
                errors.push(ValidatedPublishedPort::zero(&format!("{path}.target")));
            }
        }
    }
}

/// A private TCP listener. A number forwards unchanged to the same port.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum TcpEndpoint {
    /// Forward to the same port with no protocol header.
    #[schema(value_type = u16)]
    Direct(NonZeroU16),
    /// Forward to a chosen backend port with optional client metadata.
    Forward {
        /// Listener on the Tailscale Service.
        #[schema(value_type = u16, minimum = 1)]
        port: NonZeroU16,
        /// Backend port. Defaults to the listener port.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(value_type = Option<u16>, minimum = 1)]
        target: Option<NonZeroU16>,
        /// Send a PROXY v2 header before the client's data. The backend must support it.
        #[serde(default)]
        proxy_protocol: bool,
    },
}

impl TcpEndpoint {
    /// Listener port, backend port and whether to send PROXY v2.
    #[must_use]
    pub fn forwarding(self) -> (NonZeroU16, NonZeroU16, bool) {
        match self {
            Self::Direct(port) => (port, port, false),
            Self::Forward {
                port,
                target,
                proxy_protocol,
            } => (port, target.unwrap_or(port), proxy_protocol),
        }
    }
}

impl std::str::FromStr for TcpEndpoint {
    type Err = std::num::ParseIntError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let raw = value.strip_suffix("+proxy");
        let (port, target) = raw
            .unwrap_or(value)
            .split_once(':')
            .map_or((raw.unwrap_or(value), None), |(port, target)| {
                (port, Some(target))
            });
        let port = port.parse()?;
        if target.is_none() && raw.is_none() {
            return Ok(Self::Direct(port));
        }
        Ok(Self::Forward {
            port,
            target: target.map(str::parse).transpose()?,
            proxy_protocol: raw.is_some(),
        })
    }
}

impl std::fmt::Display for TcpEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (port, target, proxy) = self.forwarding();
        write!(f, "{port}")?;
        if port != target {
            write!(f, ":{target}")?;
        }
        if proxy {
            f.write_str("+proxy")?;
        }
        Ok(())
    }
}
