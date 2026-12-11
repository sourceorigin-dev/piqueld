//! Per-peer admission limits for unauthenticated auth starts (ceremonies and
//! devices, and a separate table for OAuth token exchanges). Each peer bucket
//! has its own fixed window, and the table itself is capped at [`MAX_PEERS`] so
//! internet traffic cannot grow it unboundedly.
use super::{AuthError, Result};
use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};

/// Length of each fixed admission window.
const WINDOW: Duration = Duration::from_mins(1);
/// Starts admitted per peer bucket within one window.
const PER_PEER: u32 = 30;
/// Most live peer buckets kept in one throttle table at once.
const MAX_PEERS: usize = 4_096;

/// Start count for one peer bucket since `started`.
struct Window {
    /// When the window opened.
    started: Instant,
    /// How many starts the peer made in this window.
    count: u32,
}
impl Window {
    /// Opens a window at `now` with no starts counted.
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            count: 0,
        }
    }
}

/// Fixed-window counters keyed by peer bucket.
#[derive(Default)]
pub(super) struct Throttle {
    /// Each peer's window; `None` is the Unix socket.
    peers: HashMap<Option<IpAddr>, Window>,
}
impl Throttle {
    /// Counts one start for `peer`, failing with [`AuthError::Busy`] once its
    /// window is full or the table is at [`MAX_PEERS`]. Expired windows are
    /// dropped on every call.
    ///
    /// Unix sockets share the `None` bucket. Never trust caller-supplied
    /// forwarding headers.
    pub(super) fn admit(&mut self, peer: Option<IpAddr>, now: Instant) -> Result<()> {
        self.peers
            .retain(|_, window| now.duration_since(window.started) < WINDOW);
        let key = peer.map(bucket);
        if !self.peers.contains_key(&key) && self.peers.len() >= MAX_PEERS {
            return Err(AuthError::Busy);
        }
        let window = self.peers.entry(key).or_insert_with(|| Window::new(now));
        if window.count >= PER_PEER {
            return Err(AuthError::Busy);
        }
        window.count += 1;
        Ok(())
    }
}

/// Groups IPv6 peers by /64, the smallest prefix normally assigned to one
/// client, so rotating addresses within it cannot multiply the allowance or
/// look like a new network.
pub(crate) fn bucket(peer: IpAddr) -> IpAddr {
    match peer {
        IpAddr::V4(_) => peer,
        IpAddr::V6(address) => address.to_ipv4_mapped().map_or_else(
            || IpAddr::V6((address.to_bits() & !u128::from(u64::MAX)).into()),
            IpAddr::V4,
        ),
    }
}

#[cfg(test)]
mod tests;
