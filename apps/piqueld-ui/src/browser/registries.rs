//! The **Registry logins** card of the `/settings` page: the logins
//! application image pulls send to container registries, set and deleted with
//! `settings:manage`. Passwords are write-only.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, badge, empty, icon, loaded, notice, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        RegistryHost, RegistryLogin, RegistryLoginSource, RegistryUsername, SavedRegistryLogin,
    },
};

/// The registry logins, with a form to set one and buttons to replace or
/// delete those set through the API.
#[component]
pub(super) fn RegistryLogins() -> impl IntoView {
    let actions = Actions {
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
        refresh: Refresh::new(),
        outcome: Outcome::new(),
        form: LoginForm::new(),
        opened: RwSignal::new(false),
    };
    let data = LocalResource::new(move || {
        actions.refresh.track();
        async move { Client::browser().registry_logins().await.user_error() }
    });
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Registry logins"</h3>
                    <p>
                        "Every application image pull from a registry sends its login, so deployments, promotions and restores can pull private images. A change applies to the next pull."
                    </p>
                </div>
                <Show when={move || actions.manage.get()}>
                    <button
                        type="button"
                        class="btn btn-sm btn-primary"
                        on:click={move |_| actions.edit(None)}
                    >
                        {icon(Icon::Plus)}
                        "Add login"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || actions.outcome.message.get().map(|(tone, message)| notice(tone, message))}
                {loaded(
                    data,
                    "Loading registry logins…",
                    move |logins| {
                        if logins.is_empty() {
                            return empty("No registry logins. Images pull without one.");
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
                                    <tbody>
                                        {logins
                                            .into_iter()
                                            .map(|login| actions.row(login))
                                            .collect_view()}
                                    </tbody>
                                </table>
                            </div>
                        }
                            .into_any()
                    },
                )}
            </div>
            <Modal title="Registry login" opened={actions.opened} busy={actions.outcome.busy}>
                {actions.form.view(actions)}
            </Modal>
        </section>
    }
}

/// What the card's buttons and dialog act on.
#[derive(Clone, Copy)]
struct Actions {
    /// Whether the account may set and delete logins.
    manage: Signal<bool>,
    /// Reloads the logins once a change is saved.
    refresh: Refresh,
    /// The change running, and what it did.
    outcome: Outcome,
    /// The dialog's fields.
    form: LoginForm,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
}

impl Actions {
    /// Opens the dialog on `login`, to replace it, or on a new one.
    fn edit(self, login: Option<&SavedRegistryLogin>) {
        self.form.load(login);
        self.opened.set(true);
    }

    /// Saves the dialog's login and closes it, or says why it can't.
    fn save(self) {
        let (host, login) = match self.form.take() {
            Ok(typed) => typed,
            Err(invalid) => return self.form.invalid.set(Some(invalid)),
        };
        self.opened.set(false);
        self.outcome.run(
            async move { Client::browser().put_registry_login(&host, &login).await },
            |saved| format!("Saved the login for {}.", saved.host),
            self.refresh,
        );
    }

    /// Deletes the login of `host`, once confirmed.
    fn delete(self, host: RegistryHost) {
        let message = format!("Delete the login for {host}? Pulls from it then go without one.");
        confirm("Delete login", message, move || {
            self.outcome.run(
                async move { Client::browser().delete_registry_login(&host).await },
                |()| "Login deleted.".into(),
                self.refresh,
            );
        });
    }

    /// The row of `login`: a login the configuration file sets has no
    /// buttons.
    fn row(self, login: SavedRegistryLogin) -> impl IntoView {
        let configured = login.source == RegistryLoginSource::Configured;
        let host = login.host.clone();
        let busy = move || self.outcome.busy.get();
        view! {
            <tr>
                <td>
                    <code>{host.to_string()}</code>
                </td>
                <td>{login.username.to_string()}</td>
                <td>
                    {if configured {
                        badge(Tone::Neutral, "Configuration file")
                    } else {
                        badge(Tone::Ok, "Stored")
                    }}
                </td>
                <td class="actions">
                    <Show when={move || self.manage.get() && !configured}>
                        <span class="btn-group btn-group-end">
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={
                                    let login = login.clone();
                                    move |_| self.edit(Some(&login))
                                }
                            >
                                "Replace"
                            </button>
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={busy}
                                on:click={
                                    let host = host.clone();
                                    move |_| self.delete(host.clone())
                                }
                            >
                                "Delete"
                            </button>
                        </span>
                    </Show>
                </td>
            </tr>
        }
    }
}

/// The dialog's fields: the registry, fixed when replacing a login, the
/// username and the password, which never comes back from the daemon.
#[derive(Clone, Copy)]
struct LoginForm {
    /// The registry's host.
    host: RwSignal<String>,
    /// The registry user.
    username: RwSignal<String>,
    /// The password or access token, cleared once sent.
    password: RwSignal<String>,
    /// Whether it replaces a login, whose registry then can't change.
    existing: RwSignal<bool>,
    /// Why the typed login can't be saved, if it can't.
    invalid: RwSignal<Option<String>>,
}

impl LoginForm {
    /// Empty fields.
    fn new() -> Self {
        Self {
            host: RwSignal::new(String::new()),
            username: RwSignal::new(String::new()),
            password: RwSignal::new(String::new()),
            existing: RwSignal::new(false),
            invalid: RwSignal::new(None),
        }
    }

    /// Shows `login`, without its password, or empty fields.
    fn load(self, login: Option<&SavedRegistryLogin>) {
        let (host, username) = login.map_or_else(Default::default, |login| {
            (login.host.to_string(), login.username.to_string())
        });
        self.host.set(host);
        self.username.set(username);
        self.password.set(String::new());
        self.existing.set(login.is_some());
        self.invalid.set(None);
    }

    /// The host and login as typed, clearing the password field, or why
    /// the host or the username can't be one.
    fn take(self) -> Result<(RegistryHost, RegistryLogin), String> {
        let host = RegistryHost::parse(self.host.get_untracked().trim())
            .map_err(|error| format!("The registry is invalid: {error}."))?;
        let username = RegistryUsername::parse(self.username.get_untracked().trim())
            .map_err(|error| format!("The username is invalid: {error}."))?;
        let login = RegistryLogin {
            username,
            password: self.password.get_untracked(),
        };
        self.password.set(String::new());
        Ok((host, login))
    }

    /// The fields, which `actions` saves.
    fn view(self, actions: Actions) -> impl IntoView {
        view! {
            <form
                class="stack-sm"
                on:submit={move |event| {
                    event.prevent_default();
                    actions.save();
                }}
            >
                <fieldset class="stack-sm" disabled={move || self.existing.get()}>
                    {text_field("Registry", self.host)}
                </fieldset>
                <p class="hint">
                    "As image references name it, such as " <code>"ghcr.io"</code> " or "
                    <code>"registry.example.com:5000"</code> "; Docker Hub is "
                    <code>"docker.io"</code> "."
                </p>
                {text_field("Username", self.username)}
                <label class="field">
                    <span>"Password or access token"</span>
                    <input
                        type="password"
                        autocomplete="new-password"
                        prop:value={move || self.password.get()}
                        on:input={move |event| self.password.set(event_target_value(&event))}
                    />
                </label>
                <p class="hint">"Stored encrypted and never shown again."</p>
                {move || self.invalid.get().map(|message| notice(Tone::Bad, message))}
                <div class="form-actions">
                    <button
                        type="submit"
                        class="btn btn-primary"
                        disabled={move || actions.outcome.busy.get()}
                    >
                        "Save login"
                    </button>
                </div>
            </form>
        }
    }
}
