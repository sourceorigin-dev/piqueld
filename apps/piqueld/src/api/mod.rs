//! Shared daemon API and its transport adapters.

pub mod http;
mod service;

pub use service::{
    Actor, AddressSources, ApplicationError, ApplicationService, Delivery, ExecSession, Expensive,
    ListedHead, LogFollower, ManifestExport, Mutation, MutationResponse, PreviewMutation,
    PromotionMutation, Restore, SourceChoice, SyncOutcome, WEBHOOK_BODY_LIMIT, WebhookError,
};
