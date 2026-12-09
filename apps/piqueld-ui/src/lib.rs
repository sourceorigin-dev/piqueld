//! The piqueld browser dashboard: applications, environments, deployments,
//! logs, accounts, and observability.

pub mod application;
pub mod auth;
pub mod changes;
pub mod deployments;
pub mod diagnostics;
pub mod editor;
pub mod environments;
pub mod events;
mod form;
pub mod log_output;
pub mod overview;
pub mod secrets;
pub mod state;
pub mod terminal;
pub mod timeline;
pub mod traffic;

#[cfg(target_arch = "wasm32")]
#[expect(
    unreachable_pub,
    reason = "Leptos's #[component] generates public builder methods on each component's props struct"
)]
mod browser;

/// Mounts the dashboard into the current document.
#[cfg(target_arch = "wasm32")]
pub fn mount() {
    browser::mount();
}
