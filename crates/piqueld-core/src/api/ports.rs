//! Host TCP ports environments are granted, and what each one serves.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::num::NonZeroU16;
use utoipa::ToSchema;

use crate::resource::SERVICE_LABEL;
use crate::{ObservedApplication, ResolvedApplication, ServiceName};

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
        /// Docker publishes it to a running, healthy container.
        Serving => "serving",
        /// Docker publishes it, but no container is running and healthy.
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
    /// What it does now.
    pub state: PortState,
}

/// The host ports of an environment, by port.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PortsReport {
    /// The ports it is granted.
    pub granted: Vec<u16>,
    /// Every port granted, declared by its current runtime target or still
    /// published by one of its services.
    pub bindings: Vec<PortBinding>,
}

impl PortsReport {
    /// Reports the ports of an environment `granted` those ports, whose
    /// current runtime target is `target`, as `observed` in Docker. A port a
    /// service still publishes without its target declaring it, such as one
    /// being withdrawn, is listed as it is served.
    #[must_use]
    pub fn new(
        granted: &BTreeSet<u16>,
        target: Option<&ResolvedApplication>,
        observed: &ObservedApplication,
    ) -> Self {
        let mut bindings = target
            .into_iter()
            .flat_map(|target| &target.services)
            .flat_map(|service| {
                let observed = observed
                    .services
                    .iter()
                    .find(|observed| observed.name == service.name.as_str());
                service.ports.iter().map(move |port| {
                    let published = port.published.get();
                    let state = match observed {
                        _ if !granted.contains(&published) => PortState::NotGranted,
                        Some(observed) if observed.published.contains(port) => {
                            if observed.healthy_replicas() > 0 {
                                PortState::Serving
                            } else {
                                PortState::Down
                            }
                        }
                        _ => PortState::Pending,
                    };
                    PortBinding {
                        published,
                        service: Some(service.logical_name.clone()),
                        target: Some(port.target.get()),
                        state,
                    }
                })
            })
            .collect::<Vec<_>>();
        let mut listed = bindings
            .iter()
            .map(|binding| binding.published)
            .collect::<BTreeSet<_>>();
        for service in &observed.services {
            for port in &service.published {
                let published = port.published.get();
                if !listed.insert(published) {
                    continue;
                }
                bindings.push(PortBinding {
                    published,
                    service: service
                        .labels
                        .get(SERVICE_LABEL)
                        .and_then(|name| ServiceName::parse(name.clone()).ok()),
                    target: Some(port.target.get()),
                    state: if service.healthy_replicas() > 0 {
                        PortState::Serving
                    } else {
                        PortState::Down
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
