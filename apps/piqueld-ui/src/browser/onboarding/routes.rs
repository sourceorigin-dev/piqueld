//! Public and private traffic during onboarding, each on or off on its own.
use super::super::{ClientErrorExt, tunnel};
use super::{Client, OnboardingStep, Tone, Wizard, tailnet};
use leptos::prelude::*;
use piqueld_client::setup::{PublicTraffic, SetupRouteChange};
use piqueld_client::system::{TunnelChange, TunnelSource, TunnelStatus};

impl Wizard {
    /// Applies a route change immediately, keeping the step open for login.
    fn change_routes(self, change: SetupRouteChange) {
        self.run(async move {
            let routes = Client::browser()
                .setup_set_routes(&change)
                .await
                .map_err(|error| error.to_string())?;
            self.status.try_update(|status| status.routes = routes);
            Ok(())
        });
    }

    /// Re-reads public traffic and the attached connector after a tunnel change.
    fn change_tunnel(self, change: TunnelChange) {
        self.run(async move {
            Client::browser()
                .setup_change_tunnel(&change)
                .await
                .map_err(|error| error.user_message())?;
            self.reload().await
        });
    }

    /// The action that turns public traffic on in the chosen mode.
    fn public_action(self, choice: SetupRouteChange, saved: Option<&TunnelStatus>) -> AnyView {
        let ports = choice == SetupRouteChange::Ports;
        let change = match saved {
            None
            | Some(TunnelStatus {
                source: TunnelSource::Missing,
                ..
            }) if !ports => {
                let setup = tunnel::Setup {
                    dns: Some(Callback::new(move |()| self.go(OnboardingStep::Dns))),
                    submit: Callback::new(move |change| self.change_tunnel(change)),
                };
                return setup.form(
                    self.status
                        .with_untracked(|status| status.dns_providers.clone()),
                );
            }
            Some(tunnel) if ports && tunnel.source == TunnelSource::Configured => {
                return Tone::Neutral.notice("Cloudflare Tunnel is set in the configuration file.");
            }
            Some(tunnel) if ports && tunnel.selected => Some(TunnelChange::Ports {
                id: tunnel.id.clone(),
            }),
            Some(tunnel) if !ports && tunnel.source != TunnelSource::Configured => {
                Some(TunnelChange::Connect {
                    id: tunnel.id.clone(),
                })
            }
            _ => None,
        };
        view! {
            {saved.filter(|_| !ports).map(tunnel::status)}
            <div class="btn-group">
                <button type="button" class="btn btn-sm btn-primary" on:click={move |_| {
                    if let Some(change) = change.clone() {
                        self.change_tunnel(change);
                    } else {
                        self.change_routes(choice);
                    }
                }}>
                    {if ports { "Open ports 80 and 443" } else { "Enable Cloudflare Tunnel" }}
                </button>
            </div>
        }
        .into_any()
    }

    /// Choose how to serve public routes and whether to serve private ones.
    pub(super) fn routes_step(self) -> impl IntoView {
        let choice = RwSignal::new(None);
        let public = Memo::new(move |_| {
            self.status.with(|status| {
                (
                    status.routes.public,
                    status.routes.mode,
                    status.routes.cloudflare.clone(),
                )
            })
        });
        view! {
            <h2>"Routes"</h2>
            <p class="hint">"Public and private routes are independent: turn on either, both, or skip this step and decide later in Settings."</p>
            {move || {
                let (switch, mode, saved) = public.get();
                let active = saved.as_ref().filter(|_| mode == PublicTraffic::Tunnel);
                let current = match mode {
                    PublicTraffic::Off => "Off",
                    PublicTraffic::Direct => "Ports 80 and 443",
                    PublicTraffic::Tunnel => "Cloudflare Tunnel",
                };
                if switch.pinned || switch.enabled {
                    return view! {
                        <div class="stack-sm">
                            <h3>"Public routes"</h3>
                            <p>{current}</p>
                            {active.map(tunnel::status)}
                            {if switch.pinned {
                                view! { <p class="hint">"Set in the configuration file."</p> }.into_any()
                            } else {
                                view! {
                                    <div class="btn-group">
                                        <button type="button" class="btn btn-sm" on:click={move |_| {
                                            choice.set(None);
                                            self.change_routes(SetupRouteChange::Off);
                                        }}>"Turn off public routes"</button>
                                    </div>
                                }.into_any()
                            }}
                        </div>
                    }.into_any();
                }
                view! {
                    <div class="stack-sm">
                        <h3>"Public routes"</h3>
                        <div class="address-choices" role="radiogroup" aria-label="Public routes">
                            {[
                                (SetupRouteChange::Ports, "Ports 80 and 443", "Listen for HTTP and HTTPS on this host."),
                                (SetupRouteChange::Tunnel, "Cloudflare Tunnel", "Use an outbound connection and leave both ports closed."),
                            ].map(|(value, title, description)| view! {
                                <label class="address-choice">
                                    <span class="address-choice-head">
                                        <input type="radio" name="public-route"
                                            prop:checked={move || choice.get() == Some(value)}
                                            on:change={move |_| choice.set(Some(value))}
                                        />
                                        {title}
                                    </span>
                                    <span class="address-choice-note">{description}</span>
                                </label>
                            })}
                        </div>
                        {move || choice.get().map(|selected| self.public_action(selected, saved.as_ref()))}
                    </div>
                }.into_any()
            }}
            {self.private_routes()}
            <div class="onboarding-actions">
                <button type="button" class="btn" on:click={move |_| self.go(OnboardingStep::Dns)}>"Back"</button>
                <div class="onboarding-actions-end">
                    <button type="button" class="btn btn-primary" on:click={move |_| self.go(OnboardingStep::Address)}>
                        {move || if self.status.with(|status| status.routes.public.enabled || status.routes.private.enabled) { "Continue" } else { "Skip for now" }}
                    </button>
                </div>
            </div>
        }
    }

    /// Turn private traffic on and show the apps node login.
    fn private_routes(self) -> impl IntoView {
        view! {
            <section class="onboarding-subsection" aria-labelledby="private-heading">
                <h3 id="private-heading">"Private routes"</h3>
                <p class="hint">"A separate device on your tailnet, the apps node, serves private domains, with or without public routes."</p>
                {move || {
                    let routes = self.status.with(|status| status.routes.clone());
                    let enabled = routes.private.enabled;
                    view! {
                        <div class="stack-sm">
                            {if routes.private.pinned {
                                view! { <p class="hint">{if enabled { "Enabled in the configuration file." } else { "Disabled in the configuration file." }}</p> }.into_any()
                            } else {
                                view! {
                                    <div class="btn-group">
                                        <button type="button" class="btn btn-sm"
                                            on:click={move |_| self.change_routes(SetupRouteChange::Private { enabled: !enabled })}>
                                            {if enabled { "Turn off private routes" } else { "Enable private routes" }}
                                        </button>
                                    </div>
                                }.into_any()
                            }}
                            {if !enabled {
                                None
                            } else if routes.private_ready {
                                Some(Tone::Ok.notice("The apps node is connected."))
                            } else if let Some(url) = routes.login_url {
                                Some(tailnet::login_notice(url, "Log in the apps node", "Sign in to Tailscale and approve the apps node if required."))
                            } else if let Some(message) = routes.private_message {
                                Some(Tone::Warn.notice(message))
                            } else {
                                Some(Tone::Pending.notice("Waiting for the apps node…"))
                            }}
                        </div>
                    }
                }}
            </section>
        }
    }
}
