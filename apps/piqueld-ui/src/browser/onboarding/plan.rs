//! The steps piqueld's setup plan says remain to reach the chosen address,
//! and the control for the next one: a step piqueld takes itself, a login
//! to approve, a DNS provider to add, a setting the configuration file pins,
//! or the first account once the address is ready.
use super::super::dns::DnsProviderForm;
use super::super::tailnet;
use super::super::ui::{Tone, guide, loading, status_row};
use super::{AccountForm, Wizard};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    setup::{SetupGoal, SetupPlan, SetupStep, SetupStepId},
    system::{CheckAction, CheckState},
};

impl Wizard {
    /// The plan toward `goal`, or toward the inferred address when `None`,
    /// and a way back to choosing unless the configuration file sets the
    /// address.
    pub(super) fn guide_view(self, goal: Option<&SetupGoal>) -> impl IntoView {
        let pinned = self
            .status
            .with_untracked(|status| status.addresses.public_url_pinned());
        let choosable = !pinned || goal.is_some();
        view! {
            {move || match self.plan.get() {
                None => loading("Checking what setup needs…"),
                Some(plan) => self.plan_view(&plan),
            }}
            {choosable.then(|| view! {
                <div class="onboarding-actions">
                    <button
                        type="button"
                        class="btn btn-ghost"
                        disabled={move || self.busy.get()}
                        on:click={move |_| self.choose()}
                    >
                        "Choose another address"
                    </button>
                </div>
            })}
        }
    }

    /// The address the plan works toward, its steps, and the next one's
    /// control.
    fn plan_view(self, plan: &SetupPlan) -> AnyView {
        let target = {
            let plan = plan.clone();
            move || self.target(&plan)
        };
        let domain = matches!(plan.goal, Some(SetupGoal::Domain { .. }));
        let manual_dns = move || {
            self.status.with(|status| {
                let addresses = &status.routes.private_addresses;
                (domain && !addresses.is_empty()).then(|| addresses.join(", "))
            })
        };
        let rows = plan
            .steps
            .iter()
            .filter(|step| step.id != SetupStepId::Account)
            .map(|step| status_row(step.id.label(), step.state, step.message.clone(), None))
            .collect_view();
        let next = plan.next().cloned();
        view! {
            <h2 class="onboarding-target">"Open piqueld at " <span>{target}</span></h2>
            <p class="hint">
                "piqueld checks each step against its configuration and takes the ones it can. "
                {match plan.goal {
                    Some(SetupGoal::Tailscale { .. }) => guide("networking/tailscale", "Tailscale guide"),
                    Some(SetupGoal::Domain { .. }) => guide("networking/private-routes", "Private routes guide"),
                    Some(SetupGoal::Localhost) | None => guide("getting-started/first-account", "Onboarding guide"),
                }}
            </p>
            <ul class="status-list onboarding-plan" aria-label="Setup steps">{rows}</ul>
            {move || manual_dns().map(|addresses| view! {
                <p class="hint">
                    "When the DNS provider doesn't manage records, point the hostname at "
                    <code>{addresses}</code>
                    " yourself."
                </p>
            })}
            <fieldset disabled={move || self.busy.get()}>
                {next.map(|step| self.step_action(step, plan.goal.clone()))}
            </fieldset>
        }
        .into_any()
    }

    /// The dashboard's address once the plan reaches its goal: where it is
    /// when it is there already, else where it moves to. Tracks the status.
    fn target(self, plan: &SetupPlan) -> String {
        let moved = plan
            .steps
            .iter()
            .any(|step| step.id == SetupStepId::Address && step.ready());
        if moved {
            return plan.url.clone();
        }
        self.status.with(|status| match &plan.goal {
            Some(SetupGoal::Localhost) => {
                status.localhost.clone().unwrap_or_else(|| plan.url.clone())
            }
            Some(SetupGoal::Tailscale { hostname }) => {
                status.tailnet.url.clone().unwrap_or_else(|| {
                    let name = status
                        .tailnet
                        .hostname
                        .as_ref()
                        .or(hostname.as_ref())
                        .map_or_else(|| "piqueld".to_owned(), ToString::to_string);
                    format!("https://{name}.<tailnet>.ts.net")
                })
            }
            Some(SetupGoal::Domain { hostname }) => format!("https://{hostname}"),
            None => plan.url.clone(),
        })
    }

    /// The control for the plan's next step, which moves the dashboard to
    /// the plan's `goal` when it is the address step.
    fn step_action(self, step: SetupStep, goal: Option<SetupGoal>) -> AnyView {
        if step.id == SetupStepId::Account {
            return view! { <AccountForm wizard={self} /> }.into_any();
        }
        let next = step.next_step.clone().map(|text| view! { <p>{text}</p> });
        if step.automatic {
            let label = match (step.id, step.state) {
                (SetupStepId::TailnetNode, CheckState::Blocked) => "Connect again",
                (SetupStepId::TailnetNode, _) => "Connect Tailscale",
                (SetupStepId::PrivateRoutes, _) => "Turn on private routes",
                (SetupStepId::Address, _) => "Move the dashboard",
                _ => "Continue",
            };
            return view! {
                <div class="onboarding-subsection">
                    <div class="hint">{next}</div>
                    <div class="form-actions">
                        <button type="button" class="btn btn-primary" on:click={move |_| match (step.id, &goal) { (SetupStepId::Address, Some(goal)) => self.move_dashboard(goal), _ => self.advance(step.id) }}>
                            {label}
                        </button>
                    </div>
                </div>
            }
            .into_any();
        }
        if let Some(url) = step.url {
            return view! {
                <div class="onboarding-subsection">
                    {tailnet::login_notice(
                        url,
                        "Approve in Tailscale",
                        "Sign in to Tailscale and approve the device. Setup goes on once it is approved.",
                    )}
                    <p class="hint" role="status">"Waiting for approval…"</p>
                </div>
            }
            .into_any();
        }
        if step.state != CheckState::Blocked {
            return view! {
                <div class="hint onboarding-subsection" role="status">
                    {next.unwrap_or_else(|| view! { <p>{"Waiting for piqueld…".to_owned()}</p> })}
                </div>
            }
            .into_any();
        }
        if step.id == SetupStepId::DnsZone
            && let Some(CheckAction::Command { command }) = step.action
        {
            return self.dns_form(step.next_step, command);
        }
        let action = step.action.and_then(|action| match action {
            CheckAction::Configure { key } => Some(
                view! {
                    <p>"Configuration file setting: " <code>{key}</code></p>
                }
                .into_any(),
            ),
            CheckAction::Command { command } => Some(
                view! {
                    <p>"On the host: " <code>{command}</code></p>
                }
                .into_any(),
            ),
            CheckAction::Restart | CheckAction::Other => None,
        });
        view! {
            <div class="onboarding-subsection">
                {(next.is_some() || action.is_some()).then(|| Tone::Warn.notice(view! { {next} {action} }))}
                {self.check_again()}
            </div>
        }
        .into_any()
    }

    /// Reads the plan again, such as after changing the configuration file.
    fn check_again(self) -> impl IntoView {
        view! {
            <div class="form-actions">
                <button type="button" class="btn btn-sm" on:click={move |_| self.run(self.reload())}>
                    "Check again"
                </button>
            </div>
        }
    }

    /// Stores a DNS provider account whose zone holds the dashboard's
    /// hostname, then reads the plan again; or, after `command` runs on the
    /// host, checks again.
    fn dns_form(self, next_step: Option<String>, command: String) -> AnyView {
        let form = DnsProviderForm::new();
        let save = move |_| {
            let (name, request) = match form.draft().request() {
                Ok(built) => built,
                Err(error) => {
                    self.error.set(error.to_string());
                    return;
                }
            };
            let duplicate = self.status.with_untracked(|status| {
                status
                    .dns_providers
                    .accounts
                    .iter()
                    .any(|account| account.name == name)
            });
            if duplicate {
                self.error.set(format!(
                    "An account named {name} already exists; choose another name."
                ));
                return;
            }
            self.run(async move {
                Client::browser()
                    .setup_put_dns_provider(name.as_str(), &request)
                    .await
                    .map_err(|error| error.to_string())?;
                form.load(None);
                self.reload().await
            });
        };
        view! {
            <section class="onboarding-subsection" aria-labelledby="dns-heading">
                <h3 id="dns-heading">"Add a DNS provider"</h3>
                {next_step.map(|text| view! { <p class="hint">{text}</p> })}
                {form.view()}
                <div class="form-actions">
                    <button type="button" class="btn btn-primary" on:click={save}>
                        {move || if self.busy.get() { "Checking with the provider…" } else { "Save provider" }}
                    </button>
                </div>
                <p class="hint">"Or on the host: " <code>{command}</code></p>
                {self.check_again()}
            </section>
        }
        .into_any()
    }
}
