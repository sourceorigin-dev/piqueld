//! Small, transport-independent state helpers for the dashboard.

use piqueld_client::{ApplicationState, Convergence};
use std::{collections::BTreeSet, time::Duration};

/// Maximum number of applications requested per API page.
pub const PAGE_LIMIT: u16 = piqueld_client::MAX_PAGE_SIZE;
/// Maximum number of API pages the dashboard will load for one refresh.
pub const MAX_PAGES: usize = 20;
/// Normal delay between successful background refreshes.
pub const POLL_INTERVAL: Duration = Duration::from_secs(15);
/// Maximum delay after repeated failed background refreshes.
pub const MAX_POLL_INTERVAL: Duration = Duration::from_mins(2);

/// Connection state shown in the dashboard sidebar and system status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionState {
    /// The first request has not completed.
    Loading,
    /// The most recent refresh reached the daemon.
    Reachable,
    /// An update, rollback or restore is running and the daemon is restarting.
    Updating,
    /// The daemon answered, but the requested resource failed.
    Failed,
    /// The browser could not reach the daemon.
    Unreachable,
}

/// Whether the last successful application view is still current.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataState {
    /// No successful refresh has completed.
    Loading,
    /// A successful refresh returned applications.
    Ready,
    /// A successful refresh returned no applications.
    Empty,
    /// The last successful view is being retained after a refresh error.
    Stale,
}

/// A bounded application health label used by the view layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationHealth {
    /// Saved configuration has not been deployed.
    NotDeployed,
    /// Desired and observed state agree.
    Converged,
    /// The application is reachable but not fully healthy yet.
    Degraded,
    /// The runtime reported a failed application.
    Failed,
    /// The daemon has not reported a terminal health category.
    Pending,
    /// The environment is stopped: its services run no replicas.
    Stopped,
}

impl ApplicationHealth {
    /// Converts application status to a UI health category.
    #[must_use]
    pub fn from_server_state(value: ApplicationState) -> Self {
        match value {
            ApplicationState::NotDeployed => Self::NotDeployed,
            ApplicationState::Ready => Self::Converged,
            ApplicationState::Degraded => Self::Degraded,
            ApplicationState::Failed => Self::Failed,
            ApplicationState::Pending
            | ApplicationState::Deploying
            | ApplicationState::Deleting => Self::Pending,
        }
    }

    /// [`Self::Stopped`] when the environment is `stopped`, whatever its
    /// status reports, else this health.
    #[must_use]
    pub const fn unless_stopped(self, stopped: bool) -> Self {
        if stopped { Self::Stopped } else { self }
    }

    /// Rank used to summarize several environments by their least healthy one.
    #[must_use]
    pub const fn severity(self) -> u8 {
        match self {
            Self::Converged => 0,
            Self::Stopped => 1,
            Self::NotDeployed => 2,
            Self::Pending => 3,
            Self::Degraded => 4,
            Self::Failed => 5,
        }
    }

    /// Converts observed service health to a UI health category.
    #[must_use]
    pub fn from_convergence(value: &Convergence) -> Self {
        match value {
            Convergence::Converged => Self::Converged,
            Convergence::Degraded => Self::Degraded,
            Convergence::Failed => Self::Failed,
            Convergence::Updating => Self::Pending,
        }
    }

    /// Returns the accessible label used in status badges.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NotDeployed => "Not deployed",
            Self::Converged => "Converged",
            Self::Degraded => "Degraded",
            Self::Failed => "Failed",
            Self::Pending => "Pending",
            Self::Stopped => "Stopped",
        }
    }
}

/// Cursor state for a bounded paginated refresh.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PaginationState {
    /// Pages accepted so far, bounded by `MAX_PAGES`.
    pages_loaded: usize,
    /// Cursor for the next page; `None` once a cursor repeats or the list ends.
    next_cursor: Option<String>,
    /// Every cursor already followed, to stop on server cursor loops.
    seen_cursors: BTreeSet<String>,
    /// Pagination stopped early (page bound or repeated cursor).
    incomplete: bool,
}

impl PaginationState {
    /// Starts a refresh at the first API page.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the cursor for the next request, if another bounded page is allowed.
    #[must_use]
    pub fn next_cursor(&self) -> Option<&str> {
        (self.pages_loaded < MAX_PAGES)
            .then_some(self.next_cursor.as_deref())
            .flatten()
    }

    /// Records one response page and its opaque continuation cursor.
    pub fn record_page(&mut self, next_cursor: Option<String>) {
        self.pages_loaded = self.pages_loaded.saturating_add(1);
        let has_next = next_cursor.is_some();
        self.next_cursor = next_cursor.filter(|cursor| self.seen_cursors.insert(cursor.clone()));
        if has_next && self.next_cursor.is_none() {
            self.incomplete = true;
        }
        if self.pages_loaded >= MAX_PAGES && self.next_cursor.is_some() {
            self.incomplete = true;
        }
    }

    /// Returns the number of pages accepted by this refresh.
    #[must_use]
    pub const fn pages_loaded(&self) -> usize {
        self.pages_loaded
    }

    /// Returns whether pagination stopped before proving that the list ended.
    #[must_use]
    pub const fn incomplete(&self) -> bool {
        self.incomplete
    }
}

/// Whether background polling is active, hidden, or suspended for an update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PollGate {
    /// Normal background and manual polling.
    Active,
    /// The document is hidden: background polls pause, manual refreshes run.
    Hidden,
    /// All polling is paused (such as during a daemon update); remembers `hidden`
    /// to restore when resumed.
    Paused {
        /// Whether the document is hidden while paused.
        hidden: bool,
    },
}

impl PollGate {
    /// Whether the document is currently hidden.
    const fn is_hidden(self) -> bool {
        matches!(self, Self::Hidden | Self::Paused { hidden: true })
    }

    /// Whether all polling is paused.
    const fn is_paused(self) -> bool {
        matches!(self, Self::Paused { .. })
    }
}

/// Single-flight polling controller with visibility and failure backoff.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PollController {
    /// A refresh request is currently running.
    in_flight: bool,
    /// Visibility and update-pause state.
    gate: PollGate,
    /// A manual refresh was requested and has not started yet.
    manual_pending: bool,
    /// Consecutive failed requests, driving the backoff.
    failures: u8,
    /// Delay before the next background poll.
    delay: Duration,
}

impl Default for PollController {
    fn default() -> Self {
        Self::new()
    }
}

impl PollController {
    /// Creates a controller at the normal successful polling interval.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            in_flight: false,
            gate: PollGate::Active,
            manual_pending: false,
            failures: 0,
            delay: POLL_INTERVAL,
        }
    }

    /// Marks the document visibility used to pause background polling.
    pub const fn set_hidden(&mut self, hidden: bool) {
        self.gate = match self.gate {
            PollGate::Paused { .. } => PollGate::Paused { hidden },
            PollGate::Active | PollGate::Hidden => {
                if hidden {
                    PollGate::Hidden
                } else {
                    PollGate::Active
                }
            }
        };
    }

    /// Pauses or resumes all polling, such as while a daemon update runs.
    pub const fn set_paused(&mut self, paused: bool) {
        let hidden = self.gate.is_hidden();
        if paused {
            self.gate = PollGate::Paused { hidden };
            self.manual_pending = false;
        } else {
            self.gate = if hidden {
                PollGate::Hidden
            } else {
                PollGate::Active
            };
        }
    }

    /// Requests an immediate refresh, including while the page is hidden.
    pub const fn request_manual_refresh(&mut self) {
        if !self.gate.is_paused() {
            self.manual_pending = true;
        }
    }

    /// Attempts to claim the one in-flight request slot.
    pub const fn begin_request(&mut self) -> bool {
        let blocked = match self.gate {
            PollGate::Active => false,
            PollGate::Hidden => !self.manual_pending,
            PollGate::Paused { .. } => true,
        };
        if self.in_flight || blocked {
            return false;
        }
        self.in_flight = true;
        self.manual_pending = false;
        true
    }

    /// Releases the in-flight slot without changing failure backoff, for a
    /// request superseded by a pause.
    pub const fn cancel_in_flight(&mut self) {
        self.in_flight = false;
    }

    /// Marks a successful request and returns to the normal interval.
    pub const fn record_success(&mut self) {
        self.in_flight = false;
        self.failures = 0;
        self.delay = POLL_INTERVAL;
    }

    /// Marks a failed request and exponentially backs off to a fixed bound.
    pub fn record_failure(&mut self) {
        self.in_flight = false;
        self.failures = self.failures.saturating_add(1);
        let multiplier = 1_u32 << self.failures.min(3);
        let seconds = POLL_INTERVAL
            .as_secs()
            .saturating_mul(u64::from(multiplier));
        self.delay = Duration::from_secs(seconds.min(MAX_POLL_INTERVAL.as_secs()));
    }

    /// Returns whether a manual refresh should run after the current request.
    #[must_use]
    pub const fn manual_pending(&self) -> bool {
        self.manual_pending
    }

    /// Returns the delay before the next background attempt.
    #[must_use]
    pub const fn delay(&self) -> Duration {
        self.delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_refresh_queued_during_request_is_consumed_once() {
        let mut controller = PollController::new();
        assert!(controller.begin_request());
        controller.request_manual_refresh();
        assert!(!controller.begin_request());
        controller.record_success();
        assert!(controller.manual_pending());
        assert!(controller.begin_request());
        assert!(!controller.manual_pending());
    }

    #[test]
    fn pagination_stops_after_the_bounded_page_count() {
        let mut pages = PaginationState::new();
        assert_eq!(pages.next_cursor(), None);
        pages.record_page(Some("v1:next".into()));
        assert_eq!(pages.next_cursor(), Some("v1:next"));
        for _ in 1..MAX_PAGES {
            pages.record_page(Some("v1:next".into()));
        }
        assert_eq!(pages.pages_loaded(), MAX_PAGES);
        assert_eq!(pages.next_cursor(), None);
        assert!(pages.incomplete());
    }

    #[test]
    fn pagination_stops_on_a_repeated_cursor_and_marks_the_list_incomplete() {
        let mut pages = PaginationState::new();
        pages.record_page(Some("same".into()));
        assert_eq!(pages.next_cursor(), Some("same"));
        pages.record_page(Some("same".into()));
        assert_eq!(pages.next_cursor(), None);
        assert!(pages.incomplete());
    }

    #[test]
    fn polling_is_single_flight_and_backed_off() {
        let mut poller = PollController::new();
        assert!(poller.begin_request());
        assert!(!poller.begin_request());
        poller.record_failure();
        assert!(poller.begin_request());
        assert_eq!(poller.delay(), Duration::from_secs(30));
        poller.record_failure();
        poller.record_failure();
        poller.record_failure();
        assert_eq!(poller.delay(), MAX_POLL_INTERVAL);
        poller.record_success();
        assert_eq!(poller.delay(), POLL_INTERVAL);
    }

    #[test]
    fn hidden_pages_pause_background_work_but_allow_manual_refresh() {
        let mut poller = PollController::new();
        poller.set_hidden(true);
        assert!(!poller.begin_request());
        poller.request_manual_refresh();
        assert!(poller.begin_request());
        poller.record_success();
        poller.set_hidden(false);
        assert!(poller.begin_request());
    }

    #[test]
    fn paused_poller_blocks_requests_and_cancellation_preserves_delay() {
        let mut poller = PollController::new();
        assert!(poller.begin_request());
        poller.set_paused(true);
        poller.cancel_in_flight();
        assert_eq!(poller.delay(), POLL_INTERVAL);
        poller.request_manual_refresh();
        assert!(!poller.begin_request());
        poller.set_paused(false);
        assert!(poller.begin_request());
    }
}
