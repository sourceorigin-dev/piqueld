//! Cloudflare Tunnel setup in Settings.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        CloudflareAccount, DnsProviderName, DnsProviders, PublicTraffic, TunnelChange, TunnelOwner,
        TunnelSource, TunnelState, TunnelStatus,
    },
};

/// Where to send the selection of a tunnel to create or import.
#[derive(Clone, Copy)]
struct Setup {
    /// Creates or imports a tunnel.
    submit: Callback<TunnelChange>,
}

impl Setup {
    /// Offers the named Cloudflare providers or an existing locally managed tunnel.
    fn form(self, providers: &DnsProviders) -> AnyView {
        let accounts = providers.cloudflare();
        let import = RwSignal::new(false);
        let create = if accounts.is_empty() {
            view! {
                <p class="hint">"To create a tunnel, add a Cloudflare DNS provider with Cloudflare Tunnel Edit on the account that owns your zones. To use one from the configuration file, set its "<code>"name"</code>" there and restart piqueld."</p>
            }.into_any()
        } else {
            self.providers(accounts)
        };
        view! {
            <div class="stack-sm">
                <p class="hint">"Cloudflare handles HTTPS for every public route. Switching to a tunnel closes ports 80 and 443 and all granted TCP listeners on this host."</p>
                <div class="btn-group">
                    <button class="btn btn-ghost btn-sm" type="button"
                        on:click={move |_| import.update(|active| *active = !*active)}>
                        {move || if import.get() { "Use a DNS provider" } else { "Import an existing tunnel" }}
                    </button>
                </div>
                <div hidden={move || import.get()}><div class="stack-sm">{create}</div></div>
                <Show when={move || import.get()}>{move || self.import()}</Show>
            </div>
        }.into_any()
    }

    /// Lists accounts when the selected DNS provider changes. Each provider
    /// comes with whether piqueld manages its route records.
    fn providers(self, providers: Vec<(DnsProviderName, bool)>) -> AnyView {
        let current = RwSignal::new(providers.first().cloned());
        let choices = providers
            .iter()
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>();
        view! {
            <label class="field">
                <span>"Cloudflare DNS provider"</span>
                <select on:change={move |event| {
                    let name = event_target_value(&event);
                    current.set(providers.iter().find(|(provider, _)| provider.as_str() == name).cloned());
                }}>
                    {choices.into_iter().map(|name| {
                        view! { <option>{name}</option> }
                    }).collect_view()}
                </select>
            </label>
            <p class="hint">"The token needs Account → Cloudflare Tunnel → Edit. Zone access alone is enough to list accounts."</p>
            {move || current.get().map(|(provider, managed)| self.lookup(provider, managed))}
        }.into_any()
    }

    /// Loads the accounts for one provider and shows its creation form.
    fn lookup(self, provider: DnsProviderName, managed: bool) -> impl IntoView {
        let name = provider.clone();
        let accounts = LocalResource::new(move || {
            let name = name.clone();
            async move {
                Client::browser()
                    .tunnel_accounts(name.as_str())
                    .await
                    .user_error()
                    .map(|list| list.accounts)
            }
        });
        loaded(
            accounts,
            "Looking up Cloudflare accounts…",
            move |owners| self.accounts(&provider, managed, owners),
        )
    }

    /// Preselects a single owner and asks before choosing among several.
    fn accounts(
        self,
        provider: &DnsProviderName,
        managed: bool,
        accounts: Vec<CloudflareAccount>,
    ) -> AnyView {
        let initial = match accounts.as_slice() {
            [] => {
                return Tone::Warn
                    .notice("No accounts found. Check the token's zone access in DNS providers.");
            }
            [account] => account.id.clone(),
            _ => String::new(),
        };
        let account = RwSignal::new(initial);
        let name = RwSignal::new("piqueld".to_owned());
        let provider_name = provider.clone();
        let submit = move |_| {
            self.submit.run(TunnelChange::Create {
                owner: TunnelOwner {
                    provider: provider_name.clone(),
                    account_id: account.get_untracked(),
                    name: name.get_untracked().trim().to_owned(),
                },
            });
        };
        view! {
            <label class="field">
                <span>"Cloudflare account"</span>
                <select on:change={move |event| account.set(event_target_value(&event))}>
                    {(accounts.len() > 1).then(|| view! { <option value="">"Choose an account"</option> })}
                    {accounts.into_iter().map(|a| view! { <option value={a.id}>{a.name}</option> }).collect_view()}
                </select>
            </label>
            {text_field("Tunnel name", name)}
            <p class="hint">{if managed {
                "piqueld will create proxied CNAME records for public routes in this provider’s zones."
            } else {
                "Route records are manual. Enable them in DNS providers or point each public hostname at the tunnel yourself."
            }}</p>
            <div class="btn-group">
                <button type="button" class="btn btn-primary btn-sm"
                    disabled={move || account.get().is_empty() || name.with(|name| name.trim().is_empty())}
                    on:click={submit}>"Create and connect tunnel"</button>
            </div>
        }.into_any()
    }

    /// Accepts the connector JSON without rendering it as visible text.
    fn import(self) -> impl IntoView {
        let credentials = RwSignal::new(String::new());
        view! {
            <label class="field">
                <span>"Tunnel credentials JSON"</span>
                <input type="password" autocomplete="off" prop:value={move || credentials.get()}
                    on:input={move |event| credentials.set(event_target_value(&event))} />
            </label>
            <p class="hint">"Paste the contents of a locally managed tunnel’s JSON file. piqueld stores the credentials encrypted."</p>
            <div class="btn-group">
                <button type="button" class="btn btn-sm btn-primary"
                    disabled={move || credentials.with(|value| value.trim().is_empty())}
                    on:click={move |_| {
                        self.submit.run(TunnelChange::Import { credentials: credentials.get_untracked() });
                        credentials.set(String::new());
                    }}>"Import and connect"</button>
            </div>
        }
    }
}

/// Redacted connection state and the DNS record target.
pub(super) fn status(tunnel: &TunnelStatus) -> AnyView {
    let tone = if tunnel.connected {
        Tone::Ok
    } else {
        Tone::Neutral
    };
    view! {
        <div class="stack-sm">
            {tone.notice(tunnel.message.clone())}
            <p class="hint">
                {tunnel.owner.as_ref().map(|o| format!("{} · {} · ",o.name, o.provider))}
                {if tunnel.selected {
                    view! { "Proxied CNAME to "<code>{format!("{}.cfargotunnel.com",tunnel.id)}</code> }.into_any()
                } else {
                    view! { "Saved tunnel "<code>{tunnel.id.clone()}</code> }.into_any()
                }}
            </p>
        </div>
    }
    .into_any()
}

/// Controls for the installation's public connector.
#[component]
pub(super) fn Tunnel() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().tunnel_state().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        opened: RwSignal::new(false),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header><div>
                <h3>"Cloudflare Tunnel"</h3>
                <p>"Receive public traffic over an outbound connection without opening host ports."</p>
            </div></header>
            <div class="stack-sm">
                {move || (!card.opened.get()).then(|| card.notice())}
                {loaded(data, "Loading Cloudflare Tunnel…", move |state| card.body(&state))}
            </div>
            <Modal title="Connect Cloudflare Tunnel" opened={card.opened} busy={card.outcome.busy}
                on_close={move |()| card.outcome.message.set(None)}>
                <Show when={move || card.opened.get()}>
                    <fieldset disabled={move || card.outcome.busy.get()}>
                        {move || card.setup()}
                    </fieldset>
                    {move || card.notice()}
                </Show>
            </Modal>
        </section>
    }
}

/// The Settings card and its connection dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reload the connector after a change.
    refresh: Refresh,
    /// Last action and pending state.
    outcome: Outcome,
    /// Whether to show setup.
    opened: RwSignal<bool>,
    /// Access to change public routes.
    manage: Signal<bool>,
}

impl Card {
    /// The last operation's result.
    fn notice(self) -> Option<AnyView> {
        self.outcome
            .message
            .get()
            .map(|(tone, message)| tone.notice(message))
    }

    /// Fetches the latest providers only when the user opens the dialog.
    fn setup(self) -> impl IntoView {
        let providers =
            LocalResource::new(
                || async move { Client::browser().dns_providers().await.user_error() },
            );
        let setup = Setup {
            submit: Callback::new(move |change| self.change(change)),
        };
        loaded(providers, "Loading DNS providers…", move |providers| {
            setup.form(&providers)
        })
    }

    /// Opens a fresh setup dialog.
    fn open(self) {
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Applies one change and refreshes the gateway state.
    fn change(self, change: TunnelChange) {
        self.outcome.run(
            async move { Client::browser().change_tunnel(&change).await },
            move |_| {
                self.opened.set(false);
                "Saved. piqueld is applying the change.".into()
            },
            self.refresh,
        );
    }

    /// Confirms turning public traffic off. Private traffic is unchanged.
    fn stop(self) {
        confirm(
            "Turn off public traffic",
            "Stop serving public routes? Private routes keep running, and the tunnel stays saved.",
            move || {
                self.outcome.run(
                    async move {
                        Client::browser()
                            .put_setting("ingress.public", false.into())
                            .await
                    },
                    |_| "Public traffic turned off.".into(),
                    self.refresh,
                );
            },
        );
    }

    /// Displays the connector or offers setup if public traffic can start.
    fn body(self, state: &TunnelState) -> AnyView {
        let editable = self.manage.get();
        let blocked = state.public.pinned && !state.public.enabled;
        let off =
            || Tone::Neutral.notice("The configuration file turns the Cloudflare Tunnel off.");
        let Some(tunnel) = &state.tunnel else {
            if blocked {
                return Tone::Neutral.notice(if state.off {
                    "Public traffic and the Cloudflare Tunnel are off in the configuration file."
                } else {
                    "Public traffic is off in the configuration file."
                });
            }
            return view! {
                <p class="hint">{if state.public.enabled {
                    "Public routes use ports 80 and 443."
                } else {
                    "Public traffic is off."
                }}</p>
                {if state.off {
                    Some(off())
                } else {
                    editable.then(|| view! {
                        <div class="btn-group">
                            <button class="btn btn-primary btn-sm" type="button" on:click={move |_| self.open()}>"Connect tunnel"</button>
                        </div>
                    }.into_any())
                }}
            }.into_any();
        };
        let details = status(tunnel);
        let actions = if tunnel.source == TunnelSource::Configured {
            view! {
                {Tone::Neutral.notice("Tunnel credentials are set in the configuration file.")}
                {state.overridden.as_ref().map(|saved| self.overridden(saved.id.clone(), editable))}
            }
            .into_any()
        } else if editable {
            self.actions(state, tunnel, blocked)
        } else {
            ().into_any()
        };
        let explained = tunnel.selected || tunnel.source == TunnelSource::Missing;
        view! { {details} {(state.off && !explained).then(off)} {actions} }.into_any()
    }

    /// The saved tunnel `id` the configuration file overrides, which an
    /// `editable` card can forget.
    fn overridden(self, id: String, editable: bool) -> impl IntoView {
        view! {
            <p class="hint">
                "Saved tunnel "<code>{id.clone()}</code>" is unused while the configuration file sets one."
            </p>
            {editable.then(|| view! {
                <div class="btn-group">
                    <button class="btn btn-sm" type="button" disabled={move || self.outcome.busy.get()} on:click={move |_| {
                        let id = id.clone();
                        confirm("Forget saved tunnel", format!("Remove credentials for {id} from piqueld? It stays in Cloudflare, and the configured tunnel is unchanged. If the configuration file later stops setting a tunnel, public routes use ports 80 and 443 while public traffic is on."), move || self.change(TunnelChange::Forget { id }));
                    }}>"Forget saved tunnel"</button>
                </div>
            })}
        }
    }

    /// Shows the available actions for `tunnel`, the one `state` displays:
    /// none that connects one while `state` is off, or public traffic is
    /// `blocked`.
    fn actions(self, state: &TunnelState, tunnel: &TunnelStatus, blocked: bool) -> AnyView {
        let active = state.mode == PublicTraffic::Tunnel;
        let connectable = !blocked && !state.off;
        let id = tunnel.id.clone();
        let ports = id.clone();
        let forget = id.clone();
        let delete = id.clone();
        let busy = move || self.outcome.busy.get();
        view! {
            <div class="btn-group">
                {(connectable && tunnel.source == TunnelSource::Missing).then(|| view! {
                    <button class="btn btn-sm btn-primary" type="button" disabled={busy}
                        on:click={move |_| self.open()}>"Replace tunnel"</button>
                })}
                {(connectable && tunnel.source == TunnelSource::Stored && !tunnel.connected).then(|| view! {
                    <button class="btn btn-sm" type="button" disabled={busy}
                        on:click={move |_| self.change(TunnelChange::Connect { id: id.clone() })}>
                        {if active { "Retry connection" } else { "Connect tunnel" }}
                    </button>
                })}
                {(active && !state.public.pinned).then(|| view! {
                    <button class="btn btn-sm" type="button" disabled={busy} on:click={move |_| self.stop()}>"Turn off public traffic"</button>
                })}
                {(tunnel.selected && !blocked).then(|| view! {
                    <button class="btn btn-sm" type="button" disabled={busy} on:click={move |_| {
                        let id = ports.clone();
                        confirm("Open ports 80 and 443", "Publish public routes and activate granted TCP ports on this host? The tunnel stays saved.", move || self.change(TunnelChange::Ports { id }));
                    }}>"Switch to ports 80 and 443"</button>
                })}
                {(!active).then(|| view! {
                    <button class="btn btn-sm" type="button" disabled={busy} on:click={move |_| {
                        let id = forget.clone();
                        confirm("Forget tunnel", format!("Remove credentials for {id} from piqueld? The tunnel stays in Cloudflare."), move || self.change(TunnelChange::Forget { id }));
                    }}>"Forget tunnel"</button>
                })}
                {(!active && tunnel.owner.is_some()).then(|| view! {
                    <button class="btn btn-sm btn-danger" type="button" disabled={busy} on:click={move |_| {
                        let id = delete.clone();
                        confirm("Delete tunnel", format!("Permanently delete {id} in Cloudflare and remove the saved credentials?"), move || self.change(TunnelChange::Delete { id }));
                    }}>"Delete in Cloudflare"</button>
                })}
            </div>
        }.into_any()
    }
}
