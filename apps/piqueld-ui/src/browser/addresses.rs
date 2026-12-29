//! The addresses card on `/settings`: where piqueld serves the dashboard,
//! its MCP endpoint and GitHub webhooks, the button moving the dashboard,
//! and the dialog setting the public MCP and webhook hostnames.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, loaded, text_field};
use super::{DashboardSignals, UserError, access::can, confirm, dashboard_context};
use leptos::prelude::*;
use piqueld_client::{
    Client, ClientError, Hostname,
    access::{GlobalPermission, Permission},
    github::WEBHOOK_PATH,
    system::{
        Addresses, AddressesChange, McpHostnameRequest, PublicTraffic, WebhookHostnameRequest,
    },
};

/// The path of the MCP endpoint on each address serving it.
const MCP_PATH: &str = "/api/v1/mcp";

/// A public hostname the card sets, changes and removes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Public {
    /// The MCP endpoint's, for hosted agents.
    Mcp,
    /// GitHub webhook deliveries'.
    Webhooks,
}

impl Public {
    /// Its row's label.
    const fn label(self) -> &'static str {
        match self {
            Self::Mcp => "Public MCP endpoint",
            Self::Webhooks => "Webhook URL",
        }
    }

    /// The dialog's title.
    const fn title(self) -> &'static str {
        match self {
            Self::Mcp => "Public MCP hostname",
            Self::Webhooks => "Webhook hostname",
        }
    }

    /// The dialog's field label.
    const fn field(self) -> &'static str {
        match self {
            Self::Mcp => "MCP hostname",
            Self::Webhooks => "Webhook hostname",
        }
    }

    /// The button setting it while none is set.
    const fn set(self) -> &'static str {
        match self {
            Self::Mcp => "Set MCP hostname",
            Self::Webhooks => "Set webhook hostname",
        }
    }

    /// The path served on it, and an example hostname.
    const fn path_and_example(self) -> (&'static str, &'static str) {
        match self {
            Self::Mcp => (MCP_PATH, "mcp.example.com"),
            Self::Webhooks => (WEBHOOK_PATH, "hooks.example.com"),
        }
    }

    /// Who uses the URL, before it in the dialog.
    const fn audience(self) -> &'static str {
        match self {
            Self::Mcp => "Agents on the internet connect to ",
            Self::Webhooks => "GitHub reports pushes to ",
        }
    }

    /// Where its DNS record must point before saving it.
    const fn dns(self) -> &'static str {
        match self {
            Self::Mcp => {
                "Unless piqueld manages DNS, point this dedicated name at the server, tunnel or reverse proxy. After the restart, check HTTPS from outside your network."
            }
            Self::Webhooks => {
                "Point its DNS record at this server, its Cloudflare Tunnel or your own reverse proxy first."
            }
        }
    }

    /// The confirmation before removing it.
    const fn removal(self) -> &'static str {
        match self {
            Self::Mcp => {
                "Remove the public MCP hostname? piqueld restarts, and agents connected through it, such as claude.ai, stop reaching it."
            }
            Self::Webhooks => {
                "Remove the webhook hostname? piqueld restarts, and GitHub can no longer report pushes, so applications that deploy on push stop following them."
            }
        }
    }

    /// Its current hostname, and whether the configuration file sets it.
    fn current(self, addresses: &Addresses) -> (Option<Hostname>, bool) {
        match self {
            Self::Mcp => (
                addresses.mcp_hostname.clone(),
                addresses.mcp_hostname_pinned(),
            ),
            Self::Webhooks => (
                addresses.webhook_hostname.clone(),
                addresses.webhook_hostname_pinned(),
            ),
        }
    }

    /// Sets it to `hostname`, or removes it with `None`.
    async fn send(self, hostname: Option<Hostname>) -> Result<AddressesChange, ClientError> {
        let client = Client::browser();
        match (self, hostname) {
            (Self::Mcp, Some(hostname)) => {
                client
                    .set_mcp_hostname(&McpHostnameRequest { hostname })
                    .await
            }
            (Self::Mcp, None) => client.remove_mcp_hostname().await,
            (Self::Webhooks, Some(hostname)) => {
                client
                    .set_webhook_hostname(&WebhookHostnameRequest { hostname })
                    .await
            }
            (Self::Webhooks, None) => client.remove_webhook_hostname().await,
        }
    }
}

/// The dashboard's address, MCP endpoints and webhook URL, with buttons to
/// set, change and remove the public hostnames for accounts with
/// `settings:manage`. A hostname the configuration file sets says so and
/// offers no changes.
#[component]
pub(super) fn Addresses(
    /// Show only public MCP setup in the agent wizard.
    #[prop(default = false)]
    mcp_only: bool,
) -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().addresses().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        hostname: RwSignal::new(String::new()),
        opened: RwSignal::new(false),
        editing: RwSignal::new(Public::Mcp),
        checking: RwSignal::new(false),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
        signals: dashboard_context().signals,
        mover: super::dashboard_move::Mover::new(),
    };
    view! {
        <section class="card">
            {(!mcp_only).then(|| view! {
                <header>
                    <div>
                        <h3>"Addresses"</h3>
                        <p>"Move the dashboard, and manage the public hostnames for hosted agents and GitHub pushes."</p>
                        <span class="btn-group">
                            {super::ui::guide("networking/moving-the-dashboard", "Moving the dashboard")}
                            {super::ui::guide("networking/mcp", "MCP setup")}
                            {super::ui::guide("networking/webhooks", "Receiving webhooks")}
                        </span>
                    </div>
                </header>
            })}
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the addresses…", move |addresses| {
                    if mcp_only {
                        card.mcp_setup(&addresses)
                    } else {
                        card.body(&addresses)
                    }
                })}
            </div>
            {card.dialog()}
            {card.mover.view()}
        </section>
    }
}

/// The addresses card's state, shared by its buttons and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the addresses.
    refresh: Refresh,
    /// The last change's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's hostname field.
    hostname: RwSignal<String>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The hostname the dialog sets.
    editing: RwSignal<Public>,
    /// Whether the last request sent is a check rather than a change.
    checking: RwSignal<bool>,
    /// Whether the account may change the hostnames.
    manage: Signal<bool>,
    /// The dashboard's shared state, which follows the restart a change
    /// starts.
    signals: DashboardSignals,
    /// The dialog moving the dashboard.
    mover: super::dashboard_move::Mover,
}

impl Card {
    /// Opens the dialog for `public` on its current hostname, if any.
    fn edit(self, public: Public, hostname: Option<Hostname>) {
        self.hostname
            .set(hostname.map_or_default(|hostname| hostname.to_string()));
        self.outcome.message.set(None);
        self.editing.set(public);
        self.opened.set(true);
    }

    /// The dialog's hostname, or why it is invalid, which it shows.
    fn parsed(self) -> Option<Hostname> {
        Hostname::parse_canonical(self.hostname.get_untracked().trim())
            .map_err(|error| {
                self.outcome
                    .message
                    .set(Some((Tone::Bad, error.to_string())));
            })
            .ok()
    }

    /// Sets the dialog's hostname, closing it once the daemon accepted it. An
    /// invalid hostname is refused before sending.
    fn save(self, public: Public) {
        if let Some(hostname) = self.parsed() {
            self.checking.set(false);
            self.outcome.run(
                public.send(Some(hostname)),
                move |change| {
                    self.opened.set(false);
                    self.applied(&change)
                },
                self.refresh,
            );
        }
    }

    /// Checks the dialog's webhook hostname as saving it would, keeping the
    /// dialog open with the result.
    fn check(self) {
        if let Some(hostname) = self.parsed() {
            self.checking.set(true);
            self.outcome.run(
                async move {
                    Client::browser()
                        .check_webhook_hostname(&WebhookHostnameRequest { hostname })
                        .await
                },
                move |change| self.applied(&change),
                self.refresh,
            );
        }
    }

    /// Asks, then removes `public`'s hostname.
    fn remove(self, public: Public) {
        confirm("Remove", public.removal(), move || {
            self.outcome.run(
                public.send(None),
                move |change| self.applied(&change),
                self.refresh,
            );
        });
    }

    /// What a change did, or a check found, as [`AddressesChange::summary`]
    /// says. A saved change follows piqueld's restart, then says it
    /// restarted once it answers again.
    fn applied(self, change: &AddressesChange) -> String {
        if change.restart && !change.checked {
            let restarted = change.restarted_summary();
            self.signals
                .follow_restart(move || self.outcome.message.set(Some((Tone::Ok, restarted))));
        }
        change.summary()
    }

    /// The buttons changing `public`'s `hostname`, for accounts that may
    /// while the configuration file doesn't set it.
    fn actions(self, public: Public, hostname: Option<Hostname>, pinned: bool) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        let set = hostname.is_none();
        move || {
            let hostname = hostname.clone();
            (self.manage.get() && !pinned).then(|| {
                view! {
                    <span class="btn-group">
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={busy}
                            on:click={move |_| self.edit(public, hostname.clone())}
                        >
                            {if set { public.set() } else { "Change" }}
                        </button>
                        {(!set)
                            .then(|| {
                                view! {
                                    <button
                                        type="button"
                                        class="btn btn-ghost btn-sm"
                                        disabled={busy}
                                        on:click={move |_| self.remove(public)}
                                    >
                                        "Remove"
                                    </button>
                                }
                            })}
                    </span>
                }
            })
        }
    }

    /// A row for `public`: its URL, or none, where it comes from, and its
    /// buttons.
    fn row(self, public: Public, addresses: &Addresses) -> impl IntoView {
        let (hostname, pinned) = public.current(addresses);
        let (path, _) = public.path_and_example();
        let url = hostname.as_ref().map_or_else(
            || view! { <span class="muted">"None"</span> }.into_any(),
            |hostname| view! { <code>{format!("https://{hostname}{path}")}</code> }.into_any(),
        );
        view! {
            <dt>{public.label()}</dt>
            <dd>
                <span class="btn-group">
                    {url}
                    {configured(pinned)}
                    {self.actions(public, hostname, pinned)}
                </span>
            </dd>
        }
    }

    /// Shows the public MCP hostname controls and the DNS and HTTPS
    /// requirements for the current ingress mode.
    fn mcp_setup(self, addresses: &Addresses) -> AnyView {
        let dns = match addresses.public_traffic {
            PublicTraffic::Direct => {
                "Unless piqueld manages DNS for this name, point its A or AAAA record at the server. Wait for the gateway to get an HTTPS certificate."
            }
            PublicTraffic::Tunnel => {
                "Unless piqueld manages DNS for this name, create a proxied CNAME to your Cloudflare Tunnel. Cloudflare serves HTTPS."
            }
            PublicTraffic::Off => {
                "Public traffic is off. Enable public routes or point DNS at your own reverse proxy and configure it to serve MCP over HTTPS."
            }
        };
        let example = move || {
            self.signals
                .system
                .with(|status| {
                    let zone = status
                        .as_ref()?
                        .dns
                        .providers
                        .iter()
                        .filter(|provider| provider.healthy)
                        .flat_map(|provider| &provider.zones)
                        .next()?;
                    Some(format!("mcp.{zone}"))
                })
                .unwrap_or_else(|| "mcp.example.com".to_owned())
        };
        view! {
            <h3>"Set up a public endpoint"</h3>
            <p class="hint">"Choose an unused hostname such as "<code>{example}</code>". Saving it restarts piqueld and returns you to this step."</p>
            <p class="hint">{dns}</p>
            <dl class="kv">{self.row(Public::Mcp, addresses)}</dl>
            {super::ui::guide("networking/mcp", "Public MCP setup")}
        }.into_any()
    }

    /// The dashboard's address, the MCP endpoint on it, the public MCP
    /// endpoint and the webhook URL, with what delivers webhooks.
    fn body(self, addresses: &Addresses) -> AnyView {
        let dashboard = addresses.public_url.clone();
        let pinned = addresses.public_url_pinned();
        let readiness = addresses
            .webhook_readiness()
            .map(|readiness| view! { <p class="muted">{readiness}</p> });
        view! {
            <dl class="kv">
                <dt>"Dashboard"</dt>
                <dd>
                    <span class="btn-group">
                        <a href={dashboard.clone()} target="_blank" rel="noopener noreferrer">
                            {dashboard.clone()}
                        </a>
                        {configured(pinned)}
                        <Show when={move || self.manage.get() && !pinned}>
                            {self.mover.button()}
                        </Show>
                    </span>
                </dd>
                <dt>"MCP endpoint"</dt>
                <dd>
                    <code>{format!("{dashboard}{MCP_PATH}")}</code>
                </dd>
                {self.row(Public::Mcp, addresses)}
                {self.row(Public::Webhooks, addresses)}
            </dl>
            {readiness}
        }
        .into_any()
    }

    /// The dialog setting the hostname being edited. It stays open on a
    /// refusal, or a check, showing the result until the hostname changes.
    fn dialog(self) -> impl IntoView {
        let public = move || self.editing.get();
        Effect::new(move |_| {
            self.hostname.track();
            self.outcome.message.set(None);
        });
        let sending =
            move |checking: bool| self.outcome.busy.get() && self.checking.get() == checking;
        view! {
            <Modal
                title={Signal::derive(move || public().title())}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={move |()| self.outcome.message.set(None)}
            >
                <fieldset class="stack-sm" disabled={move || self.outcome.busy.get()}>
                    {move || text_field(public().field(), self.hostname)}
                </fieldset>
                <p class="muted">
                    {move || public().audience()}
                    <code>
                        {move || {
                            let (path, example) = public().path_and_example();
                            let hostname = self.hostname.get().trim().to_lowercase();
                            let preview = if hostname.is_empty() { example } else { &hostname };
                            format!("https://{preview}{path}")
                        }}
                    </code>
                    ". "
                    {move || public().dns()}
                </p>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <Show when={move || public() == Public::Webhooks}>
                        <button
                            type="button"
                            class="btn"
                            disabled={move || self.outcome.busy.get()}
                            on:click={move |_| self.check()}
                        >
                            {move || if sending(true) { "Checking…" } else { "Check" }}
                        </button>
                    </Show>
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get()}
                        on:click={move |_| self.save(public())}
                    >
                        {move || if sending(false) { "Saving…" } else { "Save and restart" }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// Says the configuration file sets an address, when `pinned`.
fn configured(pinned: bool) -> Option<impl IntoView> {
    pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> })
}
