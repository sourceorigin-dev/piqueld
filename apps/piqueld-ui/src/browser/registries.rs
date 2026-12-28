//! The registry logins card of the `/settings` page's Connections tab: the
//! logins application image pulls send to container registries, and the
//! dialog adding or changing one. Passwords are write-only.
use super::observability::{FormDialog, LoadForm, Refresh};
use super::ui::{Icon, Modal, Tone, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        RegistryHost, RegistryLoginRequest, RegistryLoginView, RegistryPassword, RegistryUsername,
    },
};

/// The registry logins, the configuration file's first, with buttons to add,
/// change and delete stored ones for accounts with `settings:manage`.
#[component]
pub(super) fn RegistryLogins() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().registry_logins().await.user_error() }
    });
    let card = Card {
        refresh,
        dialog: FormDialog::new(LoginForm::new()),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Container registries"</h3>
                    <p>"Pull private application images with a login for each registry."</p>
                    {super::ui::guide("applications/private-registries", "Private registries guide")}
                </div>
                <Show when={move || card.manage.get()}>
                    <button type="button" class="btn btn-sm" on:click={move |_| card.dialog.edit(None)}>
                        {Icon::Plus.view()}
                        "Add login"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.dialog.opened.get())
                        .then(|| card.dialog.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading registry logins…", move |logins| card.logins(logins))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The card's state, shared by its rows and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the logins.
    refresh: Refresh,
    /// The dialog adding or changing a login.
    dialog: FormDialog<LoginForm>,
    /// Whether the account may change logins.
    manage: Signal<bool>,
}

impl Card {
    /// Sends the dialog's login, which the daemon checks with the registry,
    /// closing the dialog once saved. It stays open on a refusal.
    fn save(self) {
        let (host, request) = match self.dialog.form.request() {
            Ok(typed) => typed,
            Err(message) => return self.dialog.outcome.message.set(Some((Tone::Bad, message))),
        };
        self.dialog.outcome.run(
            async move { Client::browser().put_registry_login(&host, &request).await },
            move |saved| {
                self.dialog.opened.set(false);
                self.dialog.form.load(None);
                format!(
                    "Saved the login for {}. The next pull from it uses it.",
                    saved.host
                )
            },
            self.refresh,
        );
    }

    /// Asks, then deletes the stored login of `host`, which the configuration
    /// file's login replaces when `pinned`.
    fn delete(self, host: RegistryHost, pinned: bool) {
        let message = if pinned {
            format!(
                "Delete the saved login for {host}? The configuration file's login stays in use."
            )
        } else {
            format!("Delete the login for {host}? Pulls from it then go without one.")
        };
        confirm("Delete login", message, move || {
            self.dialog.outcome.run(
                async move { Client::browser().delete_registry_login(&host).await },
                |()| "Login deleted.".into(),
                self.refresh,
            );
        });
    }

    /// The table of `logins`, or a badge when there are none.
    fn logins(self, logins: Vec<RegistryLoginView>) -> AnyView {
        if logins.is_empty() {
            return Tone::Neutral.badge("No logins");
        }
        view! {
            <div class="table-wrap">
                <table class="table">
                    <thead>
                        <tr>
                            <th>"Registry"</th>
                            <th>"Username"</th>
                            <th>"Set in"</th>
                            <th></th>
                        </tr>
                    </thead>
                    <tbody>{logins.into_iter().map(|login| self.row(login)).collect_view()}</tbody>
                </table>
            </div>
        }
        .into_any()
    }

    /// The row of `login`. One the configuration file pins can only have the
    /// stored login it overrides deleted.
    fn row(self, login: RegistryLoginView) -> impl IntoView {
        let busy = move || self.dialog.outcome.busy.get();
        let pinned = login.pinned;
        let removable = !pinned || login.overrides_stored;
        let host = login.host.clone();
        view! {
            <tr>
                <td><code>{host.to_string()}</code></td>
                <td>{login.username.to_string()}</td>
                <td>
                    {if pinned { Tone::Neutral.badge("Configuration file") } else { Tone::Ok.badge("Stored") }}
                    {login.overrides_stored.then(|| view! { <small class="muted">" Overrides a stored login"</small> })}
                </td>
                <td class="actions">
                    <Show when={move || self.manage.get()}>
                        <span class="btn-group btn-group-end">
                            {(!pinned).then(|| {
                                let login = login.clone();
                                view! {
                                    <button type="button" class="btn btn-sm" disabled={busy}
                                        on:click={move |_| self.dialog.edit(Some(&login))}>
                                        "Edit"
                                    </button>
                                }
                            })}
                            {removable.then(|| {
                                let host = host.clone();
                                view! {
                                    <button type="button" class="btn btn-ghost btn-sm" disabled={busy}
                                        on:click={move |_| self.delete(host.clone(), pinned)}>
                                        {if pinned { "Delete saved" } else { "Delete" }}
                                    </button>
                                }
                            })}
                        </span>
                    </Show>
                </td>
            </tr>
        }
    }

    /// The dialog adding or changing a login.
    fn dialog(self) -> impl IntoView {
        let busy = move || self.dialog.outcome.busy.get();
        view! {
            <Modal
                title={Signal::derive(move || {
                    if self.dialog.form.existing.get() { "Edit registry login" } else { "Add registry login" }
                })}
                opened={self.dialog.opened}
                busy={self.dialog.outcome.busy}
                on_close={Callback::new(move |()| self.dialog.close())}
            >
                <form class="stack-sm" novalidate on:submit={move |event| {
                    event.prevent_default();
                    self.save();
                }}>
                    <fieldset class="stack-sm" disabled={busy}>
                        {self.dialog.form.view()}
                    </fieldset>
                    {move || self.dialog.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                    <div class="form-actions">
                        <button type="submit" class="btn btn-primary" disabled={busy}>
                            {move || if busy() { "Checking with the registry…" } else { "Save login" }}
                        </button>
                    </div>
                </form>
            </Modal>
        }
    }
}

/// The dialog's fields: the registry, fixed when changing a login, the
/// username and the password, which never comes back from the daemon.
#[derive(Clone, Copy)]
struct LoginForm {
    /// The registry's host.
    host: RwSignal<String>,
    /// The registry user.
    username: RwSignal<String>,
    /// The password or access token; empty keeps the stored one.
    password: RwSignal<String>,
    /// Whether it changes a stored login, whose registry then can't change.
    existing: RwSignal<bool>,
}

impl LoginForm {
    /// Empty fields.
    fn new() -> Self {
        Self {
            host: RwSignal::new(String::new()),
            username: RwSignal::new(String::new()),
            password: RwSignal::new(String::new()),
            existing: RwSignal::new(false),
        }
    }

    /// The host and request as typed, or why they can't be sent. An empty
    /// password keeps the stored one.
    fn request(self) -> Result<(RegistryHost, RegistryLoginRequest), String> {
        let host = RegistryHost::parse(self.host.get_untracked().trim())
            .map_err(|error| format!("The registry is invalid: {error}."))?;
        let username = RegistryUsername::parse(self.username.get_untracked().trim())
            .map_err(|error| format!("The username is invalid: {error}."))?;
        let typed = self.password.get_untracked();
        let password = (!typed.trim().is_empty())
            .then(|| RegistryPassword::parse(&typed))
            .transpose()
            .map_err(|error| format!("The password is invalid: {error}."))?;
        Ok((host, RegistryLoginRequest { username, password }))
    }

    /// The fields.
    fn view(self) -> impl IntoView {
        view! {
            <fieldset class="stack-sm" disabled={move || self.existing.get()}>
                {text_field("Registry", self.host)}
            </fieldset>
            <p class="hint">
                "As image references name it, such as " <code>"ghcr.io"</code> " or "
                <code>"registry.example.com:5000"</code> ". Docker Hub is " <code>"docker.io"</code> "."
            </p>
            {text_field("Username", self.username)}
            <label class="field">
                <span>"Password or access token"</span>
                <input
                    type="password"
                    autocomplete="new-password"
                    placeholder={move || self.existing.get().then_some("Leave empty to keep the current password")}
                    prop:value={move || self.password.get()}
                    on:input={move |event| self.password.set(event_target_value(&event))}
                />
            </label>
            <p class="hint">"piqueld checks it with the registry, then stores it encrypted. It's never shown again."</p>
        }
    }
}

impl LoadForm for LoginForm {
    type Item = RegistryLoginView;

    /// Shows `login`, without its password, or empty fields.
    fn load(self, login: Option<&RegistryLoginView>) {
        self.host
            .set(login.map_or_else(String::new, |login| login.host.to_string()));
        self.username
            .set(login.map_or_else(String::new, |login| login.username.to_string()));
        self.password.set(String::new());
        self.existing.set(login.is_some());
    }
}
