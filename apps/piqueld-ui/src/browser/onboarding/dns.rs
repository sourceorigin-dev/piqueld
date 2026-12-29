//! The DNS providers behind the guided domain's zone step: adding one, and
//! changing, deleting or checking again those that leave it blocked.
use super::super::ClientErrorExt as _;
use super::super::dns::{
    DnsProviderForm, UNUSED, confirm_delete, file_label, kind_label, provider_kind,
};
use super::super::ui::Tone;
use super::Wizard;
use leptos::prelude::*;
use piqueld_client::{
    Client,
    system::{DnsProviderAccount, DnsProviderStatus},
};

impl Wizard {
    /// The configured providers with what their last check found, the form
    /// that adds or changes an account, and what to do on the host instead:
    /// `command`. The form starts open while there is no provider. Providers
    /// from the configuration file are read-only, and an account one of them
    /// overrides can only be deleted.
    pub(super) fn dns_step(self, next_step: Option<String>, command: String) -> AnyView {
        let form = DnsProviderForm::new();
        let (providers, checks) = self
            .status
            .with_untracked(|status| (status.dns_providers.clone(), status.dns_checks.clone()));
        let configured = providers.configured();
        let changeable = !providers.pinned;
        let checked = RwSignal::new(false);
        let opened = RwSignal::new(!configured);
        let open = move |account: Option<&DnsProviderAccount>| {
            form.load(account);
            self.error.set(String::new());
            opened.set(true);
        };
        let file = providers
            .file
            .iter()
            .enumerate()
            .map(|(index, provider)| {
                let check = checks
                    .get(index)
                    .filter(|check| check.name == provider.name);
                let actions = Tone::Neutral.badge("Read-only");
                row(
                    file_label(index, provider),
                    kind_label(provider),
                    zones(check),
                    check,
                    actions,
                )
            })
            .collect_view();
        let accounts = providers
            .accounts
            .iter()
            .map(|account| {
                let name = account.name.to_string();
                let overridden = providers.pins(&account.name);
                let check = checks
                    .iter()
                    .find(|check| check.name.as_ref() == Some(&account.name))
                    .filter(|_| !overridden);
                let actions = changeable.then(|| {
                    let (account, deleted) = (account.clone(), name.clone());
                    view! {
                        <span class="btn-group">
                            {(!overridden).then(|| view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    aria-label={format!("Edit {name}")}
                                    on:click={move |_| open(Some(&account))}
                                >
                                    "Edit"
                                </button>
                            })}
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                aria-label={format!("Delete {name}")}
                                on:click={move |_| self.delete_dns_provider(deleted.clone(), overridden)}
                            >
                                "Delete"
                            </button>
                        </span>
                    }
                });
                row(
                    name.clone(),
                    provider_kind(account.kind.label(), account.endpoint),
                    if overridden { UNUSED.to_owned() } else { zones(check) },
                    check,
                    actions.into_any(),
                )
            })
            .collect_view();
        view! {
            <section class="onboarding-subsection" aria-labelledby="dns-heading">
                <h3 id="dns-heading">
                    {if configured { "DNS providers" } else { "Add a DNS provider" }}
                </h3>
                {next_step.map(|text| view! { <p class="hint">{text}</p> })}
                {configured.then(|| view! {
                    <ul class="list" aria-label="DNS providers">{file}{accounts}</ul>
                })}
                <Show when={move || opened.get()}>
                    {if configured {
                        view! {
                            <div class="onboarding-subsection">
                                <h3>
                                    {move || if form.existing.get() {
                                        format!("Edit {}", form.name.get())
                                    } else {
                                        "Add a DNS provider".to_owned()
                                    }}
                                </h3>
                                {form.view()}
                            </div>
                        }
                        .into_any()
                    } else {
                        form.view().into_any()
                    }}
                </Show>
                <div class="form-actions">
                    <Show
                        when={move || opened.get()}
                        fallback={move || changeable.then(|| view! {
                            <button type="button" class="btn btn-sm" on:click={move |_| open(None)}>
                                "Add a provider"
                            </button>
                        })}
                    >
                        {configured.then(|| view! {
                            <button
                                type="button"
                                class="btn btn-ghost"
                                on:click={move |_| opened.set(false)}
                            >
                                "Cancel"
                            </button>
                        })}
                        <button
                            type="button"
                            class="btn btn-primary"
                            on:click={move |_| {
                                checked.set(false);
                                self.save_dns_provider(form);
                            }}
                        >
                            {move || if self.busy.get() && !checked.get() { "Checking with the provider…" } else { "Save provider" }}
                        </button>
                    </Show>
                    <Show when={move || !(configured && opened.get())}>
                        <button
                            type="button"
                            class="btn btn-sm"
                            on:click={move |_| self.check_dns_providers(configured, checked)}
                        >
                            {move || if checked.get() && self.busy.get() { "Checking saved providers…" } else { "Check again" }}
                        </button>
                    </Show>
                </div>
                <Show when={move || checked.get() && !self.busy.get() && self.error.get().is_empty()}>
                    <p class="hint" role="status">
                        "No saved provider found. Select Save provider to check the details you entered."
                    </p>
                </Show>
                <p class="hint">"Or on the host: " <code>{command}</code></p>
            </section>
        }
        .into_any()
    }

    /// Stores the account in `form`, whose credentials piqueld checks first,
    /// then reads the plan again. A refusal keeps what was typed.
    fn save_dns_provider(self, form: DnsProviderForm) {
        let taken = |name: &_| {
            self.status.with_untracked(|status| {
                let mut accounts = status.dns_providers.active_accounts();
                accounts.any(|account| account.name == *name)
            })
        };
        let (name, request) = match form.request(taken) {
            Ok(built) => built,
            Err(reason) => return self.error.set(reason),
        };
        self.run(async move {
            Client::browser()
                .setup_put_dns_provider(name.as_str(), &request)
                .await
                .map_err(|error| error.user_message())?;
            self.reload().await
        });
    }

    /// Asks, then deletes the account `name`, which the configuration file
    /// may have `overridden`, and reads the plan again.
    fn delete_dns_provider(self, name: String, overridden: bool) {
        confirm_delete(name, overridden, move |name| {
            self.run(async move {
                let deleted = Client::browser().setup_delete_dns_provider(&name).await;
                self.reload().await?;
                deleted.map_err(|error| error.user_message())
            });
        });
    }

    /// Checks saved providers. Keeps the form open if there are still none.
    fn check_dns_providers(self, configured: bool, checked: RwSignal<bool>) {
        checked.set(true);
        self.run(async move {
            let status = Client::browser()
                .setup_refresh_dns()
                .await
                .map_err(|error| error.user_message())?;
            if configured || status.dns_providers.configured() {
                self.reload().await?;
            }
            Ok(())
        });
    }
}

/// The zones a provider's last `check` found.
fn zones(check: Option<&DnsProviderStatus>) -> String {
    match check {
        None => "Not checked yet".to_owned(),
        Some(check) if check.zones.is_empty() => "No zones".to_owned(),
        Some(check) => check.zones.join(", "),
    }
}

/// A provider's row: its `name`, `kind` and `zones`, why its last `check`
/// failed, and its `actions`.
fn row(
    name: String,
    kind: String,
    zones: String,
    check: Option<&DnsProviderStatus>,
    actions: AnyView,
) -> impl IntoView {
    let full = zones.clone();
    let problem = check.filter(|check| !check.healthy).map(|check| {
        view! {
            {Tone::Bad.badge("check failed")}
            <span class="muted">{check.message.clone()}</span>
        }
    });
    view! {
        <li class="list-row">
            <span class="title">
                {name} " " <span class="muted">{kind}</span>
                <small title={full}>{zones}</small>
            </span>
            {actions}
            {problem}
        </li>
    }
}
