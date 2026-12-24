//! Where the owner will open piqueld: its localhost address, their tailnet, or
//! their own domain on it.
use super::super::ui::{guide, text_field};
use super::Wizard;
use leptos::prelude::*;
use piqueld_client::{Hostname, setup::SetupGoal, system::TailnetHostname};

/// The address picked before its name, if any, is checked.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Choice {
    /// piqueld's localhost listener.
    Localhost,
    /// piqueld's own tailnet node.
    Tailscale,
    /// A hostname in a DNS provider's zone, private on the tailnet.
    Domain,
}

impl Wizard {
    /// Offers the three addresses, with what each needs, and guides toward
    /// the one chosen.
    pub(super) fn choose_view(self) -> impl IntoView {
        let choice = RwSignal::new(None::<Choice>);
        let node = RwSignal::new("piqueld".to_owned());
        let hostname = RwSignal::new(String::new());
        let status = self.status.get_untracked();
        let localhost = status.localhost.clone().map_or_else(
            || "Needs server.listen_mode = \"localhost\" in the configuration file.".to_owned(),
            |url| format!("{url}, on the host or through an SSH port forward."),
        );
        let tailnet = &status.tailnet;
        let connected = tailnet.enabled;
        let turned_off = tailnet.turned_off();
        let tailscale = match &tailnet.url {
            Some(url) => format!("piqueld's tailnet node serves {url}."),
            None if connected => "Uses piqueld's tailnet node, which is connecting.".to_owned(),
            None if turned_off => "The configuration file turns piqueld's tailnet node off. Remove tailscale.enabled = false from it and restart piqueld first.".to_owned(),
            None => "piqueld joins your tailnet as its own device and serves HTTPS. You approve it in Tailscale.".to_owned(),
        };
        let submit = move |_| {
            let goal = match choice.get_untracked() {
                Some(Choice::Localhost) => SetupGoal::Localhost,
                Some(Choice::Tailscale) if connected => SetupGoal::Tailscale { hostname: None },
                Some(Choice::Tailscale) => {
                    match TailnetHostname::parse(node.get_untracked().trim()) {
                        Ok(name) => SetupGoal::Tailscale {
                            hostname: Some(name),
                        },
                        Err(error) => {
                            self.error.set(format!("Node name: {error}"));
                            return;
                        }
                    }
                }
                Some(Choice::Domain) => {
                    match Hostname::parse_canonical(hostname.get_untracked().trim()) {
                        Ok(hostname) => SetupGoal::Domain { hostname },
                        Err(error) => {
                            self.error.set(format!("Dashboard hostname: {error}"));
                            return;
                        }
                    }
                }
                None => return,
            };
            self.guide(goal);
        };
        let option = move |value: Choice, title: &'static str, note: String| {
            view! {
                <label class="address-choice">
                    <span class="address-choice-head">
                        <input
                            type="radio"
                            name="dashboard-address"
                            prop:checked={move || choice.get() == Some(value)}
                            on:change={move |_| choice.set(Some(value))}
                        />
                        {title}
                    </span>
                    <span class="address-choice-note">{note}</span>
                </label>
            }
        };
        view! {
            <h2>"Where will you open piqueld?"</h2>
            <p class="hint">
                "Your passkey works only at the address you create it on, so pick the one you will keep using. Nothing is published on the internet. "
                {guide("getting-started/first-account", "Onboarding guide")}
            </p>
            <fieldset disabled={move || self.busy.get()}>
                <div class="address-choices" role="radiogroup" aria-label="Dashboard address">
                    {option(Choice::Localhost, "No domain", localhost)}
                    {option(Choice::Tailscale, "Your tailnet", tailscale)}
                    {option(
                        Choice::Domain,
                        "Your own domain",
                        "A hostname such as dashboard.example.com, served privately on your tailnet. Needs a Cloudflare or OVH account for its zone.".to_owned(),
                    )}
                </div>
                {move || match choice.get() {
                    Some(Choice::Tailscale) if !connected && !turned_off => Some(view! {
                        <div class="onboarding-subsection">
                            {text_field("Node name", node)}
                            <p class="hint">
                                "Shows up on your tailnet as "
                                <code>{move || format!("{}.<tailnet>.ts.net", node.get().trim())}</code>
                                "."
                            </p>
                        </div>
                    }.into_any()),
                    Some(Choice::Domain) => Some(view! {
                        <div class="onboarding-subsection">
                            <label class="field">
                                <span>"Dashboard hostname"</span>
                                <input
                                    type="text"
                                    placeholder="dashboard.example.com"
                                    autocomplete="off"
                                    spellcheck="false"
                                    prop:value={move || hostname.get()}
                                    on:input={move |event| hostname.set(event_target_value(&event))}
                                />
                            </label>
                        </div>
                    }.into_any()),
                    _ => None,
                }}
                <div class="onboarding-actions">
                    <div class="onboarding-actions-end">
                        <button
                            type="button"
                            class="btn btn-primary"
                            disabled={move || choice.get().is_none()}
                            on:click={submit}
                        >
                            "Continue"
                        </button>
                    </div>
                </div>
            </fieldset>
        }
    }
}
