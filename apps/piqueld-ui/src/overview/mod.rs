//! Logic of the dashboard shell and its read-only views, kept apart from
//! their rendering in `browser/` so it compiles and is tested natively:
//! application health summaries and recent deployments, preview limits,
//! notification destinations, machines, build history, and the setup
//! checklist.

mod builds;
mod dashboard;
mod dns;
#[cfg(test)]
mod fixtures;
mod machines;
mod notifications;
mod setup;

pub use builds::{BuildList, OutputChunks, build_arguments};
pub use dashboard::{ApplicationRow, EnvironmentRow, PreviewLoad};
pub use dns::DnsProviderDraft;
pub use machines::MachineDraft;
pub use notifications::{DestinationDraft, Receives};
pub use setup::{SetupChecklist, SetupTask};
