//! Check the release channel, update piqueld, roll back or restore a backup,
//! and follow the run through the daemon restart in one dashboard dialog,
//! which also follows a restart that applies a change made in the dashboard.

use super::format::{now_ms, timestamp};
use super::ui::{Icon, Modal, Tone, confirm, when};
use super::{Alive, ClientErrorExt, DashboardSignals, access::can, dashboard_context};
use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::access::{GlobalPermission, Permission};
use piqueld_client::system::{
    DatabaseBackup, InstallMethod, InstalledBuild, UPDATES_CHANNEL, UpdateAction, UpdateRun,
    UpdateRunPhase, UpdateRunState, UpdateStatus,
};
use piqueld_client::version::Channel;
use piqueld_client::{Client, ClientError};
use std::cmp::Ordering;

/// Sidebar button that opens the updates dialog. It reads "Update available"
/// with the channel's newer build when there is one, else "Check for
/// updates" with the running build, and is hidden while an update runs or
/// before the update status loads.
#[component]
pub(super) fn UpdateLink() -> impl IntoView {
    let signals = dashboard_context().signals;
    move || {
        if signals.updating.get() {
            return None;
        }
        signals.updates.get().map(|status| {
            let (newer, icon, title, version) = match status.latest.filter(|_| status.available) {
                Some(latest) => (
                    true,
                    Icon::Download,
                    "Update available",
                    latest.version.number,
                ),
                None => (
                    false,
                    Icon::Refresh,
                    "Check for updates",
                    status.current.number,
                ),
            };
            view! {
                <button
                    type="button"
                    class="update-link"
                    class:update-link-quiet={!newer}
                    aria-haspopup="dialog"
                    on:click={move |_| signals.updates_open.set(true)}
                >
                    {icon.view()}
                    <span>{title} <small>{version}</small></span>
                </button>
            }
        })
    }
}

/// Time between reads of the status while an update or rollback runs, and
/// between probes while piqueld restarts to apply a change, the first one
/// included.
const RUN_POLL_MS: u32 = 1_000;
/// How long a status read can hold up the next progress check.
const STATUS_TIMEOUT_MS: u32 = 5_000;
/// Pause after a run succeeds before reloading into the new dashboard
/// bundle, and after piqueld is back from a restart before the dialog closes.
const RELOAD_DELAY_MS: u32 = 900;
/// How many steps the progress view shows.
const STEPS: usize = 3;
/// How long piqueld may stay silent during a run before the dialog says so.
const STALLED_MS: i64 = 120_000;

/// What the dashboard shows of the updater's run, beside the status in
/// `updates`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum UpdateView {
    /// No run is followed.
    #[default]
    Idle,
    /// A run is in progress and dashboard polling pauses.
    Following(Progress),
    /// The run finished or piqueld signed the browser out: the dialog shows
    /// this headline until the page reloads.
    Reloading(String),
    /// The followed run failed: the dialog shows it until dismissed.
    Failed(UpdateRun),
    /// piqueld restarts to apply a change made in the dashboard, and
    /// dashboard polling pauses until it answers again.
    Restarting(Restart),
    /// The daemon cannot report the result to this browser.
    Unavailable {
        /// Why the dashboard stopped following the run.
        title: &'static str,
        /// How to check the result.
        detail: &'static str,
    },
}

impl UpdateView {
    /// Whether a run is in progress or the page is about to reload, which
    /// pauses the dashboard's polling and hides its connection alarms.
    pub(super) const fn active(&self) -> bool {
        matches!(
            self,
            Self::Following(_) | Self::Restarting(_) | Self::Reloading(_)
        )
    }

    /// What the progress view shows of a run or restart in progress.
    fn shown(&self) -> Option<Shown> {
        match self {
            Self::Following(progress) => Some(progress.shown()),
            Self::Restarting(restart) => Some(restart.shown()),
            Self::Idle | Self::Reloading(_) | Self::Failed(_) | Self::Unavailable { .. } => None,
        }
    }
}

/// A restart piqueld began to apply a change, as the dashboard last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Restart {
    /// When the change was saved, in ms since the epoch.
    started_at_ms: i64,
    /// When the browser last probed piqueld, in ms since the epoch.
    now: i64,
    /// Whether piqueld answers.
    link: Link,
}

impl Restart {
    /// The restart after a probe at `now` that piqueld answered, or not.
    /// piqueld stops accepting connections as it answers the save, and the
    /// first probe waits [`RUN_POLL_MS`], so any answer comes from the
    /// restarted piqueld.
    const fn read(mut self, now: i64, answered: bool) -> Self {
        self.now = now;
        self.link = match (self.link, answered) {
            (_, true) => Link::Back,
            (Link::Down { since }, false) => Link::Down { since },
            (Link::Up | Link::Back, false) => Link::Down { since: now },
        };
        self
    }

    /// Whether piqueld answers again after the restart.
    fn finished(&self) -> bool {
        self.link == Link::Back
    }

    /// What the progress view shows of it.
    fn shown(&self) -> Shown {
        let stalled = self.link.stalled(self.now);
        let (index, detail) = match self.link {
            Link::Up => (1, "Restarting piqueld to apply the change…"),
            Link::Down { .. } if stalled => (
                1,
                "piqueld hasn't come back for over two minutes. Check its logs on the host, such as journalctl -u piqueld.",
            ),
            Link::Down { .. } => (1, "Waiting for piqueld to start again…"),
            Link::Back => (2, "piqueld is back. Reconnecting…"),
        };
        Shown {
            tone: if stalled { Tone::Bad } else { Tone::Info },
            title: "Applying the change".to_owned(),
            elapsed: format_elapsed(self.now.saturating_sub(self.started_at_ms)),
            steps: ["Save", "Restart", "Reconnect"],
            index,
            detail,
        }
    }
}

/// A followed run, as the dashboard last saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Progress {
    /// The run, as last read.
    run: UpdateRun,
    /// When the browser last read the status, in ms since the epoch.
    now: i64,
    /// Whether piqueld answers.
    link: Link,
}

/// Whether piqueld answers while a run restarts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// piqueld has answered every read so far.
    Up,
    /// piqueld stopped answering at `since`, in ms since the epoch.
    Down {
        /// When it first didn't answer.
        since: i64,
    },
    /// piqueld answers again after a restart.
    Back,
}

impl Link {
    /// Whether piqueld has been silent for [`STALLED_MS`] at `now`.
    const fn stalled(self, now: i64) -> bool {
        matches!(self, Self::Down { since } if now.saturating_sub(since) >= STALLED_MS)
    }
}

impl Progress {
    /// The progress after a read at `now`: `run` when piqueld answered with
    /// it, `None` when it didn't answer. A read during download or restore
    /// doesn't confirm the new daemon has started.
    fn read(mut self, now: i64, run: Option<UpdateRun>) -> Self {
        self.now = now;
        if let Some(run) = run {
            let restarting = |run: &UpdateRun| {
                run.phase.as_deref().and_then(UpdateRunPhase::parse)
                    == Some(UpdateRunPhase::Restarting)
            };
            self.link = if self.link != Link::Up && restarting(&self.run) && restarting(&run) {
                Link::Back
            } else {
                Link::Up
            };
            self.run = run;
        } else if !matches!(self.link, Link::Down { .. }) {
            self.link = Link::Down { since: now };
        }
        self
    }

    /// What the progress view shows of it.
    fn shown(&self) -> Shown {
        let run = &self.run;
        let phase = run.phase.as_deref().and_then(UpdateRunPhase::parse);
        let stalled = self.link.stalled(self.now);
        let (steps, index, detail) = run_progress(run, phase, self.link);
        Shown {
            tone: if stalled && phase == Some(UpdateRunPhase::Restoring) {
                Tone::Warn
            } else if stalled {
                Tone::Bad
            } else if phase == Some(UpdateRunPhase::RollingBack) {
                Tone::Warn
            } else {
                Tone::Info
            },
            title: in_progress_title(run),
            elapsed: format_elapsed(self.now.saturating_sub(run.started_at_ms)),
            steps,
            index,
            detail: if stalled && phase == Some(UpdateRunPhase::Restoring) {
                "piqueld stays offline while restoring the backup. Check progress with journalctl -u piqueld-update on the host."
            } else if stalled {
                "piqueld hasn't answered for over two minutes. See journalctl -u piqueld-update on the host."
            } else {
                detail
            },
        }
    }
}

/// What the progress view shows of a followed run.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    /// The dialog's tone: bad once piqueld stalls, warn while rolling back.
    tone: Tone,
    /// The headline, such as `Updating to 1.2.0`.
    title: String,
    /// Time since the run started, such as `1m 05s`.
    elapsed: String,
    /// The step labels.
    steps: [&'static str; STEPS],
    /// The active step's index.
    index: usize,
    /// What is happening now.
    detail: &'static str,
}

impl DashboardSignals {
    /// Reads update status on dashboard refresh and when opening the dialog.
    /// Returns the reason the dialog could not load its first status.
    fn load_updates(self) -> ReadSignal<Option<String>> {
        let system = can(Permission::Global(GlobalPermission::SystemRead));
        let (error, set_error) = signal(None);
        Effect::new(move |_| {
            self.system.track();
            let opened = self.updates_open.get();
            if !system.get() {
                set_error.set(Some(
                    "Reading update status requires system:read permission.".to_owned(),
                ));
                return;
            }
            if self.updating.get_untracked() {
                return;
            }
            let current = Alive::new();
            spawn_local(async move {
                let result = Client::browser().update_status().await;
                if !current.get() || self.updating.get_untracked() {
                    return;
                }
                match result {
                    Ok(status) => {
                        set_error.set(None);
                        self.store_updates(Some(status));
                    }
                    Err(failure) if opened => set_error.set(Some(failure.user_message())),
                    Err(_) => {}
                }
            });
        });
        error
    }

    /// Stores `status` as the update status, notifying its readers only when
    /// it changed.
    fn store_updates(self, status: Option<UpdateStatus>) {
        self.updates.try_maybe_update(|current| {
            let changed = *current != status;
            if changed {
                *current = status;
            }
            (changed, ())
        });
    }

    /// Follows the restart piqueld began to apply a change, unless an update
    /// run already holds the dialog: pauses dashboard polling and shows the
    /// restart's progress in the updates dialog, probing `/health` every
    /// [`RUN_POLL_MS`]. Once piqueld answers again, it shows the Reconnect
    /// step, then closes the dialog, resumes polling and calls `back`. Stops
    /// when anything else replaces the view.
    pub(super) fn follow_restart(self, back: impl FnOnce() + 'static) {
        if self.updating.try_get_untracked() != Some(false) {
            return;
        }
        let now = now_ms();
        let mut restart = Restart {
            started_at_ms: now,
            now,
            link: Link::Up,
        };
        self.update.set(UpdateView::Restarting(restart));
        self.updates_open.set(true);
        spawn_local(async move {
            while !restart.finished() {
                TimeoutFuture::new(RUN_POLL_MS).await;
                let answered = super::probe("/health").await.is_some();
                restart = restart.read(now_ms(), answered);
                if !self.still_restarting(UpdateView::Restarting(restart)) {
                    return;
                }
            }
            TimeoutFuture::new(RELOAD_DELAY_MS).await;
            if self.still_restarting(UpdateView::Idle) {
                self.updates_open.set(false);
                back();
            }
        });
    }

    /// Replaces the restart being followed with `view`; `false` once the
    /// dashboard is gone or something else replaced the restart.
    fn still_restarting(self, view: UpdateView) -> bool {
        self.update
            .try_update(|current| {
                let following = matches!(current, UpdateView::Restarting(_));
                if following {
                    *current = view;
                }
                following
            })
            .unwrap_or(false)
    }

    /// Reads the update status every [`RUN_POLL_MS`] until the followed run
    /// finishes, then reloads the page if it succeeded, or if piqueld signed the
    /// browser out, as restoring a backup can.
    async fn follow(self, alive: Alive, mut progress: Progress) {
        while alive.get() {
            TimeoutFuture::new(RUN_POLL_MS).await;
            if !alive.get() {
                return;
            }
            let client = Client::browser();
            let read = std::pin::pin!(client.update_status());
            let timeout = TimeoutFuture::new(STATUS_TIMEOUT_MS);
            let view = match select(read, timeout).await {
                Either::Left((Ok(status), _)) => {
                    let view = match status.run.clone() {
                        Some(run)
                            if run.state == UpdateRunState::Requested
                                && now_ms().saturating_sub(run.started_at_ms) >= STALLED_MS =>
                        {
                            UpdateView::Unavailable {
                                title: "The updater hasn't started",
                                detail: "The request has been waiting for over two minutes. Check journalctl -u piqueld-update on the host.",
                            }
                        }
                        Some(run) if run.in_progress() => {
                            progress = progress.read(now_ms(), Some(run));
                            UpdateView::Following(progress.clone())
                        }
                        Some(run) if run.state == UpdateRunState::Succeeded => {
                            UpdateView::Reloading(completion_title(&status))
                        }
                        Some(run) if run.state == UpdateRunState::Failed => UpdateView::Failed(run),
                        _ => UpdateView::Idle,
                    };
                    self.store_updates(Some(status));
                    view
                }
                Either::Left((Err(error), _)) if error.is_not_found() => {
                    self.store_updates(None);
                    UpdateView::Unavailable {
                        title: "piqueld restarted on an older build",
                        detail: "This version cannot report update status. Reload the page to load its dashboard.",
                    }
                }
                Either::Left((Err(ClientError::Api { status, .. }), _))
                    if status.as_u16() == 403 =>
                {
                    self.store_updates(None);
                    UpdateView::Unavailable {
                        title: "Can't read update progress",
                        detail: "The update may still be running. Ask someone with system:read permission to check the result before you reload.",
                    }
                }
                Either::Left((Err(error), _)) if error.unauthorized() => {
                    UpdateView::Reloading("piqueld is back; sign in again".to_owned())
                }
                Either::Left((Err(_), _)) | Either::Right(_) => {
                    progress = progress.read(now_ms(), None);
                    UpdateView::Following(progress.clone())
                }
            };
            let following = matches!(view, UpdateView::Following(_));
            let reload = matches!(view, UpdateView::Reloading(_));
            self.update.try_set(view);
            if reload {
                TimeoutFuture::new(RELOAD_DELAY_MS).await;
                if alive.get() {
                    super::reload();
                }
            }
            if !following {
                return;
            }
        }
    }
}

/// Follows any update, rollback or restore in progress from
/// `DashboardLayout`, across route navigation, until it finishes. Reads that
/// fail while the daemon restarts mark it down rather than failing; once the
/// run succeeds, the page reloads into the new dashboard bundle.
pub(super) fn follow_updates() {
    let signals = dashboard_context().signals;
    let alive = Alive::new();
    let running = Memo::new(move |_| {
        signals
            .updates
            .with(|status| status.as_ref().and_then(UpdateStatus::running).cloned())
    });
    Effect::new(move |_| {
        let Some(run) = running.get() else {
            return;
        };
        if signals.updating.get_untracked() {
            return;
        }
        let progress = Progress {
            run,
            now: now_ms(),
            link: Link::Up,
        };
        signals.update.set(UpdateView::Following(progress.clone()));
        signals.updates_open.set(true);
        spawn_local(signals.follow(alive.clone(), progress));
    });
}

/// One dialog for choosing a build and following the run, including runs
/// detected while another dashboard page is open.
#[component]
pub(super) fn UpdatesDialog() -> impl IntoView {
    let signals = dashboard_context().signals;
    let panel = Panel {
        updates: signals.updates,
        read_error: signals.load_updates(),
        pending: RwSignal::new(None),
        error: RwSignal::new(None),
    };
    let shown = Memo::new(move |_| signals.update.with(UpdateView::shown));
    let settled = Memo::new(move |_| {
        signals.update.with(|view| match view {
            UpdateView::Following(_) | UpdateView::Restarting(_) => None,
            view => Some(view.clone()),
        })
    });
    let title = Signal::derive(move || {
        if signals
            .update
            .with(|view| matches!(view, UpdateView::Restarting(_)))
        {
            "Restarting piqueld"
        } else {
            "piqueld updates"
        }
    });
    let busy = Signal::derive(move || signals.updating.get() || panel.pending.get().is_some());
    super::management::HistoryGuard::during_update(busy);
    let expired = super::auth::expired();
    Effect::new(move |_| {
        if expired.get() && !signals.updating.get() {
            signals.updates_open.set(false);
        }
    });
    view! {
        <Modal
            title={title}
            opened={signals.updates_open}
            wide=true
            busy={busy}
            on_close={Callback::new(move |()| {
                signals.update.set(UpdateView::Idle);
                panel.error.set(None);
            })}
        >
            {move || match settled.get() {
                None => in_progress(shown),
                Some(UpdateView::Idle | UpdateView::Following(_) | UpdateView::Restarting(_)) => signals.updates_open.get().then(|| panel.options()).into_any(),
                Some(UpdateView::Reloading(title)) => Tone::Ok.update_outcome(
                    title,
                    "Reloading the dashboard…",
                    reload_button("Reload now"),
                ),
                Some(UpdateView::Failed(run)) => Tone::Bad.update_outcome(
                    format!("{} failed", headline(&run)),
                    run.message.unwrap_or_else(|| "See journalctl -u piqueld-update for details.".to_owned()),
                    view! {
                        <button
                            type="button"
                            class="btn"
                            on:click={move |_| signals.update.set(UpdateView::Idle)}
                        >
                            {Icon::ArrowLeft.view()}
                            "Back to updates"
                        </button>
                    },
                ),
                Some(UpdateView::Unavailable { title, detail }) => Tone::Info.update_outcome(
                    title,
                    detail,
                    reload_button("Reload page"),
                ),
            }}
        </Modal>
    }
}

impl Tone {
    /// A finished run's result and the action to take next.
    fn update_outcome(
        self,
        title: impl IntoView,
        detail: impl IntoView,
        action: impl IntoView,
    ) -> AnyView {
        view! {
            <section class="update-flow" data-tone={self.attr()}>
                <div role={if self == Tone::Bad { "alert" } else { "status" }}>
                    <h3>{title}</h3>
                    <p class="update-detail">{detail}</p>
                </div>
                <div>{action}</div>
            </section>
        }
        .into_any()
    }
}

/// Button reading `label` that reloads the page.
fn reload_button(label: &'static str) -> impl IntoView {
    view! {
        <button type="button" class="btn btn-sm" on:click={move |_| super::reload()}>
            {Icon::Refresh.view()}
            {label}
        </button>
    }
}

/// Progress shown while a run is in progress, with elapsed time, stepped
/// progress, and a cue not to reload. Its text and step states follow
/// `shown`.
fn in_progress(shown: Memo<Option<Shown>>) -> AnyView {
    let text = move |read: fn(&Shown) -> String| {
        move || shown.with(|shown| shown.as_ref().map_or_default(read))
    };
    let steps = (0..STEPS)
        .map(|index| {
            let label = move || {
                shown.with(|shown| {
                    shown
                        .as_ref()
                        .and_then(|shown| shown.steps.get(index).copied())
                        .unwrap_or_default()
                })
            };
            let position = move || {
                shown.with(|shown| {
                    shown
                        .as_ref()
                        .map_or(Ordering::Greater, |shown| index.cmp(&shown.index))
                })
            };
            let state = move || match position() {
                Ordering::Less => "done",
                Ordering::Equal => "active",
                Ordering::Greater => "pending",
            };
            view! {
                <li
                    class="update-step"
                    data-state={state}
                    aria-current={move || position().is_eq().then_some("step")}
                >
                    <span class="update-step-bar" aria-hidden="true">
                        {move || if position().is_lt() { "✓".into() } else { (index + 1).to_string() }}
                    </span>
                    <span>{label}</span>
                </li>
            }
        })
        .collect_view();
    let tone = move || shown.with(|shown| shown.as_ref().map_or(Tone::Info, |shown| shown.tone));
    view! {
        <section class="update-flow" data-tone={move || tone().attr()}>
            <div class="update-heading">
                <h3>{text(|shown| shown.title.clone())}</h3>
                <span class="update-elapsed" role="timer">
                    {text(|shown| shown.elapsed.clone())}
                </span>
            </div>
            <ol class="update-steps" aria-label="Progress">{steps}</ol>
            <div>
                <p role={move || if tone() == Tone::Bad { "alert" } else { "status" }}>
                    {text(|shown| shown.detail.to_owned())}
                </p>
                <p class="update-detail">
                    "Keep this page open. The dashboard continues automatically when piqueld is ready."
                </p>
            </div>
        </section>
    }
    .into_any()
}

/// Step labels, the active step's index and the detail for a run in
/// progress. A restore stops the daemon before copying the backup, so
/// losing the connection during that step doesn't mean it finished.
fn run_progress(
    run: &UpdateRun,
    phase: Option<UpdateRunPhase>,
    link: Link,
) -> ([&'static str; STEPS], usize, &'static str) {
    let action = UpdateAction::parse(&run.action);
    let steps = match action {
        Some(UpdateAction::Rollback) => ["Prepare", "Restart", "Reconnect"],
        Some(UpdateAction::Restore) => ["Restore backup", "Restart", "Reconnect"],
        Some(UpdateAction::Update) | None => ["Download", "Back up and restart", "Reconnect"],
    };
    let (index, detail) = match (link, phase, action) {
        (_, Some(UpdateRunPhase::RollingBack), _) => (
            2,
            "The new build didn't start — going back to the previous one…",
        ),
        (_, Some(UpdateRunPhase::Restoring), _) => {
            (0, "Restoring the pre-migration database backup…")
        }
        (Link::Down { .. }, phase, _) => (
            usize::from(phase == Some(UpdateRunPhase::Restarting)),
            "Waiting for piqueld to reconnect. Showing the last reported step…",
        ),
        (Link::Up | Link::Back, Some(UpdateRunPhase::Downloading), _) => {
            (0, "Downloading and verifying the new build…")
        }
        (Link::Back, Some(UpdateRunPhase::Restarting), _) => {
            (2, "piqueld is back; the updater is checking its health…")
        }
        (Link::Up, Some(UpdateRunPhase::Restarting), Some(UpdateAction::Rollback)) => {
            (1, "Switching to the previous build and restarting piqueld…")
        }
        (Link::Up, Some(UpdateRunPhase::Restarting), Some(UpdateAction::Restore)) => {
            (1, "Restarting piqueld on the restored database…")
        }
        (Link::Up, Some(UpdateRunPhase::Restarting), _) => (
            1,
            "Backing up the database, migrating if needed, and restarting piqueld…",
        ),
        (Link::Up | Link::Back, None, _) => (0, "Starting the updater…"),
    };
    let mut steps = steps;
    if phase == Some(UpdateRunPhase::RollingBack) {
        steps[2] = "Roll back";
    }
    (steps, index, detail)
}

/// Headline for a run in progress.
fn in_progress_title(run: &UpdateRun) -> String {
    let target = run
        .version
        .as_deref()
        .map(|version| InstalledBuild::from(version).describe());
    match (UpdateAction::parse(&run.action), &run.backup, target) {
        (Some(UpdateAction::Restore), Some(backup), _) => format!("Restoring backup {backup}"),
        (Some(UpdateAction::Restore), None, _) => "Restoring a database backup".to_owned(),
        (Some(UpdateAction::Rollback), _, Some(build)) => format!("Rolling back to {build}"),
        (Some(UpdateAction::Rollback), _, None) => "Rolling back piqueld".to_owned(),
        (Some(UpdateAction::Update) | None, _, Some(build)) => format!("Updating to {build}"),
        (Some(UpdateAction::Update) | None, _, None) => "Updating piqueld".to_owned(),
    }
}

/// Headline shown briefly once a followed run succeeds.
fn completion_title(status: &UpdateStatus) -> String {
    let version = &status.current.number;
    match status
        .run
        .as_ref()
        .and_then(|run| UpdateAction::parse(&run.action))
    {
        Some(UpdateAction::Rollback) => format!("Rolled back to piqueld {version}"),
        Some(UpdateAction::Restore) => format!("Backup restored — running piqueld {version}"),
        Some(UpdateAction::Update) | None => format!("Updated to piqueld {version}"),
    }
}

/// The run's subject, capitalized, such as `Update to 1.2.0`.
fn headline(run: &UpdateRun) -> String {
    let mut subject = run.subject();
    if let Some(first) = subject.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    subject
}

/// Formats elapsed milliseconds as `12s` or `1m 05s`.
fn format_elapsed(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1_000;
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}

/// A request of the panel's that returns the update status.
type StatusRequest = std::pin::Pin<Box<dyn Future<Output = Result<UpdateStatus, ClientError>>>>;

/// The panel's state: the shared status, and the request it is making.
#[derive(Clone, Copy)]
struct Panel {
    /// The dashboard's update status, which every view of it shares.
    updates: RwSignal<Option<UpdateStatus>>,
    /// Why the first status read failed, until a status arrives.
    read_error: ReadSignal<Option<String>>,
    /// The action waiting for the daemon, shown as the dialog's headline.
    pending: RwSignal<Option<&'static str>>,
    /// Why the last request failed.
    error: RwSignal<Option<String>>,
}

impl Panel {
    /// Shows `action` while waiting for `request`, then the status it
    /// returns or why it failed. On failure it shows the last
    /// status again, which resets the channel picker to the channel the
    /// daemon follows.
    fn send(self, action: &'static str, request: StatusRequest) {
        self.pending.set(Some(action));
        self.error.set(None);
        spawn_local(async move {
            match request.await {
                Ok(status) => {
                    self.updates.try_set(Some(status));
                }
                Err(failure) => {
                    self.error.try_set(Some(failure.user_message()));
                    self.updates.try_update(|_| {});
                }
            }
            self.pending.try_set(None);
        });
    }

    /// What the Restore dialog asks about `backup`, naming the build it goes
    /// back to when that isn't the current one.
    fn restore_message(self, backup: &DatabaseBackup) -> String {
        let starts = match self.updates.get_untracked() {
            Some(status) if status.restores_to(&backup.name) != status.current.number => {
                format!(
                    "piqueld goes back to {} on it",
                    InstalledBuild::from(status.restores_to(&backup.name).as_str()).describe()
                )
            }
            _ => "piqueld restarts on it".to_owned(),
        };
        format!(
            "Restore the backup taken on {}? Every change since is discarded, and {starts}. The state it replaces is kept in the data directory.",
            timestamp(backup.created_at_ms)
        )
    }

    /// What the rows may do, for a caller who may `operate` this host and
    /// `manage` its settings. Choosing a channel sets it, then checks it
    /// when the caller may `operate`, or else reads the status.
    fn controls(self, status: &UpdateStatus, operate: bool, manage: bool) -> Controls {
        let choose = Callback::new(move |value: String| {
            if let Some(channel) = Channel::parse(&value) {
                self.send(
                    "Changing channel…",
                    Box::pin(async move {
                        let client = Client::browser();
                        client
                            .put_setting(UPDATES_CHANNEL, channel.as_str().into())
                            .await?;
                        if operate {
                            client.check_for_updates().await
                        } else {
                            client.update_status().await
                        }
                    }),
                );
            }
        });
        let install = Callback::new(move |()| {
            let target = self
                .updates
                .get_untracked()
                .and_then(|status| status.latest)
                .map_or_else(String::new, |latest| latest.version.number);
            let message = format!(
                "Update piqueld to {target}? It restarts on it, and goes back to this version if it doesn't start."
            );
            confirm("Update piqueld", message, move || {
                self.send(
                    "Starting update…",
                    Box::pin(async { Client::browser().apply_update().await }),
                );
            });
        });
        let roll_back = Callback::new(move |()| {
            let Some(status) = self.updates.get_untracked() else {
                return;
            };
            let target =
                InstalledBuild::from(status.previous.as_deref().unwrap_or_default()).describe();
            let restores = status.rollback_restores.as_ref().and_then(|name| {
                let backup = status.backups.iter().find(|backup| &backup.name == name)?;
                Some((name.clone(), backup.created_at_ms))
            });
            match restores {
                Some((backup, taken)) => {
                    let message = format!(
                        "Go back to {target}? piqueld {} updated the database, which {target} can't read, so this restores the backup taken on {}, before that update, and discards every change since. The state it replaces is kept in the data directory.",
                        status.current.number,
                        timestamp(taken)
                    );
                    confirm("Restore and roll back", message, move || {
                        self.send(
                            "Starting restore…",
                            Box::pin(
                                async move { Client::browser().restore_backup(&backup).await },
                            ),
                        );
                    });
                }
                None => confirm(
                    "Roll back piqueld",
                    format!("Go back to {target}? It restarts on it."),
                    move || {
                        self.send(
                            "Starting rollback…",
                            Box::pin(async { Client::browser().rollback_update().await }),
                        );
                    },
                ),
            }
        });
        let restore = Callback::new(move |backup: DatabaseBackup| {
            confirm("Restore backup", self.restore_message(&backup), move || {
                self.send(
                    "Starting restore…",
                    Box::pin(async move { Client::browser().restore_backup(&backup.name).await }),
                );
            });
        });
        Controls {
            editable: manage,
            act: operate && status.install == InstallMethod::Script,
            busy: Signal::derive(move || self.pending.get().is_some()),
            choose,
            install,
            roll_back,
            restore,
        }
    }
}

/// What the panel's rows may do: choose the channel, and update or roll
/// back, each only when the caller may and the host can.
#[derive(Clone, Copy)]
struct Controls {
    /// Whether the channel picker shows: `settings:manage`.
    editable: bool,
    /// Whether the update and rollback buttons show: a host the install
    /// script set up, and `system:operate`.
    act: bool,
    /// Whether a request is waiting, which disables the controls.
    busy: Signal<bool>,
    /// Follows the channel picked.
    choose: Callback<String>,
    /// Installs the newest build, once confirmed.
    install: Callback<()>,
    /// Goes back to the previous build, once confirmed, restoring the backup
    /// the running build took when it updated the database.
    roll_back: Callback<()>,
    /// Restores a backup of the database, once confirmed.
    restore: Callback<DatabaseBackup>,
}

impl Panel {
    /// The release check and build controls before a run starts.
    fn options(self) -> AnyView {
        let operate = can(Permission::Global(GlobalPermission::SystemOperate));
        let manage = can(Permission::Global(GlobalPermission::SettingsManage));
        let check = move |_| {
            self.send(
                "Checking for updates…",
                Box::pin(async { Client::browser().check_for_updates().await }),
            );
        };
        view! {
            <section class="update-flow">
                <div class="update-heading">
                    <h3 aria-live="polite">
                        {move || self.pending.get().unwrap_or_else(|| self.updates.with(|status| match status {
                            Some(status) if status.available => "Update available",
                            Some(status) if status.error.is_some() => "Update check failed",
                            Some(status) if status.latest.is_some() => "Up to date",
                            _ => "Check for updates",
                        }))}
                    </h3>
                    <Show when={move || operate.get()}>
                        <button
                            type="button"
                            class="btn"
                            disabled={move || self.pending.get().is_some()}
                            on:click={check}
                        >
                            {Icon::Refresh.view()}
                            "Check now"
                        </button>
                    </Show>
                </div>
                {move || self.error.get().map(|message| Tone::Bad.notice(message))}
                {move || self.updates.get().map_or_else(
                    || self.read_error.get().map_or_else(
                        || view! { <p role="status">"Waiting for update status…"</p> }.into_any(),
                        |message| Tone::Bad.notice(message),
                    ),
                    |status| self.controls(&status, operate.get(), manage.get()).rows(&status),
                )}
            </section>
        }
        .into_any()
    }
}

impl Controls {
    /// The panel's rows for `status`, and how to update when no button
    /// here installs the update: the caller can't, or the daemon won't, as
    /// its version number isn't newer.
    fn rows(self, status: &UpdateStatus) -> AnyView {
        let commit = status
            .current
            .short_commit()
            .map(|commit| format!("commit {commit}"));
        let how = (!self.act || !status.installable())
            .then(|| status.how_to_update())
            .flatten()
            .map(|how| {
                Tone::Info.notice(view! {
                    <strong>"To update"</strong>
                    <span class="update-how">{how}</span>
                })
            });
        let schedule = status.check_schedule().map_or_else(
            || "Automatic checks are off. piqueld only checks when you ask.".to_owned(),
            |every| format!("piqueld checks for updates {every}. You choose when to install them."),
        );
        view! {
            <div class="build-pair">
                <div>
                    <span>"Running"</span>
                    <strong>{version(&status.current.number)}</strong>
                    <small>{commit}</small>
                </div>
                {self.newest(status)}
            </div>
            {how}
            {release_notes(status)}
            <div>
                <ul class="status-list update-builds">
                    {self.channel(status)}
                    {checked(status)}
                    {status.run.clone().map(last_run)}
                </ul>
                <p class="update-detail">{schedule}</p>
            </div>
            {(status.previous.is_some() || !status.backups.is_empty()).then(|| view! {
                <details class="recovery">
                    <summary>"Rollback and backups"</summary>
                    <ul class="status-list update-builds">
                        {self.previous(status)}
                        {self.backups(status)}
                    </ul>
                </details>
            })}
            {super::ui::guide("operations/updates", "Update guide")}
        }
        .into_any()
    }

    /// Whether the buttons wait: for a request, or a run of the updater.
    fn waiting(self, status: &UpdateStatus) -> impl Fn() -> bool + Copy + 'static {
        let running = status.running().is_some();
        let busy = self.busy;
        move || busy.get() || running
    }

    /// The channel, with a picker when the caller may change it.
    fn channel(self, status: &UpdateStatus) -> AnyView {
        let value = if self.editable {
            let (waiting, choose) = (self.waiting(status), self.choose);
            view! {
                <select
                    class="inline-select"
                    aria-label="Release channel"
                    prop:value={status.channel.clone()}
                    disabled={waiting}
                    on:change={move |event| choose.run(event_target_value(&event))}
                >
                    <option value="stable">"Stable: maintainers' releases"</option>
                    <option value="nightly">"Nightly: main, every night"</option>
                </select>
            }
            .into_any()
        } else {
            view! { <strong class="channel-name">{status.channel.clone()}</strong> }.into_any()
        };
        view! {
            <li class="status-row">
                <strong>"Channel"</strong>
                {value}
            </li>
        }
        .into_any()
    }

    /// The channel's newest build, with its release notes, and the button
    /// that installs it.
    fn newest(self, status: &UpdateStatus) -> AnyView {
        let newest = status.latest.as_ref().map(|latest| {
            view! {
                <strong>{version(&latest.version.number)}</strong>
                <a href={latest.notes_url.clone()} target="_blank" rel="noreferrer">
                    "Release notes"
                </a>
            }
            .into_any()
        });
        let (waiting, install) = (self.waiting(status), self.install);
        let button = (self.act && status.installable()).then(|| {
            view! {
                <button
                    type="button"
                    class="btn btn-primary"
                    disabled={waiting}
                    on:click={move |_| install.run(())}
                >
                    {Icon::Download.view()}
                    "Update"
                </button>
            }
        });
        view! {
            <div class:available={status.available}>
                <span>"Newest build"</span>
                {newest.unwrap_or_else(|| view! { <strong>"Not checked"</strong> }.into_any())}
                {button}
            </div>
        }
        .into_any()
    }

    /// The build a rollback returns to, with the button that does.
    fn previous(self, status: &UpdateStatus) -> Option<AnyView> {
        let previous = status.previous.clone()?;
        let (waiting, roll_back) = (self.waiting(status), self.roll_back);
        let button = self.act.then(|| {
            view! {
                <button
                    type="button"
                    class="btn btn-sm"
                    disabled={waiting}
                    on:click={move |_| roll_back.run(())}
                >
                    {Icon::Restore.view()}
                    "Roll back"
                </button>
            }
        });
        Some(
            view! {
                <li class="status-row">
                    <strong>"Previous build"</strong>
                    <span>{InstalledBuild::from(previous.as_str()).describe()}</span>
                    <span class="status-summary"></span>
                    {button}
                </li>
            }
            .into_any(),
        )
    }
}

impl Controls {
    /// A row for each pre-migration backup of the database, newest first,
    /// with the button that restores it.
    fn backups(self, status: &UpdateStatus) -> Vec<AnyView> {
        let waiting = self.waiting(status);
        status
            .backups
            .iter()
            .map(|backup| {
                let chosen = backup.clone();
                let taken = backup.created_at_ms;
                let summary = format!(
                    "Taken by piqueld {} before it updated the database",
                    backup.taken_by
                );
                let restore = self.restore;
                let button = self.act.then(|| {
                    view! {
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={waiting}
                            on:click={move |_| restore.run(chosen.clone())}
                        >
                            {Icon::Restore.view()}
                            "Restore"
                        </button>
                    }
                });
                view! {
                    <li class="status-row">
                        <strong>"Backup"</strong>
                        {when(taken)}
                        <span class="status-summary">{summary}</span>
                        {button}
                    </li>
                }
                .into_any()
            })
            .collect()
    }
}

/// Changes in each pending build, with the newest first.
fn release_notes(status: &UpdateStatus) -> Option<AnyView> {
    if !status.available || status.release_notes.is_empty() {
        return None;
    }
    let releases = status.release_notes.iter().map(|notes| {
        let sections = notes.sections.iter().map(|section| {
            let heading = section.heading.clone().map(|title| {
                if section.changes.is_empty() {
                    view! { <p class="release-count">{title}</p> }.into_any()
                } else {
                    view! { <h5>{title}</h5> }.into_any()
                }
            });
            let list = (!section.changes.is_empty()).then(|| changes(&section.changes));
            view! { {heading} {list} }
        });
        let empty = (notes.sections.is_empty() && notes.changelog.is_empty())
            .then(|| view! { <p>"No changes listed."</p> });
        let changelog = (!notes.changelog.is_empty()).then(|| {
            let count = match notes.changelog.len() {
                1 => "1 pull request".to_owned(),
                count => format!("{count} pull requests"),
            };
            view! {
                <details class="changelog">
                    <summary>"Full changelog" <span>{count}</span></summary>
                    {changes(&notes.changelog)}
                </details>
            }
        });
        view! {
            <section>
                <h4>{version(&notes.version.number)}</h4>
                <div>{sections.collect_view()}{empty}{changelog}</div>
            </section>
        }
    });
    Some(
        view! {
            <details class="release-notes" open>
                <summary>"What’s changed"</summary>
                {releases.collect_view()}
            </details>
        }
        .into_any(),
    )
}

/// `changes` as a bulleted list.
fn changes(changes: &[String]) -> AnyView {
    let items = changes
        .iter()
        .map(|change| view! { <li>{change.clone()}</li> })
        .collect_view();
    view! { <ul>{items}</ul> }.into_any()
}

/// A version `number` with any pre-release, such as
/// `-nightly.20261215T161401`, set smaller and wrapping only after its
/// first dot.
fn version(number: &str) -> AnyView {
    let (release, pre) = number
        .split_once('-')
        .map_or((number, None), |(release, pre)| (release, Some(pre)));
    let pre = pre.map(|pre| {
        let (name, rest) = pre
            .split_once('.')
            .map_or((pre, None), |(name, rest)| (name, Some(rest)));
        let rest = rest.map(|rest| view! { "."<wbr />{rest.to_owned()} });
        view! { <span class="version-pre">"-"{name.to_owned()}{rest}</span> }
    });
    view! { {release.to_owned()}{pre} }.into_any()
}

/// When the channel was last checked, or why that failed.
fn checked(status: &UpdateStatus) -> AnyView {
    let checked = match (status.checked_at_ms, &status.error) {
        (_, Some(error)) => view! {
            {Tone::Bad.badge("Failed")}
            <span class="status-summary">{error.clone()}</span>
        }
        .into_any(),
        (Some(at), None) => view! { <span class="status-summary">{when(at)}</span> }.into_any(),
        (None, None) => {
            let never = if status.checks {
                "Not yet"
            } else {
                "Never: the setting updates.check is off"
            };
            view! { <span class="status-summary">{never}</span> }.into_any()
        }
    };
    view! {
        <li class="status-row">
            <strong>"Last checked"</strong>
            {checked}
        </li>
    }
    .into_any()
}

/// The latest update or rollback: where it is, and what happened.
fn last_run(run: UpdateRun) -> AnyView {
    let (tone, label) = match UpdateRunState::parse(&run.state) {
        Some(UpdateRunState::Requested | UpdateRunState::Running) => (Tone::Pending, "Running"),
        Some(UpdateRunState::Succeeded) => (Tone::Ok, "Succeeded"),
        Some(UpdateRunState::Failed) => (Tone::Bad, "Failed"),
        None => (Tone::Neutral, "Unknown"),
    };
    let subject = headline(&run);
    let phase = run
        .in_progress()
        .then(|| run.phase.as_deref().and_then(UpdateRunPhase::parse))
        .flatten()
        .map(|phase| format!(" ({})", phase.label()));
    view! {
        <li class="status-row">
            <strong>"Last update"</strong>
            {tone.badge(label)}
            <span class="status-summary">
                {format!("{subject}, ")}
                {when(run.finished_at_ms.unwrap_or(run.started_at_ms))}
                {phase}
                {run.message.map(|message| format!(": {message}"))}
            </span>
        </li>
    }
    .into_any()
}
