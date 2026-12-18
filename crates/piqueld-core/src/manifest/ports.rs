//! TCP ports a service publishes on the host, and the checks they need.

use super::ValidationError;
use super::variables::Typed;
use super::{RolloutOrder, Service};
use crate::ApiErrorCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::num::NonZeroU16;
use utoipa::ToSchema;

/// A host TCP port that forwards to a port of the service's container, once
/// an account with `ports:publish` grants the port to the environment.
/// Connections arrive unchanged and, over IPv4, from the client's own
/// address; the application handles any TLS itself.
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
}

impl std::str::FromStr for PublishedPort {
    type Err = std::num::ParseIntError;

    /// Parses `PUBLISHED` or `PUBLISHED:TARGET`, each a port or a template
    /// referencing variables.
    ///
    /// ```text
    /// "25" -> published 25 | "2525:25" -> published 2525, target 25
    /// ```
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (published, target) = value
            .split_once(':')
            .map_or((value, None), |(published, target)| {
                (published, Some(target))
            });
        Ok(Self {
            published: published.parse()?,
            target: target.map(str::parse).transpose()?,
        })
    }
}

impl std::fmt::Display for PublishedPort {
    /// Writes `PUBLISHED`, or `PUBLISHED:TARGET` with a target.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.target {
            Some(target) => write!(formatter, "{}:{target}", self.published),
            None => write!(formatter, "{}", self.published),
        }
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
    /// host port per container port, one replica and no start-first rollout.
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
        if self
            .replicas
            .literal()
            .is_some_and(|replicas| *replicas > 1)
        {
            errors.push(ValidationError::new(
                ApiErrorCode::PortReplicas,
                format!("{base}.replicas"),
                "a service publishing ports runs at most one replica, since one container holds each host port",
            ));
        }
        if self
            .rollout
            .order
            .as_ref()
            .and_then(Typed::literal)
            .is_some_and(|order| *order == RolloutOrder::StartFirst)
        {
            errors.push(ValidationError::new(
                ApiErrorCode::PortStartFirst,
                format!("{base}.rollout.order"),
                "a service publishing ports rolls out stop-first, since its host ports are free only once the old container stops",
            ));
        }
    }
}
