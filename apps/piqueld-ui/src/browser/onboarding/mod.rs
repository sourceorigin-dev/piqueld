//! First-run onboarding wizard: optionally connect Tailscale and DNS
//! providers, choose the dashboard's canonical address (restarting there when
//! it changes), create the first administrator account, then suggest what to
//! do next.
mod routes;

use super::auth::{brand, navigate, register};
use super::dns::DnsProviderForm;
use super::observability::Refresh;
use super::tailnet;
use super::ui::{Icon, Modal, Tone, copy_button, empty, text_field};
use crate::auth::OnboardingStep;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::{
    Client, Hostname,
    auth::RegistrationStart,
    setup::{SetupAddress, SetupAddressRequest, SetupStatus},
    system::{
        BackendState, DnsProviderAccount, SettingSource, TailnetHostname, TailnetNodeRequest,
    },
};
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// How often Tailscale status is polled while waiting for login or startup.
const TAILNET_POLL: Duration = Duration::from_secs(2);
/// Default Tailscale device name suggested during onboarding.
const DEFAULT_HOSTNAME: &str = "piqueld";

#[wasm_bindgen(inline_js = r#"
export async function piqueldProbeOrigin(url) {
    try {
        const response = await fetch(url, { mode: 'cors', cache: 'no-store', signal: AbortSignal.timeout(3000) });
        return response.ok;
    } catch (_) {
        return false;
    }
}
"#)]
extern "C" {
    /// Resolves to `true` when `url` answers a CORS `GET` with a 2xx status,
    /// and `false` on network, TLS, CORS, or non-2xx failure.
    #[wasm_bindgen(catch, js_name = piqueldProbeOrigin)]
    fn probe_origin(url: &str) -> Result<js_sys::Promise, JsValue>;
}

/// Whether `url` answered `200 OK` on a CORS fetch (requiring the uninitialized
/// daemon's `/health` endpoint rather than a proxy error or dying listener).
async fn reachable(url: &str) -> bool {
    let Ok(promise) = probe_origin(url) else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// What the wizard shows: its steps, the restart after choosing a new
/// dashboard origin, or what to do next once the account exists.
#[derive(Clone)]
enum Phase {
    /// The five steps, ending with account creation.
    Steps,
    /// piqueld restarting at the chosen origin.
    Restarting(Restarting),
    /// The account exists; suggests what to do next.
    Finished,
}

/// Active restart transition after choosing a new dashboard origin.
#[derive(Clone)]
struct Restarting {
    /// Target origin piqueld is restarting at.
    url: String,
    /// Rotated onboarding URL on the target origin (`?step=account#invite=…`).
    redirect_url: String,
    /// Set once polling has waited long enough to offer a manual link.
    slow: RwSignal<bool>,
}

/// Shared onboarding wizard state.
#[derive(Clone, Copy)]
struct Wizard {
    /// Current onboarding status from the daemon.
    status: RwSignal<SetupStatus>,
    /// Active step in the five-step flow.
    step: RwSignal<OnboardingStep>,
    /// Whether an async action is running.
    busy: RwSignal<bool>,
    /// Invalidates status requests started before the latest action or status change.
    generation: StoredValue<u64>,
    /// Current step error notice; empty when none.
    error: RwSignal<String>,
    /// Whether the wizard shows its steps, a restart, or what to do next.
    phase: RwSignal<Phase>,
}

impl Wizard {
    /// Clears the current error and runs `task` while marking the wizard busy.
    fn run(self, task: impl Future<Output = Result<(), String>> + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.generation.update_value(|generation| *generation += 1);
        self.busy.set(true);
        self.error.set(String::new());
        spawn_local(async move {
            if let Err(error) = task.await {
                self.error.try_set(error);
            }
            self.busy.try_set(false);
        });
    }

    /// Moves to `next`, clearing any previous step error.
    fn go(self, next: OnboardingStep) {
        self.error.set(String::new());
        self.step.set(next);
    }

    /// Reloads `/api/v1/setup` into `self.status`.
    async fn reload(self) -> Result<(), String> {
        let latest = Client::browser()
            .setup_status()
            .await
            .map_err(|error| error.to_string())?;
        self.status.try_set(latest);
        Ok(())
    }

    /// Enters the restarting state, waits for the old daemon (on both origins)
    /// to stop and the new origin's `/health` to answer `200 OK`, then
    /// redirects to `redirect_url`.
    fn begin_restart(self, old_origin: String, url: String, onboarding_url: &str) {
        let redirect_url = OnboardingStep::account_redirect_url(onboarding_url);
        let slow = RwSignal::new(false);
        self.phase.set(Phase::Restarting(Restarting {
            url: url.clone(),
            redirect_url: redirect_url.clone(),
            slow,
        }));
        spawn_local(async move {
            TimeoutFuture::new(15_000).await;
            slow.try_set(true);
        });
        spawn_local(async move {
            let old_health = format!("{old_origin}/health");
            let new_health = format!("{url}/health");
            for _ in 0..48 {
                if slow.try_get_untracked().is_none() {
                    return;
                }
                let old_up = reachable(&old_health).await;
                let new_up = if new_health == old_health {
                    old_up
                } else {
                    reachable(&new_health).await
                };
                if !old_up && !new_up {
                    break;
                }
                TimeoutFuture::new(250).await;
            }
            loop {
                if slow.try_get_untracked().is_none() {
                    return;
                }
                if reachable(&new_health).await {
                    navigate(&redirect_url);
                    return;
                }
                TimeoutFuture::new(1000).await;
            }
        });
    }
}

/// First-run onboarding wizard opened by a `piquelctl setup` link.
#[component]
pub(super) fn Onboarding(
    /// Initial onboarding status returned when the setup session started.
    initial: SetupStatus,
    /// Whether to open directly on account creation (after an address restart).
    start_at_account: bool,
) -> impl IntoView {
    let initial_step = OnboardingStep::initial(&initial, start_at_account);
    let wizard = Wizard {
        status: RwSignal::new(initial),
        step: RwSignal::new(initial_step),
        busy: RwSignal::new(false),
        generation: StoredValue::new(0),
        error: RwSignal::new(String::new()),
        phase: RwSignal::new(Phase::Steps),
    };
    let poll = Refresh::every(TAILNET_POLL);
    Effect::new(move |_| {
        poll.track();
        let should_poll = wizard
            .phase
            .with_untracked(|phase| matches!(phase, Phase::Steps))
            && !wizard.busy.get_untracked()
            && wizard.status.with_untracked(|status| {
                (status.tailnet.enabled
                    && !status.tailnet.healthy
                    && status.tailnet.state != BackendState::Failed)
                    || (status.routes.gateway.enabled
                        && ((status.routes.private.enabled && !status.routes.private_ready)
                            || status
                                .routes
                                .cloudflare
                                .as_ref()
                                .is_some_and(|tunnel| tunnel.selected && !tunnel.connected)))
            });
        if should_poll {
            let generation = wizard.generation.get_value();
            spawn_local(async move {
                if let Ok(latest) = Client::browser().setup_status().await
                    && wizard.busy.try_get_untracked() == Some(false)
                    && wizard.generation.try_get_value() == Some(generation)
                    && wizard
                        .status
                        .try_with_untracked(|current| *current != latest)
                        == Some(true)
                {
                    wizard
                        .generation
                        .update_value(|generation| *generation += 1);
                    wizard.status.try_set(latest);
                }
            });
        }
    });
    view! {
        <main class="auth-page">
            <section class="card auth-card onboarding-card">
                {brand()}
                {move || match wizard.phase.get() {
                    Phase::Restarting(state) => view! { <RestartingView state={state} /> }.into_any(),
                    Phase::Finished => view! { <NextSteps wizard={wizard} /> }.into_any(),
                    Phase::Steps => view! {
                        <Stepper wizard={wizard} />
                        {move || {
                            let error = wizard.error.get();
                            (!error.is_empty()).then(|| Tone::Bad.notice(error))
                        }}
                        <fieldset disabled={move || wizard.busy.get()}>
                            {move || match wizard.step.get() {
                                OnboardingStep::Tailscale => view! { <TailscaleStep wizard={wizard} /> }.into_any(),
                                OnboardingStep::Dns => view! { <DnsStep wizard={wizard} /> }.into_any(),
                                OnboardingStep::Routes => wizard.routes_step().into_any(),
                                OnboardingStep::Address => view! { <AddressStep wizard={wizard} /> }.into_any(),
                                OnboardingStep::Account => view! { <AccountStep wizard={wizard} /> }.into_any(),
                            }}
                        </fieldset>
                    }
                    .into_any(),
                }}
            </section>
        </main>
    }
}

/// Visual state of one step in the top progress bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    /// Currently shown step.
    Active,
    /// Completed or already passed step.
    Done,
    /// Upcoming step.
    Pending,
}

impl StepState {
    /// `data-state` attribute value for CSS styling.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Done => "done",
            Self::Pending => "pending",
        }
    }
}

/// Top progress bar across the five onboarding steps.
#[component]
fn Stepper(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    view! {
        <ol class="onboarding-steps" aria-label="Setup steps">
            {OnboardingStep::ALL
                .map(|step| {
                    let state = move || {
                        let current = wizard.step.get();
                        if current == step {
                            StepState::Active
                        } else if wizard.status.with(|status| step.is_done(status, current)) {
                            StepState::Done
                        } else {
                            StepState::Pending
                        }
                    };
                    let marker = move || {
                        if state() == StepState::Done {
                            "✓".to_owned()
                        } else {
                            step.number().to_string()
                        }
                    };
                    view! {
                        <li>
                            <button
                                type="button"
                                class="onboarding-step"
                                data-state={move || state().as_str()}
                                aria-current={move || (wizard.step.get() == step).then_some("step")}
                                disabled={move || wizard.busy.get()}
                                on:click={move |_| wizard.go(step)}
                            >
                                <span class="onboarding-step-num">{marker}</span>
                                <span>{step.label()}</span>
                            </button>
                        </li>
                    }
                })
                .collect_view()}
        </ol>
    }
}

/// Step 1: optionally connect piqueld's tailnet node.
#[component]
fn TailscaleStep(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let initial_name = wizard.status.with_untracked(|status| {
        status
            .tailnet
            .hostname
            .as_ref()
            .map_or_else(|| DEFAULT_HOSTNAME.to_owned(), ToString::to_string)
    });
    let hostname = RwSignal::new(initial_name);
    let connect = move |_| {
        let parsed = match TailnetHostname::parse(hostname.get_untracked().trim()) {
            Ok(name) => name,
            Err(error) => {
                wizard.error.set(error.to_string());
                return;
            }
        };
        wizard.run(async move {
            let tailnet = Client::browser()
                .setup_connect_tailnet(&TailnetNodeRequest::Dedicated { hostname: parsed })
                .await
                .map_err(|error| error.to_string())?;
            wizard.status.try_update(|status| status.tailnet = tailnet);
            Ok(())
        });
    };
    let disconnect = move |_| {
        wizard.run(async move {
            let tailnet = Client::browser()
                .setup_disconnect_tailnet()
                .await
                .map_err(|error| error.to_string())?;
            wizard.status.try_update(|status| status.tailnet = tailnet);
            Ok(())
        });
    };
    view! {
        <h2>"Tailscale"</h2>
        <p class="hint">
            "Optionally join your tailnet so piqueld serves the dashboard over HTTPS at its own tailnet address."
        </p>
        {move || {
            let tailnet_status = wizard.status.with(|status| status.tailnet.clone());
            if tailnet_status.source == SettingSource::Configured {
                let details = tailnet_status
                    .dns_name
                    .as_deref()
                    .map(|name| tailnet::running(name, &tailnet_status, false));
                return view! {
                    <div class="stack-sm">
                        {Tone::Neutral.notice(
                            "Configured in the configuration file's [tailscale] section.",
                        )}
                        {details}
                    </div>
                }
                .into_any();
            }
            if !tailnet_status.enabled {
                return view! {
                    <div class="stack-sm">
                        {text_field("Node name", hostname)}
                        <p class="muted">
                            "Shows up on your tailnet as "
                            <code>
                                {move || {
                                    let trimmed = hostname.get();
                                    let preview = if trimmed.trim().is_empty() {
                                        DEFAULT_HOSTNAME
                                    } else {
                                        trimmed.trim()
                                    };
                                    format!("{preview}.<tailnet>.ts.net")
                                }}
                            </code>
                            "."
                        </p>
                        <div class="form-actions">
                            <button
                                type="button"
                                class="btn btn-primary"
                                on:click={connect}
                            >
                                "Connect Tailscale"
                            </button>
                        </div>
                    </div>
                }
                .into_any();
            }
            if tailnet_status.state == BackendState::Failed {
                return view! {
                    <div class="stack-sm">
                        {Tone::Bad.notice(tailnet_status.message)}
                        <div class="btn-group">
                            <button type="button" class="btn btn-sm btn-primary" on:click={connect}>
                                "Connect again"
                            </button>
                            <button type="button" class="btn btn-sm btn-ghost" on:click={disconnect}>
                                "Disconnect"
                            </button>
                        </div>
                    </div>
                }
                .into_any();
            }
            if let Some(url) = tailnet_status.login_url.clone() {
                return view! {
                    <div class="stack-sm">
                        {Tone::Info.notice(view! {
                            <p>
                                "Log the node in to finish connecting. If your tailnet approves new devices, approve it there too."
                            </p>
                            <a
                                class="btn btn-sm btn-primary"
                                href={url}
                                target="_blank"
                                rel="noopener noreferrer"
                            >
                                "Log in to Tailscale"
                            </a>
                        })}
                        <p class="hint" role="status">"Waiting for Tailscale login…"</p>
                        <div class="btn-group">
                            <button type="button" class="btn btn-sm btn-ghost" on:click={disconnect}>
                                "Cancel"
                            </button>
                        </div>
                    </div>
                }
                .into_any();
            }
            if let Some(name) = tailnet_status.dns_name.clone() {
                return view! {
                    <div class="stack-sm">
                        {tailnet::running(&name, &tailnet_status, false)}
                        <div class="btn-group">
                            <button type="button" class="btn btn-sm btn-ghost" on:click={disconnect}>
                                "Disconnect"
                            </button>
                        </div>
                    </div>
                }
                .into_any();
            }
            view! {
                <div class="stack-sm">
                    {Tone::Pending.notice(tailnet_status.message)}
                    <div class="btn-group">
                        <button type="button" class="btn btn-sm btn-ghost" on:click={disconnect}>
                            "Cancel"
                        </button>
                    </div>
                </div>
            }
            .into_any()
        }}
        <div class="onboarding-actions">
            <div class="onboarding-actions-end">
                {move || {
                    let ready = wizard.status.with(|status| {
                        status.tailnet.source == SettingSource::Configured
                            || (status.tailnet.enabled && status.tailnet.healthy)
                    });
                    view! {
                        <button
                            type="button"
                            class={if ready { "btn btn-primary" } else { "btn" }}
                            on:click={move |_| wizard.go(OnboardingStep::Dns)}
                        >
                            {if ready { "Continue" } else { "Skip for now" }}
                        </button>
                    }
                }}
            </div>
        </div>
    }
}

/// Step 2: optionally add Cloudflare or OVH DNS provider accounts.
#[component]
fn DnsStep(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let form = DnsProviderForm::new();
    let opened = RwSignal::new(false);
    let dialog_error = RwSignal::new(String::new());
    let open_edit = move |account: Option<&DnsProviderAccount>| {
        form.load(account);
        dialog_error.set(String::new());
        opened.set(true);
    };
    let save = move |_| {
        let (name, request) = match form.draft().request() {
            Ok(built) => built,
            Err(error) => {
                dialog_error.set(error.to_string());
                return;
            }
        };
        let duplicate = !form.existing.get_untracked()
            && wizard.status.with_untracked(|status| {
                status
                    .dns_providers
                    .accounts
                    .iter()
                    .any(|account| account.name == name)
            });
        if duplicate {
            dialog_error.set(format!(
                "An account named {name} already exists; edit it instead."
            ));
            return;
        }
        dialog_error.set(String::new());
        wizard.run(async move {
            Client::browser()
                .setup_put_dns_provider(name.as_str(), &request)
                .await
                .map_err(|error| {
                    dialog_error.try_set(error.to_string());
                    String::new()
                })?;
            opened.try_set(false);
            form.load(None);
            wizard.reload().await
        });
    };
    let delete = move |name: String| {
        wizard.run(async move {
            Client::browser()
                .setup_delete_dns_provider(&name)
                .await
                .map_err(|error| error.to_string())?;
            wizard.reload().await
        });
    };
    view! {
        <h2>"DNS providers"</h2>
        <p class="hint">
            "Optionally add Cloudflare or OVH accounts for wildcard certificates and automatic route DNS records."
        </p>
        {move || {
            let providers = wizard.status.with(|status| status.dns_providers.clone());
            if providers.pinned {
                return Tone::Neutral
                    .notice("Configured in the configuration file's [[dns.providers]] section.")
                    .into_any();
            }
            let list = if providers.accounts.is_empty() {
                empty("No DNS providers added yet.")
            } else {
                view! {
                    <div class="table-wrap">
                        <table class="table">
                            <thead>
                                <tr>
                                    <th>"Name"</th>
                                    <th>"Provider"</th>
                                    <th>"Records"</th>
                                    <th></th>
                                </tr>
                            </thead>
                            <tbody>
                                {providers
                                    .accounts
                                    .into_iter()
                                    .map(|account| {
                                        let name = account.name.to_string();
                                        let edit_account = account.clone();
                                        let del_name = name.clone();
                                        view! {
                                            <tr>
                                                <td><strong>{name}</strong></td>
                                                <td>{account.kind.label()}</td>
                                                <td>
                                                    {if account.manage_records {
                                                        Tone::Ok.badge("managed")
                                                    } else {
                                                        Tone::Neutral.badge("manual")
                                                    }}
                                                </td>
                                                <td class="actions">
                                                    <span class="btn-group btn-group-end">
                                                        <button
                                                            type="button"
                                                            class="btn btn-sm"
                                                            on:click={move |_| open_edit(Some(&edit_account))}
                                                        >
                                                            "Edit"
                                                        </button>
                                                        <button
                                                            type="button"
                                                            class="btn btn-ghost btn-sm"
                                                            on:click={move |_| delete(del_name.clone())}
                                                        >
                                                            "Remove"
                                                        </button>
                                                    </span>
                                                </td>
                                            </tr>
                                        }
                                    })
                                    .collect_view()}
                            </tbody>
                        </table>
                    </div>
                }
                .into_any()
            };
            view! {
                <div class="stack-sm">
                    {list}
                    <div class="form-actions">
                        <button
                            type="button"
                            class="btn btn-sm"
                            on:click={move |_| open_edit(None)}
                        >
                            {Icon::Plus.view()}
                            "Add provider"
                        </button>
                    </div>
                </div>
            }
            .into_any()
        }}
        <Modal
            title={Signal::derive(move || {
                if form.existing.get() { "Edit DNS provider" } else { "Add DNS provider" }
            })}
            opened={opened}
            busy={wizard.busy}
            on_close={Callback::new(move |()| {
                form.load(None);
                dialog_error.set(String::new());
            })}
        >
            {move || opened.get().then(|| form.view())}
            {move || {
                let message = dialog_error.get();
                (!message.is_empty()).then(|| Tone::Bad.notice(message))
            }}
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    disabled={move || wizard.busy.get()}
                    on:click={save}
                >
                    {move || {
                        match (wizard.busy.get(), form.replace_credentials.get()) {
                            (false, _) => "Save provider",
                            (true, true) => "Checking with the provider…",
                            (true, false) => "Saving…",
                        }
                    }}
                </button>
            </div>
        </Modal>
        <div class="onboarding-actions">
            <button
                type="button"
                class="btn"
                on:click={move |_| wizard.go(OnboardingStep::Tailscale)}
            >
                "Back"
            </button>
            <div class="onboarding-actions-end">
                {move || {
                    let has_any = wizard.status.with(|status| status.dns_providers.configured());
                    view! {
                        <button
                            type="button"
                            class={if has_any { "btn btn-primary" } else { "btn" }}
                            on:click={move |_| wizard.go(OnboardingStep::Routes)}
                        >
                            {if has_any { "Continue" } else { "Skip for now" }}
                        </button>
                    }
                }}
            </div>
        </div>
    }
}

/// Address selected before a custom hostname has been validated.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Choice {
    /// Keep the current origin.
    Current,
    /// Use the dashboard node.
    Tailnet,
    /// Reset to localhost.
    Localhost,
    /// Use the private gateway.
    Custom,
}

/// Step 4: choose the dashboard's canonical address before creating the first
/// account and passkey.
#[component]
fn AddressStep(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let initial_choice = wizard.status.with_untracked(|status| {
        if OnboardingStep::is_loopback(&status.addresses.public_url)
            && OnboardingStep::tailnet_switch_url(status).is_some()
        {
            Choice::Tailnet
        } else {
            Choice::Current
        }
    });
    let choice = RwSignal::new(initial_choice);
    let custom = RwSignal::new(String::new());
    let mcp_hostname = RwSignal::new(wizard.status.with_untracked(|status| {
        status
            .addresses
            .mcp_hostname
            .as_ref()
            .map_or_default(ToString::to_string)
    }));
    let effective_choice = move || {
        let selected = choice.get();
        wizard.status.with(|status| match selected {
            Choice::Tailnet if OnboardingStep::tailnet_switch_url(status).is_none() => {
                Choice::Current
            }
            Choice::Localhost if OnboardingStep::localhost_switch_url(status).is_none() => {
                Choice::Current
            }
            Choice::Custom
                if !status.dns_providers.configured() || !status.routes.private_ready =>
            {
                Choice::Current
            }
            other => other,
        })
    };
    let submit = move |_| {
        let current = wizard
            .status
            .with_untracked(|status| status.addresses.clone());
        let address = match effective_choice() {
            Choice::Current => SetupAddress::Current,
            Choice::Tailnet => SetupAddress::Tailnet,
            Choice::Localhost => SetupAddress::Localhost,
            Choice::Custom => match Hostname::parse_canonical(custom.get_untracked().trim()) {
                Ok(hostname) => SetupAddress::Custom { hostname },
                Err(error) => {
                    wizard.error.set(format!("Dashboard hostname: {error}"));
                    return;
                }
            },
        };
        let mcp_hostname = match mcp_hostname.get_untracked().trim() {
            "" => None,
            hostname => match Hostname::parse_canonical(hostname) {
                Ok(hostname) => Some(hostname),
                Err(error) => {
                    wizard.error.set(format!("MCP hostname: {error}"));
                    return;
                }
            },
        };
        if address == SetupAddress::Current && mcp_hostname == current.mcp_hostname {
            wizard.go(OnboardingStep::Account);
            return;
        }
        let current_origin = current.public_url;
        let request = SetupAddressRequest {
            address,
            mcp_hostname,
        };
        wizard.run(async move {
            let result = Client::browser()
                .setup_set_address(&request)
                .await
                .map_err(|error| error.to_string())?;
            if result.restart
                && let Some(onboarding_url) = result.onboarding_url
            {
                wizard.begin_restart(current_origin, result.url, &onboarding_url);
            } else {
                wizard.go(OnboardingStep::Account);
            }
            Ok(())
        });
    };
    view! {
        <h2>"Dashboard address"</h2>
        <p class="hint">
            "Passkeys only work at the address they are created on. Choose where you will open piqueld."
        </p>
        {move || {
            let status = wizard.status.get();
            if status.addresses.public_url_pinned() {
                return Tone::Neutral
                    .notice(view! {
                        <p>
                            "Configured in the configuration file: "
                            <code>{status.addresses.public_url}</code>
                            "."
                        </p>
                    })
                    .into_any();
            }
            let tailnet_current = OnboardingStep::tailnet_is_current(&status);
            let tailnet_url = OnboardingStep::tailnet_switch_url(&status).map(str::to_owned);
            let localhost_url = OnboardingStep::localhost_switch_url(&status).map(str::to_owned);
            let dns = status.dns_providers.configured();
            let private = status.routes.private_ready;
            let current_note = if tailnet_current {
                "Serving the dashboard on Tailscale. No restart needed."
            } else {
                "No restart needed."
            };
            view! {
                <div class="address-choices" role="radiogroup" aria-label="Dashboard address">
                    <label class="address-choice">
                        <span class="address-choice-head">
                            <input
                                type="radio"
                                name="dashboard-address"
                                prop:checked={move || effective_choice() == Choice::Current}
                                on:change={move |_| choice.set(Choice::Current)}
                            />
                            "Keep current address"
                        </span>
                        <code class="address-choice-url">{status.addresses.public_url}</code>
                        <span class="address-choice-note">{current_note}</span>
                    </label>
                    {(!tailnet_current).then(|| {
                        let tailnet_available = tailnet_url.is_some();
                        view! {
                            <label class="address-choice">
                                <span class="address-choice-head">
                                    <input
                                        type="radio"
                                        name="dashboard-address"
                                        disabled={!tailnet_available}
                                        prop:checked={move || effective_choice() == Choice::Tailnet}
                                        on:change={move |_| choice.set(Choice::Tailnet)}
                                    />
                                    "Use Tailscale address"
                                </span>
                                {tailnet_url.map(|url| view! { <code class="address-choice-url">{url}</code> })}
                                <span class="address-choice-note">
                                    {if tailnet_available {
                                        "Saves this address, restarts piqueld, and redirects you there."
                                    } else {
                                        "Connect Tailscale in step 1 to serve the dashboard at a tailnet address."
                                    }}
                                </span>
                            </label>
                        }
                    })}
                    {localhost_url.map(|url| {
                        view! {
                            <label class="address-choice">
                                <span class="address-choice-head">
                                    <input
                                        type="radio"
                                        name="dashboard-address"
                                        prop:checked={move || effective_choice() == Choice::Localhost}
                                        on:change={move |_| choice.set(Choice::Localhost)}
                                    />
                                    "Switch back to localhost"
                                </span>
                                <code class="address-choice-url">{url}</code>
                                <span class="address-choice-note">
                                    "Resets the stored address to localhost, restarts piqueld, and redirects you there."
                                </span>
                            </label>
                        }
                    })}
                    <label class="address-choice">
                        <span class="address-choice-head">
                            <input type="radio" name="dashboard-address"
                                disabled={!dns || !private}
                                prop:checked={move || effective_choice() == Choice::Custom}
                                on:change={move |_| choice.set(Choice::Custom)}
                            />
                            "Custom domain"
                        </span>
                        <span class="address-choice-note">
                            "Serve the dashboard on your tailnet through the apps node. Requires a DNS provider and private routes."
                        </span>
                    </label>
                </div>
                {(!dns || !private).then(|| view! {
                    <div class="form-actions">
                        {(!dns).then(|| view! {
                            <button type="button" class="btn btn-sm" on:click={move |_| wizard.go(OnboardingStep::Dns)}>
                                "Add a DNS provider"
                            </button>
                        })}
                        {(!private).then(|| view! {
                            <button type="button" class="btn btn-sm" on:click={move |_| wizard.go(OnboardingStep::Routes)}>
                                "Set up private routes"
                            </button>
                        })}
                    </div>
                })}
                {move || (effective_choice() == Choice::Custom).then(|| view! {
                    <div class="onboarding-subsection">
                        <label class="field">
                            <span>"Dashboard hostname"</span>
                            <input type="text" placeholder="dashboard.example.com" autocomplete="off" spellcheck="false"
                                prop:value={move || custom.get()}
                                on:input={move |event| custom.set(event_target_value(&event))}
                            />
                        </label>
                        <p class="hint">
                            "Use a domain in your provider’s zone. If you manage DNS yourself, point the hostname at "
                            <code>{status.routes.private_addresses.join(", ")}</code>
                            " before restarting. Open the new address from your tailnet."
                        </p>
                    </div>
                })}
            }
            .into_any()
        }}
        <section class="onboarding-subsection" aria-labelledby="mcp-hostname-heading">
            <h3 id="mcp-hostname-heading">"Hosted AI agents"</h3>
            <p class="hint">
                "Claude on claude.ai and other hosted agents connect over the internet, so they need a public hostname for piqueld's MCP endpoint, served by the gateway. Agents on your machine or tailnet use the dashboard address instead."
            </p>
            {move || {
                wizard.status.with(|status| {
                    if status.addresses.mcp_hostname_pinned() {
                        Tone::Neutral
                            .notice(view! {
                                <p>
                                    "Configured in the configuration file: "
                                    <code>{status.addresses.mcp_hostname.as_ref().map(ToString::to_string)}</code>
                                    "."
                                </p>
                            })
                            .into_any()
                    } else {
                        view! {
                            <label class="field">
                                <span>"MCP hostname (optional)"</span>
                                <input
                                    type="text"
                                    disabled={!status.routes.gateway.enabled}
                                    placeholder="mcp.example.com"
                                    autocomplete="off"
                                    spellcheck="false"
                                    prop:value={move || mcp_hostname.get()}
                                    on:input={move |event| mcp_hostname.set(event_target_value(&event))}
                                />
                            </label>
                            {(!status.routes.gateway.enabled).then(|| view! {
                                <div class="btn-group">
                                    <button type="button" class="btn btn-sm" on:click={move |_| wizard.go(OnboardingStep::Routes)}>
                                        "Set up public routes"
                                    </button>
                                </div>
                            })}
                        }
                            .into_any()
                    }
                })
            }}
        </section>
        <div class="onboarding-actions">
            <button
                type="button"
                class="btn"
                on:click={move |_| wizard.go(OnboardingStep::Routes)}
            >
                "Back"
            </button>
            <div class="onboarding-actions-end">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={submit}
                >
                    {move || {
                        let restarts = wizard.status.with(|status| {
                            let mcp = mcp_hostname.get();
                            let current = status.addresses.mcp_hostname.as_ref().map_or("", Hostname::as_str);
                            let mcp_changed = !mcp.trim().eq_ignore_ascii_case(current);
                            mcp_changed
                                || (!status.addresses.public_url_pinned()
                                    && effective_choice() != Choice::Current)
                        });
                        if restarts { "Save and restart" } else { "Continue" }
                    }}
                </button>
            </div>
        </div>
    }
}

/// Transition view shown while piqueld restarts at the newly chosen origin.
#[component]
fn RestartingView(
    /// Target origin and rotated onboarding redirect link.
    state: Restarting,
) -> impl IntoView {
    let url = state.url;
    let redirect_url = state.redirect_url;
    let slow = state.slow;
    let loopback = OnboardingStep::is_loopback(&url);
    let slow_hint = if loopback {
        " yet. Make sure piqueld is running and any SSH port forward to this address is open, then open the new address or keep waiting."
    } else {
        " yet. Make sure this device is on your tailnet, then open the new address or keep waiting."
    };
    view! {
        <h2>"Restarting…"</h2>
        <p class="hint" role="status">
            "piqueld is restarting at "
            <code>{url.clone()}</code>
            ". This page will redirect as soon as the new address responds."
        </p>
        <Show when={move || slow.get()}>
            {Tone::Warn.notice(view! {
                <p>
                    "Your browser hasn't reached "
                    <code>{url.clone()}</code>
                    {slow_hint}
                    {(!loopback).then(|| view! {
                        " If it never comes up, run "
                        <code>"sudo piquelctl setup --localhost"</code>
                        " on the host to move the dashboard back."
                    })}
                </p>
                <a class="btn btn-sm btn-primary" href={redirect_url.clone()}>
                    {format!("Open {url}")}
                </a>
            })}
        </Show>
    }
}

/// Step 5: create the first administrator account and register its passkey on
/// the final dashboard origin.
#[component]
fn AccountStep(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let username = RwSignal::new(String::new());
    let display_name = RwSignal::new(String::new());
    let passkey_name = RwSignal::new("My passkey".to_owned());
    let create = move |_| {
        let input = RegistrationStart {
            invitation: None,
            user_id: None,
            username: username.get_untracked(),
            display_name: display_name.get_untracked(),
            passkey_name: passkey_name.get_untracked(),
        };
        wizard.run(async move {
            register(input).await.map_err(|error| error.to_string())?;
            wizard.phase.try_set(Phase::Finished);
            Ok(())
        });
    };
    view! {
        <h2>"Create your account"</h2>
        <p class="hint">
            "Create the first administrator account at "
            <code>{move || wizard.status.with(|status| status.addresses.public_url.clone())}</code>
            " and save its passkey to finish setup."
        </p>
        <div class="stack-sm">
            <label class="field">
                <span>"Username"</span>
                <input
                    type="text"
                    autocomplete="username"
                    prop:value={move || username.get()}
                    on:input={move |event| username.set(event_target_value(&event))}
                />
            </label>
            {text_field("Display name (optional)", display_name)}
            {text_field("Passkey name", passkey_name)}
        </div>
        <div class="onboarding-actions">
            <button
                type="button"
                class="btn"
                on:click={move |_| wizard.go(OnboardingStep::Address)}
            >
                "Back"
            </button>
            <div class="onboarding-actions-end">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={create}
                >
                    {Icon::Key.view()}
                    "Create account with a passkey"
                </button>
            </div>
        </div>
    }
}

/// What to do once the first account exists: sign `piquelctl` in, connect an
/// AI agent, deploy a first application, or open the dashboard.
#[component]
fn NextSteps(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let login = wizard.status.with_untracked(|status| {
        format!(
            "PIQUELD_URL={} piquelctl login",
            status.addresses.public_url
        )
    });
    view! {
        <h2 tabindex="-1">"You're all set"</h2>
        <p class="hint" role="status">
            "Your account is ready and signed in. Here is what you can do next, now or later."
        </p>
        <ul class="onboarding-next">
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Key.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Sign in from your terminal"</h3>
                    <p class="hint">
                        "piquelctl comes with piqueld on this server. On another machine, install it from a "
                        <a
                            href="https://github.com/sourceorigin-dev/piqueld/releases"
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            "GitHub release"
                        </a>
                        " first. Then run:"
                    </p>
                    <pre class="secret-box">{login.clone()}</pre>
                    <div class="btn-group">{copy_button("Copy command", login)}</div>
                </div>
            </li>
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Agents.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Connect an AI agent"</h3>
                    <p class="hint">
                        "Let Claude, ChatGPT, Codex or another MCP client work with piqueld. You choose what it may do."
                    </p>
                    <div class="btn-group">
                        <a class="btn btn-sm" href="/dashboard/agents/new" rel="external">
                            "Connect an agent"
                        </a>
                    </div>
                </div>
            </li>
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Rocket.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Deploy your first application"</h3>
                    <p class="hint">
                        "Describe it in a manifest and apply it with piquelctl, or connect GitHub to deploy on every push."
                    </p>
                    <div class="btn-group">
                        <a class="btn btn-sm" href="/dashboard/applications" rel="external">
                            "Open applications"
                        </a>
                    </div>
                </div>
            </li>
        </ul>
        <div class="onboarding-actions">
            <div class="onboarding-actions-end">
                <a class="btn btn-primary" href="/dashboard/" rel="external">
                    "Go to the dashboard"
                </a>
            </div>
        </div>
    }
}
