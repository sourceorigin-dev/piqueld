//! Host TCP ports environments are granted, and what each one serves.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::num::NonZeroU16;
use utoipa::ToSchema;

use crate::{ResolvedApplication, ServiceName};

/// Host ports no environment may be granted: the gateway's HTTP and HTTPS
/// listeners, and Docker Swarm's cluster management and node communication.
pub const RESERVED_PORTS: [u16; 4] = [80, 443, 2377, 7946];

/// Sets the host TCP ports an environment is granted, replacing the ones it
/// had.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentPortsRequest {
    /// Host TCP ports, from 1 to 65,535, that no other environment holds and
    /// piqueld doesn't reserve (80, 443, 2377 and 7946). Empty revokes every
    /// port.
    #[schema(value_type = Vec<u16>)]
    pub ports: BTreeSet<NonZeroU16>,
}

crate::names::string_enum! {
    #[serde]
    /// What a host port of an environment does now.
    pub enum PortState {
        /// The gateway forwards it to a service with a healthy replica.
        Serving => "serving",
        /// The gateway or its backend is unavailable.
        Down => "down",
        /// Granted and declared, but not published yet: the environment isn't
        /// deployed with it, or the port is in use elsewhere.
        Pending => "pending",
        /// A service declares it, but the environment isn't granted it.
        NotGranted => "not_granted",
        /// Granted, but no service of the deployed target declares it.
        Unused => "unused",
    }
}

/// One host port of an environment: granted, declared by a service, or both.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PortBinding {
    /// Host TCP port.
    pub published: u16,
    /// The service declaring it; absent when none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<ServiceName>,
    /// The container port it forwards to; absent when no service declares it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<u16>,
    /// Whether the gateway forwards the client address using PROXY v2.
    #[serde(default)]
    pub proxy_protocol: bool,
    /// What it does now.
    pub state: PortState,
}

/// The host ports of an environment, by port.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PortsReport {
    /// The ports it is granted.
    pub granted: Vec<u16>,
    /// Granted and declared ports, plus the last applied mapping for each gateway listener.
    pub bindings: Vec<PortBinding>,
}

impl PortsReport {
    /// Lists declarations and grants before accounting for active gateway listeners.
    #[must_use]
    pub fn new(granted: &BTreeSet<u16>, target: Option<&ResolvedApplication>) -> Self {
        let mut bindings = Vec::new();
        let mut listed = BTreeSet::new();
        for service in target.into_iter().flat_map(|target| &target.services) {
            for port in &service.ports {
                let published = port.published.get();
                if !listed.insert(published) {
                    continue;
                }
                bindings.push(PortBinding {
                    published,
                    proxy_protocol: port.proxy_protocol,
                    service: Some(service.logical_name.clone()),
                    target: Some(port.target.get()),
                    state: if granted.contains(&published) {
                        PortState::Pending
                    } else {
                        PortState::NotGranted
                    },
                });
            }
        }
        bindings.extend(
            granted
                .iter()
                .filter(|port| !listed.contains(port))
                .map(|&published| PortBinding {
                    published,
                    proxy_protocol: false,
                    service: None,
                    target: None,
                    state: PortState::Unused,
                }),
        );
        bindings.sort_by_key(|binding| binding.published);
        Self {
            granted: granted.iter().copied().collect(),
            bindings,
        }
    }
}

/// Installation TCP listeners and port grants for readable environments.
/// A listening socket alone says nothing about firewall reachability.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct HostPorts {
    /// Applied private TCP routes for readable environments, including previews.
    #[serde(default)]
    pub private: Vec<PrivatePort>,
    /// Host ports reserved for the gateway and Swarm.
    pub reserved: Vec<u16>,
    /// Listening IPv4 sockets by local address and port, absent if unavailable.
    pub ipv4: Option<Vec<String>>,
    /// Listening IPv6 sockets by local address and port, absent if unavailable.
    pub ipv6: Option<Vec<String>>,
    /// Environments whose grants the caller can inspect.
    pub environments: Vec<HostEnvironmentPorts>,
}

/// A non-preview environment and its host TCP ports.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct HostEnvironmentPorts {
    /// Environment identifier for grant changes.
    pub id: crate::EnvironmentId,
    /// Application identifier for the environment page.
    pub application_id: crate::ApplicationId,
    /// Owning application name.
    pub application: String,
    /// Environment name within the application.
    pub environment: String,
    /// Grants, declarations and published bindings.
    pub ports: PortsReport,
    /// Whether Docker observation succeeded or no deployed target needed it.
    pub observed: bool,
}

/// One TCP listener in the applied routing table. Reachability depends on tailnet policy.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct PrivatePort {
    /// Application name.
    pub application: String,
    /// Environment name or preview slug.
    pub environment: String,
    /// Private address clients connect to.
    pub hostname: crate::manifest::RouteHostname,
    /// Port clients connect to.
    pub port: u16,
    /// Destination service.
    pub service: ServiceName,
    /// Port on the destination service.
    pub target: u16,
    /// Whether the backend receives a PROXY v2 header.
    pub proxy_protocol: bool,
}
