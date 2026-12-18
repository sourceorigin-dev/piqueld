//! The button on the addresses card moving the dashboard to another address,
//! and its dialog: checking the move, then moving and handing over an
//! enrollment link at the new address.
use super::auth::{ActionError, Feedback, confirmed};
use super::ui::{Modal, text_field};
use leptos::prelude::*;
use piqueld_client::{
    Client, Hostname,
    system::{DashboardAddress, DashboardMovePlan, DashboardMoveRequest},
};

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
                "piqueld is restarting at {}. Copy this link now, open it there to add a passkey, and sign in with it.",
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
                "You get a link to add your passkey at the new address. Each other account needs one too: select Create enrollment link on its passkeys, on the Accounts page."
            </p>
        }
        .into_any()
    }
}
