//! The dashboard address card on `/settings`: moving the dashboard to
//! another address, confirming the move from there, giving each account an
//! enrollment link at the new address, and rolling the move back.
use super::auth::{ActionError, Feedback, confirmed};
use super::format::timestamp;
use super::observability::Refresh;
use super::ui::{Modal, Tone, loaded, one_time_secret, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client, Hostname,
    access::{GlobalPermission, Permission},
    auth::Manage,
    system::{
        DashboardAddress, DashboardMove, DashboardMoveAccount, DashboardMovePlan,
        DashboardMoveRequest, DashboardMoveState, DashboardMoveStatus,
    },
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
            Self::Localhost => "This computer",
            Self::Tailnet => "Tailscale",
            Self::Custom => "Your own domain",
        }
    }
}

/// The dashboard's address and the move in progress, with buttons to move
/// it, confirm and roll back a move for accounts with `settings:manage`, and
/// enrollment links for accounts with `accounts:manage`.
#[component]
pub(super) fn DashboardAddressCard() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().dashboard_move().await.user_error() }
    });
    let card = Card {
        refresh,
        feedback: Feedback::new(),
        enrollment: Feedback::new(),
        dialog: Feedback::new(),
        opened: RwSignal::new(false),
        choice: RwSignal::new(Choice::Tailnet),
        hostname: RwSignal::new(String::new()),
        plan: RwSignal::new(None),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
        enroll: can(Permission::Global(GlobalPermission::AccountsManage)),
    };
    view! {
        <section class="card" aria-labelledby="dashboard-address-heading">
            <header>
                <div>
                    <h3 id="dashboard-address-heading">"Dashboard address"</h3>
                    <p>
                        "Move the dashboard to this computer, your tailnet or a domain of your own. Passkeys belong to an address, so each account adds one at the new address."
                    </p>
                    {super::ui::guide("networking/moving-the-dashboard", "Moving the dashboard")}
                </div>
            </header>
            <div class="stack-sm">
                {card.feedback.view()}
                {loaded(data, "Loading the dashboard address…", move |status| card.body(&status))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The card's state, shared by its buttons and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the status.
    refresh: Refresh,
    /// Moving, confirming and rolling back: the enrollment link a move
    /// returns, or why one failed.
    feedback: Feedback,
    /// The enrollment link created for another account.
    enrollment: Feedback,
    /// The dialog's check.
    dialog: Feedback,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The address the dialog moves to.
    choice: RwSignal<Choice>,
    /// The dialog's hostname, for [`Choice::Custom`].
    hostname: RwSignal<String>,
    /// What the checked move involves, once checked.
    plan: RwSignal<Option<DashboardMovePlan>>,
    /// Whether the account may move the dashboard.
    manage: Signal<bool>,
    /// Whether the account may create enrollment links.
    enroll: Signal<bool>,
}

impl Card {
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
        self.dialog.run(async move {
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
        self.opened.set(false);
        self.feedback.run(async move {
            let request = self.request()?;
            let client = Client::browser();
            let started = confirmed(|| client.move_dashboard(&request)).await?;
            let message = format!(
                "piqueld is restarting at {}. Open this link there to add a passkey, sign in, and confirm the move before {}, or piqueld moves back.",
                started.plan.origin,
                timestamp(started.confirm_by * 1000),
            );
            Ok((message, Some(started.enrollment_url)))
        });
    }

    /// Confirms the pending move from this address after a passkey
    /// confirmation.
    fn confirm_move(self) {
        self.feedback.run(async move {
            let client = Client::browser();
            confirmed(|| client.confirm_dashboard_move()).await?;
            self.refresh.request();
            Ok((
                "Confirmed. The dashboard stays at this address.".into(),
                None,
            ))
        });
    }

    /// Asks, then rolls the move back to `prior`.
    fn roll_back(self, prior: &str) {
        let message = format!(
            "Roll the dashboard back to {prior}? piqueld restarts there, and passkeys added at this address stop working."
        );
        confirm("Roll back", message, move || {
            self.feedback.run(async move {
                let rolled_back = Client::browser().roll_back_dashboard_move().await?;
                Ok((
                    format!(
                        "Rolled back. piqueld is restarting at {}, where your earlier passkeys work.",
                        rolled_back.origin
                    ),
                    None,
                ))
            });
        });
    }

    /// Creates an enrollment link for `account` at this address.
    fn enroll_account(self, account: &DashboardMoveAccount) {
        self.enrollment.manage(Manage::CreateEnrollment {
            user_id: account.id.clone(),
        });
    }

    /// The dashboard's address and, unless a move is pending, the button
    /// moving it; or the move in progress.
    fn body(self, status: &DashboardMoveStatus) -> AnyView {
        let url = status.public_url.clone();
        let movable = !status.pinned
            && !status
                .current
                .as_ref()
                .is_some_and(|current| matches!(current.state, DashboardMoveState::Pending { .. }));
        let pinned = status
            .pinned
            .then(|| view! { <span class="muted">" (set by the configuration file)"</span> });
        let busy = move || self.feedback.busy.get();
        view! {
            <dl class="kv">
                <dt>"Dashboard"</dt>
                <dd>
                    <span class="btn-group">
                        <a href={url.clone()} target="_blank" rel="noopener noreferrer">{url.clone()}</a>
                        {pinned}
                        <Show when={move || movable && self.manage.get()}>
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={move |_| {
                                    self.plan.set(None);
                                    self.dialog.error.set(String::new());
                                    self.opened.set(true);
                                }}
                            >
                                "Move"
                            </button>
                        </Show>
                    </span>
                </dd>
            </dl>
            {status.current.clone().map(|current| self.current(&status.public_url, current))}
        }
        .into_any()
    }

    /// The move in progress, or confirmed and restorable: where it stands,
    /// its buttons, and each account's passkeys at the new address.
    fn current(self, here: &str, current: DashboardMove) -> impl IntoView {
        let busy = move || self.feedback.busy.get();
        let at_destination = current.origin == here;
        let (tone, state) = match current.state {
            DashboardMoveState::Pending { confirm_by } => (
                Tone::Warn,
                if at_destination {
                    format!(
                        "Moved here from {}. Confirm the move before {}, or piqueld moves back.",
                        current.prior_origin,
                        timestamp(confirm_by * 1000)
                    )
                } else {
                    format!(
                        "Moving to {}. Confirm the move there before {}, or piqueld moves back.",
                        current.origin,
                        timestamp(confirm_by * 1000)
                    )
                },
            ),
            DashboardMoveState::Confirmed { rollback_until, .. } => (
                Tone::Ok,
                format!(
                    "Moved here from {}. You can roll back until {}.",
                    current.prior_origin,
                    timestamp(rollback_until * 1000)
                ),
            ),
        };
        let pending = matches!(current.state, DashboardMoveState::Pending { .. });
        let prior = current.prior_origin.clone();
        let accounts = current
            .accounts
            .into_iter()
            .map(|account| self.account(account))
            .collect_view();
        view! {
            {tone.notice(state)}
            <Show when={move || self.manage.get()}>
                <span class="btn-group">
                    <Show when={move || pending && at_destination}>
                        <button
                            type="button"
                            class="btn btn-primary btn-sm"
                            disabled={busy}
                            on:click={move |_| self.confirm_move()}
                        >
                            "Confirm move"
                        </button>
                    </Show>
                    <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        disabled={busy}
                        on:click={
                            let prior = prior.clone();
                            move |_| self.roll_back(&prior)
                        }
                    >
                        "Roll back"
                    </button>
                </span>
            </Show>
            <h4>"Passkeys at the new address"</h4>
            <ul class="stack-sm plain">{accounts}</ul>
            {self.enrollment.error_view()}
            {one_time_secret("Copy enrollment link", self.enrollment.secret)}
        }
    }

    /// An account, whether it has a passkey at the new address, and the
    /// button creating its enrollment link while it has none.
    fn account(self, account: DashboardMoveAccount) -> impl IntoView {
        let ready = account.passkeys > 0;
        let username = account.username.clone();
        let stored = StoredValue::new(account);
        view! {
            <li>
                <span class="btn-group">
                    <strong>{username}</strong>
                    <span class="muted">
                        {if ready { "has a passkey here" } else { "needs a passkey here" }}
                    </span>
                    <Show when={move || !ready && self.enroll.get()}>
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={move || self.enrollment.busy.get()}
                            on:click={move |_| stored.with_value(|account| self.enroll_account(account))}
                        >
                            "Create enrollment link"
                        </button>
                    </Show>
                </span>
            </li>
        }
    }

    /// The dialog choosing the new address, checking it, and moving there.
    fn dialog(self) -> impl IntoView {
        Effect::new(move |_| {
            self.choice.track();
            self.hostname.track();
            self.plan.set(None);
            self.dialog.error.set(String::new());
        });
        let checking = move || self.dialog.busy.get();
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
            <Modal title="Move the dashboard" opened={self.opened} busy={self.dialog.busy}>
                <fieldset class="stack-sm" disabled={checking}>
                    <div class="segmented" role="radiogroup" aria-label="New address">
                        {choices}
                    </div>
                    <Show when={move || self.choice.get() == Choice::Custom}>
                        {text_field("Hostname", self.hostname)}
                    </Show>
                </fieldset>
                {self.dialog.error_view()}
                {move || self.plan.with(|plan| plan.as_ref().map(Self::plan))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn"
                        disabled={checking}
                        on:click={move |_| self.check()}
                    >
                        {move || if checking() { "Checking…" } else { "Check" }}
                    </button>
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || checking() || self.plan.get().is_none()}
                        on:click={move |_| self.start()}
                    >
                        "Move and restart"
                    </button>
                </div>
            </Modal>
        }
    }

    /// What a checked move involves: where it goes, who needs a passkey there,
    /// what else follows the dashboard's address, and how long it stays
    /// reversible.
    fn plan(plan: &DashboardMovePlan) -> AnyView {
        let dependencies = plan
            .dependencies
            .iter()
            .map(|dependency| view! { <li>{dependency.advice()}</li> })
            .collect_view();
        let accounts = plan
            .accounts
            .iter()
            .map(|account| account.username.clone())
            .collect::<Vec<_>>()
            .join(", ");
        view! {
            <dl class="kv">
                <dt>"From"</dt>
                <dd><code>{plan.prior_origin.clone()}</code></dd>
                <dt>"To"</dt>
                <dd><code>{plan.origin.clone()}</code></dd>
                <dt>"New passkeys"</dt>
                <dd>{accounts}</dd>
            </dl>
            <ul class="stack-sm">{dependencies}</ul>
            <p class="muted">
                {format!(
                    "You get a link to add your passkey at the new address. Confirm the move from there within {} minutes, or piqueld moves back. Once confirmed, you can roll back for {} days.",
                    plan.confirm_within_secs / 60,
                    plan.rollback_within_secs / 86_400,
                )}
            </p>
        }
        .into_any()
    }
}
