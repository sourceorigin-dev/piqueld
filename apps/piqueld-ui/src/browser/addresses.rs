//! The addresses card on `/settings`: where piqueld serves the dashboard and
//! its MCP endpoint, and the dialog setting the public MCP hostname.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client, Hostname,
    access::{GlobalPermission, Permission},
    system::{Addresses, AddressesChange, McpHostnameRequest},
};

/// The path of the MCP endpoint on each address serving it.
const MCP_PATH: &str = "/api/v1/mcp";

/// The dashboard's address and MCP endpoints, with buttons to set, change and
/// remove the public MCP hostname for accounts with `settings:manage`. While
/// the configuration file sets the hostname, it says so and offers no changes.
#[component]
pub(super) fn Addresses() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().addresses().await.user_error() }
    });
    let addresses = Signal::derive(move || match data.get() {
        Some(Ok(addresses)) => Some(addresses),
        _ => None,
    });
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        hostname: RwSignal::new(String::new()),
        opened: RwSignal::new(false),
    };
    let changeable = move || {
        manage.get()
            && addresses.with(|addresses| {
                addresses
                    .as_ref()
                    .is_some_and(|addresses| !addresses.mcp_hostname_pinned())
            })
    };
    let current = move || {
        addresses.with(|addresses| {
            addresses
                .as_ref()
                .and_then(|addresses| addresses.mcp_hostname.clone())
        })
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Addresses"</h3>
                    <p>
                        "Where piqueld serves the dashboard and its MCP endpoint. A change restarts piqueld to apply it."
                    </p>
                </div>
                <Show when={changeable}>
                    <span class="btn-group btn-group-end">
                        <Show
                            when={move || current().is_some()}
                            fallback={move || {
                                view! {
                                    <button
                                        type="button"
                                        class="btn btn-sm btn-primary"
                                        disabled={move || card.outcome.busy.get()}
                                        on:click={move |_| card.edit(None)}
                                    >
                                        "Set MCP hostname"
                                    </button>
                                }
                            }}
                        >
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={move || card.outcome.busy.get()}
                                on:click={move |_| card.edit(current())}
                            >
                                "Change MCP hostname"
                            </button>
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={move || card.outcome.busy.get()}
                                on:click={move |_| card.remove()}
                            >
                                "Remove"
                            </button>
                        </Show>
                    </span>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the addresses…", |addresses| body(&addresses))}
            </div>
            {card.dialog()}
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
}

impl Card {
    /// Opens the dialog on the current hostname, if any.
    fn edit(self, hostname: Option<Hostname>) {
        self.hostname
            .set(hostname.map_or_default(|hostname| hostname.to_string()));
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Sets the dialog's hostname, closing it once the daemon accepted it. An
    /// invalid hostname is refused before sending.
    fn save(self) {
        match Hostname::parse_canonical(self.hostname.get_untracked().trim()) {
            Ok(hostname) => self.outcome.run(
                async move {
                    Client::browser()
                        .set_mcp_hostname(&McpHostnameRequest { hostname })
                        .await
                },
                move |change| {
                    self.opened.set(false);
                    applied(&change)
                },
                self.refresh,
            ),
            Err(error) => self
                .outcome
                .message
                .set(Some((Tone::Bad, error.to_string()))),
        }
    }

    /// Asks, then removes the public MCP hostname.
    fn remove(self) {
        confirm(
            "Remove",
            "Remove the public MCP hostname? piqueld restarts, and agents connected through it, such as claude.ai, stop reaching it.",
            move || {
                self.outcome.run(
                    async move { Client::browser().remove_mcp_hostname().await },
                    |change| applied(&change),
                    self.refresh,
                );
            },
        );
    }

    /// The dialog setting the public MCP hostname. It stays open on a
    /// refusal, showing why.
    fn dialog(self) -> impl IntoView {
        view! {
            <Modal
                title="Public MCP hostname"
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={move |()| self.outcome.message.set(None)}
            >
                {text_field("MCP hostname", self.hostname)}
                <p class="muted">
                    "Agents on the internet connect to "
                    <code>
                        {move || {
                            let hostname = self.hostname.get().trim().to_lowercase();
                            let preview = if hostname.is_empty() { "mcp.example.com" } else { &hostname };
                            format!("https://{preview}{MCP_PATH}")
                        }}
                    </code>
                    ". Point its DNS record at this server first."
                </p>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get()}
                        on:click={move |_| self.save()}
                    >
                        {move || if self.outcome.busy.get() { "Saving…" } else { "Save and restart" }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// What a change did: piqueld restarting to apply it, or nothing.
fn applied(change: &AddressesChange) -> String {
    if change.restart {
        "Saved. piqueld is restarting to apply it.".into()
    } else {
        "Nothing changed.".into()
    }
}

/// The dashboard's address, the MCP endpoint on it, and the public MCP
/// endpoint, if any.
fn body(addresses: &Addresses) -> AnyView {
    let dashboard = addresses.public_url.clone();
    let configured = |pinned: bool| {
        pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> })
    };
    let public = addresses.mcp_hostname.as_ref().map_or_else(
        || view! { <span class="muted">"None"</span> }.into_any(),
        |hostname| view! { <code>{format!("https://{hostname}{MCP_PATH}")}</code> }.into_any(),
    );
    let hint = addresses.mcp_hostname.is_none().then(|| {
        Tone::Info.notice(
            "Agents hosted on the internet, such as claude.ai, need a public MCP endpoint. Set an MCP hostname whose DNS record points at this server.",
        )
    });
    view! {
        <dl class="kv">
            <dt>"Dashboard"</dt>
            <dd>
                <a href={dashboard.clone()} target="_blank" rel="noopener noreferrer">
                    {dashboard.clone()}
                </a>
                {configured(addresses.public_url_pinned())}
            </dd>
            <dt>"MCP endpoint"</dt>
            <dd>
                <code>{format!("{dashboard}{MCP_PATH}")}</code>
            </dd>
            <dt>"Public MCP endpoint"</dt>
            <dd>{public} {configured(addresses.mcp_hostname_pinned())}</dd>
        </dl>
        {hint}
    }
    .into_any()
}
