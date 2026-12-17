//! The certificate authority card on `/settings`: the ACME account DNS-01
//! certificates are ordered with, and the dialog changing its directory or
//! email.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{AcmeAccount, AcmeSettings, SettingSource},
};

/// The ACME account's directory and email, where each comes from, and how
/// many DNS-01 certificates fail, with buttons to change and reset them for
/// accounts with `settings:manage` while the configuration file leaves a
/// field to change.
#[component]
pub(super) fn CertificateAuthority() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().acme_account().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        directory: RwSignal::new(String::new()),
        email: RwSignal::new(String::new()),
        editing: RwSignal::new(None),
        opened: RwSignal::new(false),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Certificate authority"</h3>
                    <p>
                        "Where piqueld orders certificates for private routes, the dashboard and public wildcards."
                    </p>
                    {super::ui::guide("networking/wildcards", "Certificate authority guide")}
                </div>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the certificate authority…", move |account| card.body(account))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The certificate authority card's state, shared by its buttons and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the account.
    refresh: Refresh,
    /// The last request's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's directory URL, as typed.
    directory: RwSignal<String>,
    /// The dialog's email, as typed; empty for none.
    email: RwSignal<String>,
    /// The account the dialog changes, from when it last opened.
    editing: RwSignal<Option<AcmeAccount>>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether the account may change the settings.
    manage: Signal<bool>,
}

impl Card {
    /// Opens the dialog on `account`'s settings.
    fn edit(self, account: AcmeAccount) {
        self.directory.set(account.directory.clone());
        self.email.set(account.email.clone().unwrap_or_default());
        self.outcome.message.set(None);
        self.editing.set(Some(account));
        self.opened.set(true);
    }

    /// Saves the dialog's settings, closing it once the certificate
    /// authority opened the account.
    fn save(self) {
        let Some(account) = self.editing.get_untracked() else {
            return;
        };
        let directory = self.directory.get_untracked().trim().to_owned();
        let settings = AcmeSettings {
            directory: (directory != account.directory
                || account.directory_source != SettingSource::Default)
                .then_some(directory),
            email: Some(self.email.get_untracked().trim().to_owned()),
        };
        self.outcome.run(
            async move { Client::browser().set_acme_account(&settings).await },
            move |saved| {
                self.opened.set(false);
                saved_message(&saved)
            },
            self.refresh,
        );
    }

    /// Asks, then forgets the saved settings.
    fn reset(self) {
        let message = "Forget the saved certificate authority settings? The configuration file's and the defaults apply: Let's Encrypt, without an email. piqueld opens that account first.";
        confirm("Reset", message, move || {
            self.outcome.run(
                async move { Client::browser().reset_acme_account().await },
                |saved| saved_message(&saved),
                self.refresh,
            );
        });
    }

    /// The directory, the email, where each comes from, and the
    /// certificates' state.
    fn body(self, account: AcmeAccount) -> AnyView {
        let source = |source: SettingSource| {
            (source == SettingSource::Configured)
                .then(|| view! { <span class="muted">" (set by the configuration file)"</span> })
        };
        let email = match &account.email {
            Some(email) => view! { <code>{email.clone()}</code> }.into_any(),
            None => view! { <span class="muted">"None"</span> }.into_any(),
        };
        let certificates = match (account.certificates, account.failing) {
            (0, _) => view! { <span class="muted">"None yet"</span> }.into_any(),
            (total, 0) => Tone::Ok.badge(format!("{total} ready or ordering")),
            (total, failing) => {
                Tone::Bad.badge(format!("{failing} of {total} failing: see System status"))
            }
        };
        let busy = move || self.outcome.busy.get();
        let changeable = !account.pinned();
        let reset = account.saved();
        let overridden = account.overridden.as_ref().map(|saved| {
            view! {
                <dt>"Saved, unused"</dt>
                <dd>{saved.describe()}</dd>
            }
        });
        view! {
            <dl class="kv">
                <dt>"Directory"</dt>
                <dd>
                    <code>{account.directory.clone()}</code>
                    {source(account.directory_source)}
                </dd>
                <dt>"Email"</dt>
                <dd>{email} {source(account.email_source)}</dd>
                {overridden}
                <dt>"Certificates"</dt>
                <dd>{certificates}</dd>
            </dl>
            <Show when={move || self.manage.get() && (changeable || reset)}>
                <span class="btn-group">
                    {changeable
                        .then(|| {
                            let account = account.clone();
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    disabled={busy}
                                    on:click={move |_| self.edit(account.clone())}
                                >
                                    "Change"
                                </button>
                            }
                        })}
                    {reset
                        .then(|| {
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-ghost btn-sm"
                                    disabled={busy}
                                    on:click={move |_| self.reset()}
                                >
                                    "Reset"
                                </button>
                            }
                        })}
                </span>
            </Show>
        }
        .into_any()
    }

    /// The dialog changing the directory and email: a field for each that
    /// the configuration file leaves, and what saving does.
    fn dialog(self) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        let field = move |label, value, source: fn(&AcmeAccount) -> SettingSource| {
            move || {
                self.editing.with(|account| {
                    account
                        .as_ref()
                        .is_some_and(|account| source(account) != SettingSource::Configured)
                        .then(|| text_field(label, value))
                })
            }
        };
        view! {
            <Modal title="Certificate authority" opened={self.opened} busy={self.outcome.busy}>
                <fieldset class="stack-sm" disabled={busy}>
                    {field("Directory URL", self.directory, |account| account.directory_source)}
                    {field("Email", self.email, |account| account.email_source)}
                </fieldset>
                <p class="hint">
                    "The directory is the HTTPS URL of the certificate authority's ACME API. The email receives its expiry and policy notices; leave it empty for none."
                </p>
                <p class="hint">
                    "Saving opens the account with the certificate authority first: piqueld updates the account it registered there, or registers a new one and accepts the authority's terms of service. Nothing is saved if that fails. Issued certificates stay, and renew with the new account when due."
                </p>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={busy}
                        on:click={move |_| self.save()}
                    >
                        "Save"
                    </button>
                </div>
            </Modal>
        }
    }
}

/// What saving or resetting left in effect.
fn saved_message(account: &AcmeAccount) -> String {
    let email = account.email.as_deref().map_or_else(
        || "no email".to_owned(),
        |email| format!("the email {email}"),
    );
    format!(
        "Certificates are ordered from {} with {email}.",
        account.directory
    )
}
