//! Transport-independent wording of the dashboard's event lists: what each
//! event is about, in words.

use piqueld_client::timeline::StepKey;
use piqueld_client::{Event, EventDetail, EventKind, Phase};

/// An event kind or other identifier as words: `action_succeeded` reads
/// "action succeeded".
#[must_use]
pub fn words(identifier: &str) -> String {
    identifier.replace('_', " ")
}

/// How a phase names a step in the dashboard's lists.
pub trait StepName {
    /// The step of this phase working on `resource`, such as "Wait for
    /// service web". Preparing and planning name no resource: theirs is what
    /// blocks them, not what they work on.
    fn step(self, resource: Option<&str>) -> String;
}

impl StepName for Phase {
    fn step(self, resource: Option<&str>) -> String {
        let resource = resource.filter(|_| !matches!(self, Self::Preparing | Self::Planning));
        StepKey {
            phase: self,
            resource: resource.map(str::to_owned),
        }
        .to_string()
    }
}

/// How an event reads in the dashboard's lists.
pub trait EventFacts {
    /// What the event is about, read first. A change of state says what
    /// changed and to what, a plan how many steps it lists or what blocks
    /// it, and an action's event names its step, such as "Wait for service
    /// web". Other events read as their message, unless that only repeats
    /// their kind; else the resource they concern, else their kind as
    /// words.
    fn headline(&self) -> String;
}

impl EventFacts for Event {
    fn headline(&self) -> String {
        let kind = words(&self.kind);
        let message = self
            .message
            .clone()
            .filter(|message| !message.is_empty() && *message != kind);
        let step = || self.phase.map(|phase| phase.step(self.resource.as_deref()));
        let headline = match self.known_kind() {
            Some(EventKind::StatusChanged) => {
                message.map(|state| format!("Environment is {}", words(&state)))
            }
            Some(EventKind::HealthChanged) => {
                message.map(|health| format!("Runtime health is {}", words(&health)))
            }
            Some(EventKind::PlanRecorded) => Some(match (&self.resource, &self.detail) {
                (Some(blocker), _) => format!("Plan blocked by {blocker}"),
                (None, Some(EventDetail::Planned { steps, .. })) => match steps.len() {
                    0 => "Planned no further steps".to_owned(),
                    1 => "Planned 1 step".to_owned(),
                    steps => format!("Planned {steps} steps"),
                },
                (None, _) => "Planned the next steps".to_owned(),
            }),
            Some(
                EventKind::ActionStarted
                | EventKind::ActionRequested
                | EventKind::ActionRetry
                | EventKind::ActionProgressed
                | EventKind::ActionSucceeded
                | EventKind::ActionFailed
                | EventKind::ActionOutcomeUnknown
                | EventKind::ResourceMutated,
            ) => message.or_else(step),
            _ => message.or_else(|| self.resource.clone()).or_else(step),
        };
        headline.unwrap_or(kind)
    }
}

#[cfg(test)]
mod tests;
