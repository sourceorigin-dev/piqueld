//! The button on the addresses card moving the dashboard to another address,
//! its dialog: checking the move, then moving and handing over an
//! enrollment link at the new address, and the notice finishing the move
//! there.
use super::auth::{ActionError, Feedback, Shown, account_session, confirmed, reauthenticate};
use super::ui::{Icon, Modal, Tone, text_field};
use super::{access::grants, observability::Refresh};
use leptos::prelude::*;
use piqueld_client::{
    Client, Hostname,
    access::Scope,
    system::{DashboardAddress, DashboardMovePlan, DashboardMoveRequest, PendingDashboardMove},
};
use std::time::Duration;

/// How often [`PendingMove`] checks for a pending move.
const PENDING_PERIOD: Duration = Duration::from_mins(1);

/// Tells administrators, on every page, that a dashboard move waits for one
/// of them to prove a passkey at the new address, with the button doing so
/// for an account signed in there, such as through the enrollment link.
/// Shows nothing without a pending move.
#[component]
pub(super) fn PendingMove() -> impl IntoView {
    let refresh = Refresh::every(PENDING_PERIOD);
    let grants = grants();
    let admin = Memo::new(move |_| grants.with(|grants| grants.admin_scope() == Scope::All));
    let moved = RwSignal::new(None::<PendingDashboardMove>);
    Effect::new(move |_| {
        refresh.track();
        if admin.get() {
            leptos::task::spawn_local(async move {
                if let Ok(addresses) = Client::browser().addresses().await {
                    moved.try_maybe_update(|current| {
                        let changed = *current != addresses.dashboard_move;
                        *current = addresses.dashboard_move;
                        (changed, ())
                    });
                }
            });
        }
    });
    let feedback = Feedback::new();
    let finish = move |_| {
        feedback.run(async move {
            reauthenticate().await?;
            let addresses = Client::browser().addresses().await?;
            moved.try_set(addresses.dashboard_move);
            Ok(Shown::default())
        });
    };
    let account = account_session();
    move || {
        let pending = moved.get()?;
        let here = window()
            .location()
            .origin()
            .is_ok_and(|origin| origin == pending.to);
        let notice = view! {
            <strong>"Finish moving the dashboard"</strong>
            <span>
                {format!(
                    "It moved from {} to {}. An administrator must confirm with a passkey at the new address. Until then, the host operator can undo the move with ",
                    pending.from,
                    pending.to,
                )}
                <code>"piquelctl addresses rollback"</code> "."
            </span>
            <Show when={move || here && account.get()}>
                <button
                    type="button"
                    class="btn btn-sm"
                    disabled={move || feedback.busy.get()}
                    on:click={finish}
                >
                    {Icon::Key.view()}
                    "Confirm with passkey"
                </button>
            </Show>
        };
        Some(view! {
            <div class="stack-sm mb-md">{Tone::Warn.notice(notice)} {feedback.view()}</div>
        })
    }
}

/// The address the dialog moves the dashboard to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Choice {
    /// The loopback listener.
    Localhost,
    /// piqueld's tailnet node.
    Tailnet,
    /// A hostname of your own through the private gateway.
    Custom,
}

impl Choice {
    /// Every choice, in the order the dialog lists them.
    const ALL: [Self; 3] = [Self::Localhost, Self::Tailnet, Self::Custom];

    /// Its radio button's label.
    const fn label(self) -> &'static str {
        match self {
            Self::Localhost => "No domain",
            Self::Tailnet => "Tailscale",
            Self::Custom => "Your own domain",
        }
    }

    /// Where it serves the dashboard, shown below the choices.
    const fn note(self) -> &'static str {
        match self {
            Self::Localhost => {
                "Only on the server, at its localhost address: open it there or through an SSH port forward."
            }
            Self::Tailnet => "piqueld's own node on your tailnet.",
            Self::Custom => {
                "A hostname such as dashboard.example.com, served privately on your tailnet."
            }
        }
    }
}

/// The state of the dialog that moves the dashboard. Create it outside
/// views that refresh, so a refresh doesn't close the dialog: render
/// [`Self::button`] where the dashboard's address shows, for accounts with
/// `settings:manage` while the configuration file doesn't set the address,
/// and [`Self::view`] once.
#[derive(Clone, Copy)]
pub(super) struct Mover {
    /// The check or move running, its error, and once moved, the
    /// enrollment link.
    feedback: Feedback,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The address the dialog moves to.
    choice: RwSignal<Choice>,
    /// The dialog's hostname, for [`Choice::Custom`].
    hostname: RwSignal<String>,
    /// What the checked move involves, once checked.
    plan: RwSignal<Option<DashboardMovePlan>>,
}

impl Mover {
    /// A closed dialog, choosing Tailscale.
    pub(super) fn new() -> Self {
        Self {
            feedback: Feedback::new(),
            opened: RwSignal::new(false),
            choice: RwSignal::new(Choice::Tailnet),
            hostname: RwSignal::new(String::new()),
            plan: RwSignal::new(None),
        }
    }

    /// The button opening the dialog.
    pub(super) fn button(self) -> impl IntoView {
        view! {
            <button type="button" class="btn btn-sm" on:click={move |_| self.open()}>
                "Move"
            </button>
        }
    }

    /// The dialog, mounted only while it is open.
    pub(super) fn view(self) -> impl IntoView {
        view! { <Show when={move || self.opened.get()}>{move || self.dialog()}</Show> }
    }

    /// Opens the dialog: afresh, or on the enrollment link until Done
    /// dismisses it.
    fn open(self) {
        if !self.feedback.secret.with_untracked(Option::is_some) {
            self.plan.set(None);
            self.feedback.error.set(String::new());
        }
        self.opened.set(true);
    }

    /// Whether the dashboard moved, so the dialog shows only the link.
    fn moved(self) -> bool {
        self.feedback.secret.with(Option::is_some)
    }

    /// The request for the dialog's choice, or why its hostname is invalid.
    fn request(self) -> Result<DashboardMoveRequest, ActionError> {
        let address = match self.choice.get_untracked() {
            Choice::Localhost => DashboardAddress::Localhost,
            Choice::Tailnet => DashboardAddress::Tailnet,
            Choice::Custom => DashboardAddress::Custom {
                hostname: Hostname::parse_canonical(self.hostname.get_untracked().trim())
                    .map_err(|error| ActionError::Message(error.to_string()))?,
            },
        };
        Ok(DashboardMoveRequest { address })
    }

    /// Checks the dialog's move, showing what it involves.
    fn check(self) {
        self.plan.set(None);
        self.feedback.run(async move {
            let plan = Client::browser()
                .check_dashboard_move(&self.request()?)
                .await?;
            self.plan.try_set(Some(plan));
            Ok((String::new(), None))
        });
    }

    /// Moves the dashboard to the checked address after a passkey
    /// confirmation, then shows the enrollment link for the new address.
    fn start(self) {
        self.feedback.run(async move {
            let request = self.request()?;
            let client = Client::browser();
            let started = confirmed(|| client.move_dashboard(&request)).await?;
            let message = format!(
                "piqueld is restarting at {}. Copy this link now, and open it there to add a passkey. The move finishes once an administrator confirms with a passkey there.",
                started.plan.to,
            );
            Ok((message, Some(started.enrollment_url)))
        });
    }

    /// The dialog choosing the new address, checking it, and moving there.
    fn dialog(self) -> impl IntoView {
        Effect::new(move |was_moved: Option<bool>| {
            let moved = self.moved();
            if was_moved == Some(true) && !moved {
                self.opened.set(false);
            }
            moved
        });
        Effect::new(move |_| {
            let choice = self.choice.get();
            self.hostname.track();
            if self.feedback.secret.with_untracked(Option::is_some) {
                return;
            }
            self.plan.set(None);
            self.feedback.error.set(String::new());
            if choice != Choice::Custom {
                self.check();
            }
        });
        let busy = move || self.feedback.busy.get();
        let choices = Choice::ALL
            .into_iter()
            .map(|choice| {
                view! {
                    <label>
                        <input
                            type="radio"
                            name="dashboard-address"
                            prop:checked={move || self.choice.get() == choice}
                            on:change={move |_| self.choice.set(choice)}
                        />
                        {choice.label()}
                    </label>
                }
            })
            .collect_view();
        view! {
            <Modal title="Move the dashboard" opened={self.opened} busy={self.feedback.busy}>
                <Show when={move || !self.moved()}>
                    <fieldset class="stack-sm" disabled={busy}>
                        <div class="segmented" role="radiogroup" aria-label="New address">
                            {choices.clone()}
                        </div>
                        <p class="hint">{move || self.choice.get().note()}</p>
                        <Show when={move || self.choice.get() == Choice::Custom}>
                            {text_field("Hostname", self.hostname)}
                        </Show>
                    </fieldset>
                    {move || self.plan.with(|plan| plan.as_ref().map(Self::plan))}
                </Show>
                {self.feedback.view()}
                <Show when={move || !self.moved()}>
                    <div class="form-actions">
                        <Show when={move || self.choice.get() == Choice::Custom}>
                            <button
                                type="button"
                                class="btn"
                                disabled={busy}
                                on:click={move |_| self.check()}
                            >
                                {move || if busy() && self.plan.get().is_none() { "Checking…" } else { "Check" }}
                            </button>
                        </Show>
                        <button
                            type="button"
                            class="btn btn-primary"
                            disabled={move || busy() || self.plan.get().is_none()}
                            on:click={move |_| self.start()}
                        >
                            "Move and restart"
                        </button>
                    </div>
                </Show>
            </Modal>
        }
    }

    /// What a checked move involves: where it goes, who needs a passkey
    /// there, and what else follows the dashboard's address.
    fn plan(plan: &DashboardMovePlan) -> AnyView {
        let dependencies = plan
            .dependencies
            .iter()
            .map(|dependency| view! { <li>{dependency.advice()}</li> })
            .collect_view();
        view! {
            <dl class="kv">
                <dt>"From"</dt>
                <dd><code>{plan.from.clone()}</code></dd>
                <dt>"To"</dt>
                <dd><code>{plan.to.clone()}</code></dd>
                <dt>"New passkeys"</dt>
                <dd>{plan.accounts.join(", ")}</dd>
            </dl>
            <ul class="stack-sm">{dependencies}</ul>
            <p class="muted">
                "You get a link to add your passkey at the new address. Each other account needs one too: select Create enrollment link on its passkeys, on the Accounts page. If nobody can reach the new address, run piquelctl addresses rollback on the host."
            </p>
        }
        .into_any()
    }
}
