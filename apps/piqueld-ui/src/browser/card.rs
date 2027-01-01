//! State the dashboard's cards share: when to read their data again, how
//! their last action went, and the dialog changing what a card shows.
use super::ui::{Modal, Tone, focus};
use super::{Alive, ClientErrorExt, DashboardContext, document_hidden};
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::ClientError;
use std::time::Duration;

/// How often [`Refresh::new`] bumps the revision.
const REFRESH_PERIOD: Duration = Duration::from_secs(5);

/// Outcome of the last action of a list's rows, such as deleting one: an
/// error or a success notice.
#[derive(Clone, Copy)]
pub(super) struct Outcome {
    /// Whether an action is running, which disables the others.
    pub(super) busy: RwSignal<bool>,
    /// The notice to show.
    pub(super) message: RwSignal<Option<(Tone, String)>>,
}

impl Outcome {
    /// No action yet.
    pub(super) fn new() -> Self {
        Self {
            busy: RwSignal::new(false),
            message: RwSignal::new(None),
        }
    }

    /// Runs `request` unless another is running, then shows `success` or
    /// its error and runs `refresh`.
    pub(super) fn run<T: 'static>(
        self,
        request: impl Future<Output = Result<T, ClientError>> + 'static,
        success: impl FnOnce(T) -> String + 'static,
        refresh: Refresh,
    ) {
        self.judge(request, |value| Ok(success(value)), refresh);
    }

    /// [`Self::run`] for a request whose response can itself report a
    /// failure: `verdict` returns the success or error notice to show.
    pub(super) fn judge<T: 'static>(
        self,
        request: impl Future<Output = Result<T, ClientError>> + 'static,
        verdict: impl FnOnce(T) -> Result<String, String> + 'static,
        refresh: Refresh,
    ) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.message.set(None);
        spawn_local(async move {
            let verdict = match request.await {
                Ok(value) => verdict(value),
                Err(error) => Err(error.user_message()),
            };
            self.message.set(Some(match verdict {
                Ok(message) => (Tone::Ok, message),
                Err(message) => (Tone::Bad, message),
            }));
            self.busy.set(false);
            refresh.request();
        });
    }

    /// Shows `reason` as an error notice, in place of the last one.
    pub(super) fn refuse(self, reason: impl Into<String>) {
        self.message.set(Some((Tone::Bad, reason.into())));
    }

    /// The last action's notice, if any. Tracked.
    pub(super) fn notice(self) -> Option<AnyView> {
        self.message
            .get()
            .map(|(tone, message)| tone.notice(message))
    }
}

/// Revision counter that resources track to refetch.
/// Bumped every 5 seconds while the tab is visible and no update or restart
/// stops the daemon, once one ends, or on demand.
#[derive(Clone, Copy)]
pub(super) struct Refresh(RwSignal<u64>);

impl Refresh {
    /// Starts the 5-second interval, cleared when the owning view unmounts.
    pub(super) fn new() -> Self {
        Self::every(REFRESH_PERIOD)
    }

    /// Starts an interval of `period`, cleared when the owning view unmounts.
    /// Under `DashboardLayout`, it pauses while an update or restart stops
    /// the daemon, and refetches once it ends.
    pub(super) fn every(period: Duration) -> Self {
        let revision = RwSignal::new(0_u64);
        let updating = use_context::<DashboardContext>().map(|context| context.signals.updating);
        if let Some(updating) = updating {
            Effect::new(move |was: Option<bool>| {
                let now = updating.get();
                if was == Some(true) && !now {
                    revision.update(|r| *r = r.wrapping_add(1));
                }
                now
            });
        }
        if let Ok(handle) = set_interval_with_handle(
            move || {
                if !document_hidden() && !updating.is_some_and(|updating| updating.get_untracked())
                {
                    revision.update(|r| *r = r.wrapping_add(1));
                }
            },
            period,
        ) {
            on_cleanup(move || handle.clear());
        }
        Self(revision)
    }

    /// Subscribes the running resource to every refresh.
    pub(super) fn track(self) {
        self.0.track();
    }

    /// Triggers an immediate refetch.
    pub(super) fn request(self) {
        self.0.update(|r| *r = r.wrapping_add(1));
    }
}

/// A card's dialog, and how the card's last action went, which shows in the
/// dialog while it is open and on the card while it is closed. Show it with
/// [`CardModal`].
#[derive(Clone, Copy)]
pub(super) struct CardDialog {
    /// The last action's result, and whether one is being sent.
    pub(super) outcome: Outcome,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Forgets what was typed in the dialog.
    forget: Callback<()>,
}

impl CardDialog {
    /// A closed dialog, which runs `forget` each time it closes, to drop
    /// what was typed in it, such as a secret.
    pub(super) fn new(forget: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            outcome: Outcome::new(),
            opened: RwSignal::new(false),
            forget: Callback::new(move |()| forget()),
        }
    }

    /// Opens the dialog, without the last action's notice.
    pub(super) fn open(self) {
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Runs `request` unless another action is running. On success, closes
    /// the dialog and shows `success` on the card; on failure, leaves the
    /// dialog as it is, open or closed, and shows the error. Runs `refresh`
    /// either way.
    pub(super) fn submit<T: 'static>(
        self,
        request: impl Future<Output = Result<T, ClientError>> + 'static,
        success: impl FnOnce(T) -> String + 'static,
        refresh: Refresh,
    ) {
        let closing = move |value| {
            self.close();
            success(value)
        };
        self.outcome.run(request, closing, refresh);
    }

    /// Closes the dialog, clears its notice and runs `forget`. Does nothing
    /// once the card has left the page.
    fn close(self) {
        self.opened.set(false);
        self.outcome.message.set(None);
        self.forget.try_run(());
    }

    /// Whether the dialog is open. Tracked.
    pub(super) fn is_open(self) -> bool {
        self.opened.get()
    }

    /// The last action's notice for the card: none while the dialog is
    /// open, which shows it instead. Tracked.
    pub(super) fn card_notice(self) -> Option<AnyView> {
        (!self.is_open()).then(|| self.outcome.notice()).flatten()
    }
}

/// The [`Modal`] of a card's `dialog`. While an action is being sent, it
/// stays open with its content disabled. If it is still open afterwards, a
/// focus lost meanwhile returns to the field or button that had it, or else
/// to the first enabled one. The content shows the notice where it belongs,
/// with [`Outcome::notice`].
#[component]
pub(super) fn CardModal(
    /// The dialog's title.
    #[prop(into)]
    title: Signal<&'static str>,
    /// The card's dialog.
    dialog: CardDialog,
    /// Whether it is wide, for tables and previews.
    #[prop(optional)]
    wide: bool,
    /// The dialog's content.
    children: Children,
) -> impl IntoView {
    let busy = dialog.outcome.busy;
    let alive = Alive::new();
    let content = NodeRef::<leptos::html::Fieldset>::new();
    let focused = StoredValue::new_local(None::<web_sys::Element>);
    Effect::new(move |_| {
        if !busy.get()
            && let Some(element) = focused.get_value()
        {
            alive.animation_frame(move || {
                let unfocused = || {
                    document()
                        .active_element()
                        .is_none_or(|active| active.local_name() == "body")
                };
                if !dialog.opened.get_untracked() || !unfocused() {
                    return;
                }
                focus(&element);
                if unfocused()
                    && let Some(content) = content.get_untracked()
                    && let Ok(Some(control)) =
                        content.query_selector(":is(input, select, textarea, button):enabled")
                {
                    focus(&control);
                }
            });
        }
    });
    view! {
        <Modal
            title={title}
            opened={dialog.opened}
            busy={busy}
            on_close={move |()| dialog.close()}
            wide={wide}
        >
            <fieldset
                class="modal-fields"
                node_ref={content}
                disabled={move || busy.get()}
                on:focusin={move |_| focused.set_value(document().active_element())}
            >
                {children()}
            </fieldset>
        </Modal>
    }
}
