//! Shared daemon API and its transport adapters.

pub mod http;
mod service;

pub use service::{
    Actor, AddressSources, ApplicationError, ApplicationService, Delivery, ExecSession, Expensive,
    HostnameChange, ListedHead, LogFollower, ManifestExport, Mutation, MutationResponse,
    PreviewMutation, PromotionMutation, PublicHostname, Restore, SourceChoice, SyncOutcome,
    WEBHOOK_BODY_LIMIT, WebhookError,
};
