//! The gateway's health, as its latest pass and the changes since left it.

use piqueld_core::api::IngressStatus;
use std::ops::{Deref, DerefMut};

/// The gateway's status, with what the pass it comes from found. Both change
/// under one lock, so a copy never mixes two passes.
#[derive(Clone, Default)]
pub struct GatewayHealth {
    /// What the API reports.
    pub(crate) status: IngressStatus,
    /// What the latest pass found, `None` before the first.
    pub(super) pass: Option<Pass>,
}

/// What a gateway pass found that its status tells only in words.
#[derive(Clone, Copy)]
pub(super) struct Pass {
    /// It applied the gateway and every application's network.
    pub(super) applied: bool,
    /// `cloudflared` is starting: Docker says so, or the tunnel was selected
    /// since and the next pass starts it.
    pub(super) tunnel_starting: bool,
}

impl GatewayHealth {
    /// Whether a gateway pass has finished since the daemon started, so the
    /// status reflects an observed gateway rather than the initial guess.
    pub(crate) const fn reconciled(&self) -> bool {
        self.pass.is_some()
    }

    /// Whether the tunnel is disconnected because it is still starting.
    pub(crate) fn tunnel_starting(&self) -> bool {
        self.pass.is_some_and(|pass| pass.tunnel_starting)
    }

    /// Whether only a tunnel that is still starting keeps ingress unhealthy.
    pub(crate) fn awaits_tunnel(&self) -> bool {
        self.pass
            .is_some_and(|pass| pass.applied && pass.tunnel_starting)
    }
}

impl From<IngressStatus> for GatewayHealth {
    /// `status` before the first gateway pass.
    fn from(status: IngressStatus) -> Self {
        Self { status, pass: None }
    }
}

impl Deref for GatewayHealth {
    type Target = IngressStatus;

    fn deref(&self) -> &IngressStatus {
        &self.status
    }
}

impl DerefMut for GatewayHealth {
    fn deref_mut(&mut self) -> &mut IngressStatus {
        &mut self.status
    }
}
