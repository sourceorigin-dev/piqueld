//! The public gateway and its optional private listener during onboarding.
use super::{Client, OnboardingStep, Tone, Wizard, tailnet};
use leptos::prelude::*;
use piqueld_client::setup::SetupRouteChange;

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

    /// Choose how to serve public routes, then optionally start the apps node.
    pub(super) fn routes_step(self) -> impl IntoView {
        let choice = RwSignal::new(None);
        view! {
            <h2>"Routes"</h2>
            <p class="hint">"Choose how public traffic reaches the gateway, or skip this step and configure it later in Settings."</p>
            {move || {
                let routes = self.status.with(|status| status.routes.clone());
                let mode = if routes.tunnel { SetupRouteChange::Tunnel } else { SetupRouteChange::Ports };
                let current = if routes.tunnel { "Cloudflare Tunnel" } else { "Ports 80 and 443" };
                if routes.gateway.pinned || routes.gateway.enabled {
                    return view! {
                        <div class="stack-sm">
                            <h3>"Public routes"</h3>
                            <p>{if routes.gateway.enabled { current } else { "Off" }}</p>
                            {if routes.gateway.pinned {
                                view! { <p class="hint">"Set in the configuration file."</p> }.into_any()
                            } else {
                                view! {
                                    <div class="btn-group">
                                        <button type="button" class="btn btn-sm" on:click={move |_| {
                                            choice.set(None);
                                            self.change_routes(SetupRouteChange::Off);
                                        }}>"Turn off gateway"</button>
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
                        {move || choice.get().map(|selected| {
                            if selected == mode {
                                view! {
                                    <div class="btn-group">
                                        <button type="button" class="btn btn-sm btn-primary" on:click={move |_| self.change_routes(mode)}>
                                            {if routes.tunnel { "Enable Cloudflare Tunnel" } else { "Open ports 80 and 443" }}
                                        </button>
                                    </div>
                                }.into_any()
                            } else if routes.tunnel {
                                Tone::Neutral.notice("To use host ports, disable [ingress.tunnel] in the configuration file and restart piqueld. Reopen your setup link and return to Routes.")
                            } else {
                                Tone::Neutral.notice(view! {
                                    <p>
                                        "Follow the "
                                        <a href="https://docs.piqueld.dev/user/networking/cloudflare.html#serve-public-routes-through-a-cloudflare-tunnel"
                                            target="_blank" rel="noopener noreferrer">"Cloudflare Tunnel guide"</a>
                                        " to create the tunnel. With systemd, pass its JSON file through LoadCredential= and use the credential name for credentials_file in [ingress.tunnel]. Set enabled = true, restart piqueld, then reopen your setup link and return to Routes."
                                    </p>
                                })
                            }
                        })}
                    </div>
                }.into_any()
            }}
            {self.private_routes()}
            <div class="onboarding-actions">
                <button type="button" class="btn" on:click={move |_| self.go(OnboardingStep::Dns)}>"Back"</button>
                <div class="onboarding-actions-end">
                    <button type="button" class="btn btn-primary" on:click={move |_| self.go(OnboardingStep::Address)}>
                        {move || if self.status.with(|status| status.routes.gateway.enabled) { "Continue" } else { "Skip for now" }}
                    </button>
                </div>
            </div>
        }
    }

    /// Enable the private gateway listener and show the apps node login.
    fn private_routes(self) -> impl IntoView {
        view! {
            <section class="onboarding-subsection" aria-labelledby="private-heading">
                <h3 id="private-heading">"Private routes"</h3>
                <p class="hint">"The gateway uses a separate device on your tailnet, the apps node, to serve private domains."</p>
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
                                        <button type="button" class="btn btn-sm" disabled={!enabled && !routes.gateway.enabled}
                                            on:click={move |_| self.change_routes(SetupRouteChange::Private { enabled: !enabled })}>
                                            {if enabled { "Turn off private routes" } else { "Enable private routes" }}
                                        </button>
                                    </div>
                                }.into_any()
                            }}
                            {if !routes.gateway.enabled {
                                Some(Tone::Neutral.notice(if routes.gateway.pinned { "Enable the gateway in the configuration file first." } else if enabled { "The apps node starts when you enable the gateway." } else { "Enable the public gateway first." }))
                            } else if !enabled {
                                None
                            } else if routes.private_ready {
                                Some(Tone::Ok.notice("The apps node is connected."))
                            } else if let Some(url) = routes.login_url {
                                Some(tailnet::login_notice(url, "Log in the apps node", "Sign in to Tailscale and approve the apps node if required."))
                            } else if let Some(message) = routes.private_message {
                                Some(Tone::Warn.notice(message))
                            } else {
                                Some(Tone::Pending.notice("Waiting for the apps node and gateway…"))
                            }}
                        </div>
                    }
                }}
            </section>
        }
    }
}
