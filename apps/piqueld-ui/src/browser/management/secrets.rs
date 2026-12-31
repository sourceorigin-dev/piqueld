//! Write-only secret values, their access lists, and saved file references.
use super::super::ui::{
    Icon, Tone, add_button, checkbox, empty, loading, member_checkbox, remove_button, text_field,
    when,
};
use super::super::{ClientErrorExt, confirm, confirm_if};
use super::{Draft, EditorContext, Rows, editor};
use crate::secrets::DeclarationDraft;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use piqueld_client::{
    ApplicationManifest, Client, ClientError, EnvironmentAccess, EnvironmentId, EnvironmentView,
    MountedSecret, SecretAccess, SecretEncoding, SecretMetadata, SecretMount, StoredSecret,
    Template,
    access::AppPermission,
    edit::{ApplicationEdit, ServiceEdit},
};
use std::collections::BTreeSet;

/// Outcome messages shared by the secret views: an error with its diagnostic
/// link, or a success notice.
#[derive(Clone, Copy)]
struct Feedback {
    /// The editor showing it, busy while a request runs.
    context: EditorContext,
    /// The error shown to the user; `None` when there is none.
    error: RwSignal<Option<String>>,
    /// ID of the diagnostic event behind `error`, for a link to it.
    diagnostic: RwSignal<Option<String>>,
    /// The success message shown to the user; empty when there is none.
    notice: RwSignal<String>,
}

impl Feedback {
    /// Creates feedback of the enclosing editor, with nothing to show.
    fn new() -> Self {
        Self {
            context: editor(),
            error: RwSignal::new(None),
            diagnostic: RwSignal::new(None),
            notice: RwSignal::new(String::new()),
        }
    }

    /// Shows `message` for the failed request `error`, with its diagnostic.
    fn fail(self, message: String, error: &ClientError) {
        self.notice.set(String::new());
        self.diagnostic.set(error.diagnostic_id());
        self.error.set(Some(message));
    }

    /// Shows `message` instead of any earlier outcome.
    fn succeed(self, message: &str) {
        self.clear();
        self.notice.set(message.into());
    }

    /// Hides the last outcome.
    fn clear(self) {
        self.diagnostic.set(None);
        self.error.set(None);
        self.notice.set(String::new());
    }

    /// Sends `request` while the editor is busy, replacing the last outcome,
    /// then runs `done` with its response or `failed` with its error, unless
    /// the editor unmounted meanwhile.
    fn send<T: 'static>(
        self,
        request: impl Future<Output = Result<T, ClientError>> + 'static,
        done: impl FnOnce(T) + 'static,
        failed: impl FnOnce(ClientError) + 'static,
    ) {
        self.context.busy.set(true);
        self.clear();
        spawn_local(async move {
            let result = request.await;
            if !self.context.mounted() {
                return;
            }
            match result {
                Ok(response) => done(response),
                Err(error) => failed(error),
            }
            self.context.busy.set(false);
        });
    }

    /// The error with its diagnostic link, shown with `events:read`, or the
    /// success notice.
    fn view(self) -> impl IntoView {
        view! {
            {move || {
                self.error
                    .get()
                    .map(|e| {
                        Tone::Bad.notice(view! {
                                <span>{e}</span>
                                {self
                                    .diagnostic
                                    .get()
                                    .filter(|_| self.context.can(AppPermission::EventsRead))
                                    .map(|id| {
                                        view! {
                                            <A href={format!(
                                                "/dashboard/errors/{id}",
                                            )}>"Diagnostic details"</A>
                                        }
                                    })}
                            })
                    })
            }}
            {move || {
                (!self.notice.get().is_empty()).then(|| Tone::Ok.notice(self.notice.get()))
            }}
        }
    }
}

/// Secrets read from the daemon, listed by a card. Changes to them are
/// disabled until the list is loaded, and after a failed change until it is
/// loaded again.
struct SecretList<T: Send + Sync + 'static> {
    /// The secrets last read.
    items: RwSignal<Vec<T>>,
    /// Whether `items` is loaded: false during a read, and after a failed read
    /// or change.
    ready: RwSignal<bool>,
    /// The outcome of changing the secrets.
    feedback: Feedback,
    /// The error of the last read, cleared by one that succeeds.
    failure: Feedback,
    /// Reads the secrets again, in place of a read still running.
    reload: Callback<()>,
}

impl<T: Send + Sync + 'static> Clone for SecretList<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for SecretList<T> {}

impl<T: Send + Sync + 'static> SecretList<T> {
    /// Reads the list with `request`, now and on each `reload`. Changes to it
    /// report in `feedback`, and a failed read's error starts with `name`.
    fn load<F: Future<Output = Result<Vec<T>, ClientError>>>(
        name: &'static str,
        feedback: Feedback,
        request: impl Fn() -> F + Copy + Send + Sync + 'static,
    ) -> Self {
        let items = RwSignal::new(Vec::new());
        let ready = RwSignal::new(false);
        let failure = Feedback::new();
        let latest = StoredValue::new(0_u64);
        let reload = Callback::new(move |()| {
            latest.update_value(|read| *read += 1);
            let read = latest.get_value();
            ready.set(false);
            spawn_local(async move {
                let result = request().await;
                if latest.try_get_value() != Some(read) {
                    return;
                }
                match result {
                    Ok(loaded) => {
                        failure.clear();
                        items.set(loaded);
                        ready.set(true);
                    }
                    Err(e) => failure.fail(format!("{name}: {}", e.user_message()), &e),
                }
            });
        });
        reload.run(());
        Self {
            items,
            ready,
            feedback,
            failure,
            reload,
        }
    }

    /// Whether changes to the secrets are disallowed.
    fn blocked(self) -> bool {
        self.feedback.context.blocked() || !self.ready.get()
    }

    /// Shows the failed change's `error` followed by `advice`, and disables
    /// changes until the list is loaded again.
    fn fail(self, error: &ClientError, advice: &str) {
        self.ready.set(false);
        self.feedback
            .fail(format!("{} {advice}", error.user_message()), error);
    }

    /// What stands in for a table without rows: `none` once loaded, nothing
    /// while an error shows, else a loading message.
    fn placeholder(self, none: &'static str) -> AnyView {
        if self.ready.get() {
            empty(none)
        } else if self.feedback.error.get().is_none() && self.failure.error.get().is_none() {
            loading("Loading secrets…")
        } else {
            ().into_any()
        }
    }
}

/// Badge of a secret's state: being deleted, its value discarded, or `held`.
fn status_badge(metadata: &SecretMetadata, held: &'static str) -> AnyView {
    if metadata.deleting {
        Tone::Warn.badge("deletion pending")
    } else if metadata.unavailable {
        Tone::Bad.badge("value discarded")
    } else {
        Tone::Ok.badge(held)
    }
}

/// The access list a secret form edits: every environment, or the checked
/// environment IDs, and whether previews may mount the secret.
#[derive(Clone, Copy)]
struct AccessForm {
    /// Whether every environment may mount the secret.
    all: RwSignal<bool>,
    /// The environments that may mount it when `all` is unchecked.
    allowed: RwSignal<BTreeSet<EnvironmentId>>,
    /// Whether previews may mount it.
    previews: RwSignal<bool>,
}

impl AccessForm {
    /// Creates a form granting every environment, and no previews.
    fn new() -> Self {
        Self {
            all: RwSignal::new(true),
            allowed: RwSignal::new(BTreeSet::new()),
            previews: RwSignal::new(false),
        }
    }

    /// Shows `access` in the form.
    fn load(self, access: &SecretAccess) {
        match &access.environments {
            EnvironmentAccess::All => {
                self.all.set(true);
                self.allowed.set(BTreeSet::new());
            }
            EnvironmentAccess::Only(ids) => {
                self.all.set(false);
                self.allowed.set(ids.clone());
            }
        }
        self.previews.set(access.previews);
    }

    /// The access the form shows.
    fn access(self) -> SecretAccess {
        SecretAccess {
            environments: if self.all.get_untracked() {
                EnvironmentAccess::All
            } else {
                EnvironmentAccess::Only(self.allowed.get_untracked())
            },
            previews: self.previews.get_untracked(),
        }
    }

    /// Checkboxes for every environment, all of them, and previews.
    fn view(self) -> impl IntoView {
        let context = editor();
        view! {
            <div class="stack-sm">
                <span>"Who may mount it"</span>
                {checkbox("Every environment, including ones created later", self.all)}
                <div hidden={move || self.all.get()} class="stack-sm">
                    <For
                        each={move || context.saved.get().environments}
                        key={|environment| environment.id.clone()}
                        children={move |environment| {
                            view! {
                                <label class="checkbox">
                                    {member_checkbox(self.allowed, environment.id)}
                                    {environment.name.to_string()}
                                </label>
                            }
                        }}
                    />
                </div>
                {checkbox("Previews", self.previews)}
                <p class="hint">
                    "Access applies to later deployments; running ones keep their versions."
                </p>
            </div>
        }
    }
}

/// The secret store as `StoredSecrets` shows it: its list, and the form saving
/// a value and access list under a name.
#[derive(Clone, Copy)]
struct SecretStore {
    /// The application's editor.
    context: EditorContext,
    /// On an environment's page, the names of the secrets its manifest mounts.
    mounts: Option<Signal<BTreeSet<String>>>,
    /// Called after every write.
    changed: Option<Callback<()>>,
    /// The application's stored secrets.
    list: SecretList<StoredSecret>,
    /// The name typed in the form, of a new secret or a stored one.
    name: RwSignal<String>,
    /// The value typed in the form.
    value: RwSignal<String>,
    /// The access list chosen in the form.
    access: AccessForm,
}

impl SecretStore {
    /// Loads the store. The form's access list starts as a new secret's, and
    /// follows the stored secret named in the form, if there is one.
    fn new(mounts: Option<Signal<BTreeSet<String>>>, changed: Option<Callback<()>>) -> Self {
        let context = editor();
        let store = Self {
            context,
            mounts,
            changed,
            list: SecretList::load("Secret store", Feedback::new(), move || {
                let id = context.id();
                async move { Client::browser().stored_secrets(&id).await }
            }),
            name: RwSignal::new(String::new()),
            value: Draft::new("secret-value".into(), String::new()).value,
            access: AccessForm::new(),
        };
        store.access.load(&store.default_access());
        Effect::new(move |editing: Option<bool>| {
            let access = store.named().map(|secret| secret.access);
            match &access {
                Some(access) => store.access.load(access),
                None if editing == Some(true) => store.access.load(&store.default_access()),
                None => {}
            }
            access.is_some()
        });
        store
    }

    /// The environment whose page shows the store; `None` on the
    /// application's.
    fn scope(self) -> Option<EnvironmentView> {
        self.mounts
            .and_then(|_| self.context.selected_environment())
    }

    /// The access list a new secret starts with.
    fn default_access(self) -> SecretAccess {
        match self.scope() {
            Some(environment) if environment.preview().is_some() => SecretAccess {
                environments: EnvironmentAccess::Only(BTreeSet::new()),
                previews: true,
            },
            Some(environment) => SecretAccess {
                environments: EnvironmentAccess::Only(BTreeSet::from([environment.id])),
                previews: false,
            },
            None => SecretAccess::default(),
        }
    }

    /// Whether the caller may write secrets.
    fn writable(self) -> bool {
        self.context.can(AppPermission::SecretsWrite)
    }

    /// The stored secret named in the form.
    fn named(self) -> Option<StoredSecret> {
        let name = self.name.get();
        self.list.items.with(|items| {
            items
                .iter()
                .find(|secret| secret.metadata.name == name)
                .cloned()
        })
    }

    /// The secrets the card lists.
    fn shown(self) -> Vec<StoredSecret> {
        let scope = self.scope();
        let mounts = self.mounts.map_or_default(|mounts| mounts.get());
        self.list
            .items
            .get()
            .into_iter()
            .filter(|secret| {
                scope.as_ref().is_none_or(|environment| {
                    secret.access.allows(environment) || mounts.contains(&secret.metadata.name)
                })
            })
            .collect()
    }

    /// Shows `message` for a completed write and runs `changed`.
    fn succeed(self, message: &str) {
        self.list.feedback.succeed(message);
        if let Some(changed) = self.changed {
            changed.run(());
        }
    }

    /// Puts the written `secret` in the list, shows `message` and runs
    /// `changed`.
    fn saved(self, secret: StoredSecret, message: &str) {
        self.list.items.update(|items| {
            items.retain(|s| s.metadata.name != secret.metadata.name);
            items.push(secret);
            items.sort_by(|a, b| a.metadata.name.cmp(&b.metadata.name));
        });
        self.succeed(message);
    }

    /// Shows the failed write's `error` and disables changes until the list is
    /// loaded again.
    fn failed(self, error: &ClientError) {
        self.list.fail(
            error,
            "Refresh before another secret change. Any submitted value has been cleared.",
        );
    }

    /// Saves the form's value, after confirmation when it replaces a stored
    /// one, and its access list when it differs from the stored one.
    fn write(self) {
        if self.list.blocked() {
            return;
        }
        let name = self.name.get_untracked();
        let (generation, current) = untrack(move || self.named())
            .map(|secret| (secret.metadata.generation, secret.access))
            .unzip();
        let generation = generation.unwrap_or(0);
        let message = format!(
            "Replace {name}? Running deployments keep their current version. A later Deploy will use the replacement."
        );
        confirm_if(generation > 0, "Replace secret", message, move || {
            let bytes = self.value.get_untracked().into_bytes();
            self.value.set(String::new());
            let access =
                Some(self.access.access()).filter(|access| current.as_ref() != Some(access));
            let expected = current.filter(|_| access.is_some());
            let id = self.context.id();
            self.list.feedback.send(
                async move {
                    Client::browser()
                        .put_stored_secret(
                            &id,
                            &name,
                            generation,
                            bytes,
                            access.as_ref(),
                            expected.as_ref(),
                        )
                        .await
                },
                move |secret| self.saved(secret, "Secret saved. Deploy to use its new version."),
                move |error| self.failed(&error),
            );
        });
    }

    /// Saves the form's access list only.
    fn save_access(self) {
        if self.list.blocked() {
            return;
        }
        let expected = untrack(move || self.named()).map(|secret| secret.access);
        let (id, name) = (self.context.id(), self.name.get_untracked());
        let access = self.access.access();
        self.list.feedback.send(
            async move {
                Client::browser()
                    .set_secret_access(&id, &name, &access, expected.as_ref())
                    .await
            },
            move |secret| self.saved(secret, "Access saved. It applies to later deployments."),
            move |error| self.failed(&error),
        );
    }

    /// Deletes `secret` after confirmation.
    fn remove(self, secret: SecretMetadata) {
        if self.list.blocked() {
            return;
        }
        let message = format!(
            "Delete {} from every environment, with its retained versions? Secrets still in use cannot be deleted.",
            secret.name
        );
        let id = self.context.id();
        let name = secret.name.clone();
        confirm("Delete secret", message, move || {
            self.list.feedback.send(
                async move {
                    Client::browser()
                        .delete_stored_secret(&id, &secret.name, secret.generation)
                        .await
                },
                move |()| {
                    self.list
                        .items
                        .update(|items| items.retain(|s| s.metadata.name != name));
                    self.succeed("Secret deleted.");
                },
                move |error| self.failed(&error),
            );
        });
    }

    /// The table of the shown secrets, or what stands in for it.
    fn table(self) -> AnyView {
        let shown = self.shown();
        if shown.is_empty() {
            return self.list.placeholder(if self.scope().is_some() {
                "No stored secret this environment may mount."
            } else {
                "No secrets stored for this application."
            });
        }
        let environments = self.context.saved.with(|saved| saved.environments.clone());
        view! {
            <table class="table">
                <thead>
                    <tr>
                        <th>"Name"</th>
                        <th class="num">"Version"</th>
                        <th>"Updated"</th>
                        <th>"Mountable by"</th>
                        <th>"Status"</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody>
                    {shown
                        .into_iter()
                        .map(|secret| self.row(secret, &environments))
                        .collect_view()}
                </tbody>
            </table>
        }
        .into_any()
    }

    /// The table row of `secret`, naming those of `environments` that may mount
    /// it. Its Edit button puts the secret's name in the form.
    fn row(self, secret: StoredSecret, environments: &[EnvironmentView]) -> AnyView {
        let access = secret.access.describe(environments);
        let metadata = secret.metadata;
        let selected = metadata.name.clone();
        let deleting = metadata.deleting;
        view! {
            <tr>
                <td>
                    <strong>{metadata.name.clone()}</strong>
                </td>
                <td class="num">{metadata.generation}</td>
                <td class="muted">{when(metadata.updated_at_ms)}</td>
                <td>{access}</td>
                <td>{status_badge(&metadata, "stored")}</td>
                <td class="actions">
                    <span class="btn-group btn-group-end" hidden={move || !self.writable()}>
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={move || self.list.blocked() || deleting}
                            on:click={move |_| self.name.set(selected.clone())}
                        >
                            "Edit"
                        </button>
                        <button
                            type="button"
                            class="btn btn-ghost btn-sm"
                            disabled={move || self.list.blocked()}
                            on:click={move |_| self.remove(metadata.clone())}
                        >
                            "Delete"
                        </button>
                    </span>
                </td>
            </tr>
        }
        .into_any()
    }

    /// The form saving a secret's value and access list, or only the latter.
    fn form(self) -> AnyView {
        view! {
            <fieldset
                class="stack-sm"
                hidden={move || !self.writable()}
                disabled={move || self.list.blocked()}
            >
                <div class="section-header">
                    <h4>"Save a secret"</h4>
                </div>
                {text_field("Secret name", self.name)}
                <label class="field">
                    <span>"Value"</span>
                    <textarea
                        autocomplete="off"
                        spellcheck="false"
                        rows="3"
                        prop:value={move || self.value.get()}
                        on:input={move |e| self.value.set(event_target_value(&e))}
                    ></textarea>
                </label>
                <p class="hint">
                    "The value is cleared when submitted. Use the CLI for binary secret files."
                </p>
                {self.access.view()}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn"
                        disabled={move || self.named().is_none()}
                        on:click={move |_| self.save_access()}
                    >
                        "Save access only"
                    </button>
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || {
                            self.name.get().is_empty() || self.value.get().is_empty()
                                || self.named().is_some_and(|secret| secret.metadata.deleting)
                        }}
                        on:click={move |_| self.write()}
                    >
                        "Save secret"
                    </button>
                </div>
            </fieldset>
        }
        .into_any()
    }
}

/// The application's secret store: manually set values (never read back),
/// their versions and access lists. Value writes are guarded by generation
/// and clear the value field as soon as they are submitted; writes that
/// change access are guarded by the access the form read. After a failure,
/// actions stay disabled until the list is refreshed. On an environment's
/// page, given the secrets its manifest `mounts`, it lists only the secrets
/// that environment may mount or mounts, and new ones default to it alone;
/// `changed` runs after every write. Writing needs `secrets:write`.
#[component]
pub(super) fn StoredSecrets(
    /// Names of the secrets the shown environment's manifest mounts.
    #[prop(optional, into)]
    mounts: Option<Signal<BTreeSet<String>>>,
    /// Called after every write.
    #[prop(optional)]
    changed: Option<Callback<()>>,
) -> impl IntoView {
    let store = SecretStore::new(mounts, changed);
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Secret store"</h3>
                    <p>
                        {move || {
                            if store.scope().is_some() {
                                "Manually set values this environment may mount or mounts, from the application's store, write-only. New ones may be mounted by this environment only (by previews, on a preview), unless you choose otherwise; deploying or promoting it while it mounts a secret it may not use fails before rollout."
                            } else {
                                "Manually set values, shared by this application's environments and write-only. Each lists the environments that may mount it; deploying an environment that mounts a secret it may not use fails before rollout."
                            }
                        }}
                    </p>
                </div>
                <button
                    type="button"
                    class="btn btn-sm"
                    disabled={move || store.context.blocked()}
                    on:click={move |_| store.list.reload.run(())}
                >
                    {Icon::Refresh.view()}
                    "Refresh"
                </button>
            </header>
            <div class="stack-sm">
                {store.list.feedback.view()}
                {store.list.failure.view()}
                {move || {
                    store
                        .list
                        .items
                        .with(|items| items.iter().any(|s| s.metadata.unavailable))
                        .then(|| {
                            Tone::Warn.notice(
                                "Some values were discarded by secret key recovery. Supply a replacement value for each, then deploy.",
                            )
                        })
                }}
                <div class="table-wrap">{move || store.table()}</div>
                {store.form()}
            </div>
        </section>
    }
}

/// What the environment's Settings tab can do to a generated secret.
#[derive(Clone, Copy)]
enum GeneratedAction {
    /// Generate a new version for the next deployment.
    Regenerate,
    /// Delete the value, so a later deployment generates a new one.
    Delete,
}

impl GeneratedAction {
    /// The label of the button that starts the action.
    fn label(self) -> &'static str {
        match self {
            Self::Regenerate => "Regenerate",
            Self::Delete => "Delete",
        }
    }

    /// The question asking to confirm the action on the secret `name`.
    fn confirmation(self, name: &str) -> String {
        match self {
            Self::Regenerate => format!(
                "Generate a new value for {name}? Running deployments keep their current version. A later Deploy will use the new one."
            ),
            Self::Delete => format!(
                "Delete the generated value of {name} and its retained versions? A later deployment generates a new value. Secrets still in use cannot be deleted."
            ),
        }
    }

    /// The message shown once the action succeeded.
    fn success(self) -> &'static str {
        match self {
            Self::Regenerate => "New value generated. Deploy to use it.",
            Self::Delete => "Secret deleted.",
        }
    }

    /// Applies the action to `secret` of `environment`, returning the
    /// regenerated secret.
    async fn send(
        self,
        environment: &str,
        secret: &SecretMetadata,
    ) -> Result<Option<SecretMetadata>, ClientError> {
        let client = Client::browser();
        match self {
            Self::Regenerate => client
                .regenerate_secret(environment, &secret.name, secret.generation)
                .await
                .map(Some),
            Self::Delete => client
                .delete_secret(environment, &secret.name, secret.generation)
                .await
                .map(|()| None),
        }
    }
}

/// The secrets of the shown environment, as its Settings tab lists them.
#[derive(Clone, Copy)]
struct EnvironmentSecretLists {
    /// The application's editor.
    context: EditorContext,
    /// Metadata of the secrets generated for the environment.
    generated: SecretList<SecretMetadata>,
    /// The application's stored secrets.
    stored: SecretList<StoredSecret>,
}

impl EnvironmentSecretLists {
    /// Loads both lists, whose changes share their feedback.
    fn new() -> Self {
        let context = editor();
        let feedback = Feedback::new();
        Self {
            context,
            generated: SecretList::load("Generated secrets", feedback, move || {
                let id = context.environment_id();
                async move { Client::browser().secrets(&id).await }
            }),
            stored: SecretList::load("Secret store", feedback, move || {
                let id = context.id();
                async move { Client::browser().stored_secrets(&id).await }
            }),
        }
    }

    /// Each secret the environment's manifest mounts, with where it comes
    /// from; `None` while the manifest is unknown.
    fn mounted(self) -> Option<Vec<(String, MountedSecret)>> {
        let environment = self.context.selected_environment()?;
        let template = self.context.environment_manifest()?;
        Some(
            self.stored
                .items
                .with(|stored| MountedSecret::list(&template, &environment, stored)),
        )
    }

    /// Applies `action` to the generated `secret`, after confirmation.
    fn act(self, action: GeneratedAction, secret: SecretMetadata) {
        if self.generated.blocked() {
            return;
        }
        let message = action.confirmation(&secret.name);
        let id = self.context.environment_id();
        let name = secret.name.clone();
        confirm(action.label(), message, move || {
            self.generated.feedback.send(
                async move { action.send(&id, &secret).await },
                move |replacement| {
                    self.generated.items.update(|items| {
                        items.retain(|s| s.name != name);
                        items.extend(replacement);
                        items.sort_by(|a, b| a.name.cmp(&b.name));
                    });
                    self.generated.feedback.succeed(action.success());
                },
                move |error| {
                    self.generated
                        .fail(&error, "Refresh, then retry if cleanup is pending.");
                },
            );
        });
    }

    /// The card of the secrets the manifest mounts, whose Refresh reads both
    /// lists again.
    fn mounted_card(self) -> AnyView {
        view! {
            <section class="card">
                <header>
                    <div>
                        <h3>"Mounted secrets"</h3>
                        <p>
                            "Where each secret this environment's manifest mounts comes from. Set stored values below."
                        </p>
                    </div>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || self.context.blocked()}
                        on:click={move |_| {
                            self.stored.reload.run(());
                            self.generated.reload.run(());
                        }}
                    >
                        {Icon::Refresh.view()}
                        "Refresh"
                    </button>
                </header>
                <div class="stack-sm">
                    {self.generated.feedback.view()}
                    {self.generated.failure.view()}
                    {self.stored.failure.view()}
                    <div class="table-wrap">{move || self.mounted_table()}</div>
                </div>
            </section>
        }
        .into_any()
    }

    /// The table of the secrets the manifest mounts, or why it has none. Until
    /// the store is read, a secret from it has no known value.
    fn mounted_table(self) -> AnyView {
        let Some(mounted) = self.mounted() else {
            return empty(if self.context.selected_promoted() {
                "Its source has no release to promote yet."
            } else {
                "Deploy this environment to fetch the secrets its branch mounts."
            });
        };
        if mounted.is_empty() {
            return empty("No secrets are mounted in this environment.");
        }
        let unread = (!self.stored.ready.get()).then(|| {
            if self.stored.failure.error.get().is_none() {
                "loading…"
            } else {
                "unknown"
            }
        });
        view! {
            <table class="table">
                <thead>
                    <tr>
                        <th>"Name"</th>
                        <th>"Value"</th>
                    </tr>
                </thead>
                <tbody>
                    {mounted
                        .into_iter()
                        .map(|(name, source)| {
                            let tone = match source {
                                MountedSecret::Generated | MountedSecret::Stored { .. } => Tone::Ok,
                                MountedSecret::Missing => Tone::Warn,
                                MountedSecret::Denied | MountedSecret::Unavailable => Tone::Bad,
                            };
                            let value = match unread {
                                Some(unread) if source != MountedSecret::Generated => {
                                    Tone::Neutral.badge(unread)
                                }
                                _ => tone.badge(source.to_string()),
                            };
                            view! {
                                <tr>
                                    <td>
                                        <strong>{name}</strong>
                                    </td>
                                    <td>{value}</td>
                                </tr>
                            }
                        })
                        .collect_view()}
                </tbody>
            </table>
        }
        .into_any()
    }

    /// The card of the values generated for the environment.
    fn generated_card(self) -> AnyView {
        view! {
            <section class="card">
                <header>
                    <div>
                        <h3>"Generated secrets"</h3>
                        <p>
                            "Values piqueld generated for this environment, never shared with another one, for the secrets the application's Configuration tab declares. Running deployments keep their versions."
                        </p>
                    </div>
                </header>
                <div class="table-wrap">{move || self.generated_table()}</div>
            </section>
        }
        .into_any()
    }

    /// The table of the generated values, or what stands in for it.
    fn generated_table(self) -> AnyView {
        let generated = self.generated.items.get();
        if generated.is_empty() {
            return self
                .generated
                .placeholder("No secrets generated for this environment.");
        }
        view! {
            <table class="table">
                <thead>
                    <tr>
                        <th>"Name"</th>
                        <th class="num">"Version"</th>
                        <th>"Updated"</th>
                        <th>"Status"</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody>
                    {generated
                        .into_iter()
                        .map(|secret| self.generated_row(&secret))
                        .collect_view()}
                </tbody>
            </table>
        }
        .into_any()
    }

    /// The row of a generated `secret`, with a button per `GeneratedAction`.
    fn generated_row(self, secret: &SecretMetadata) -> AnyView {
        view! {
            <tr>
                <td>
                    <strong>{secret.name.clone()}</strong>
                </td>
                <td class="num">{secret.generation}</td>
                <td class="muted">{when(secret.updated_at_ms)}</td>
                <td>{status_badge(secret, "generated")}</td>
                <td class="actions">
                    {[GeneratedAction::Regenerate, GeneratedAction::Delete]
                        .map(|action| {
                            let secret = secret.clone();
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-ghost btn-sm"
                                    hidden={move || {
                                        !self.context.can(AppPermission::SecretsWrite)
                                    }}
                                    disabled={move || self.generated.blocked()}
                                    on:click={move |_| self.act(action, secret.clone())}
                                >
                                    {action.label()}
                                </button>
                            }
                        })}
                </td>
            </tr>
        }
        .into_any()
    }
}

/// An environment's secrets, on its Settings tab: where each secret the
/// manifest it deploys mounts comes from, and its generated values (never
/// read back), which holders of `secrets:write` can regenerate for the next
/// deployment, or delete so a later deployment generates new ones.
#[component]
pub(super) fn EnvironmentSecrets() -> impl IntoView {
    let secrets = EnvironmentSecretLists::new();
    let mounts = Signal::derive(move || {
        secrets
            .mounted()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<BTreeSet<_>>()
    });
    view! {
        <div class="stack">
            {secrets.mounted_card()}
            <StoredSecrets mounts={mounts} changed={secrets.stored.reload} />
            {secrets.generated_card()}
        </div>
    }
}

/// Editor for the secrets piqueld generates, `spec.secrets`. Saving replaces
/// every declaration; values already generated are kept.
#[component]
fn GeneratedSecretSettings() -> impl IntoView {
    let context = editor();
    let draft = Draft::synced("generated-secrets", DeclarationDraft::rows);
    let secrets = draft.value;
    let save = move || match secrets
        .get_untracked()
        .into_iter()
        .map(DeclarationDraft::declaration)
        .collect()
    {
        Ok(saved) => draft.save(
            ApplicationEdit::GeneratedSecrets(saved),
            DeclarationDraft::rows,
        ),
        Err(message) => context.set_error(Some(message)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Generated secrets"</h3>
                    <p>
                        "Secrets piqueld generates for each environment and preview, the first time one of its deployments mounts them, so they never need a value from you. A value is never replaced: changing or removing a declaration keeps values already generated, which each environment's Settings tab can regenerate. A name can't be both generated and in the secret store."
                    </p>
                </div>
            </header>
            <fieldset class="stack-sm" disabled={move || context.blocked()}>
                <Show when={move || {
                    secrets.with(Vec::is_empty)
                }}>{empty("No generated secrets declared.")}</Show>
                <For
                    each={move || secrets.indices()}
                    key={|index| *index}
                    children={move |index| {
                        view! {
                            <div class="form-row" data-generated-secret={index}>
                                <label class="field">
                                    <span>"Secret name"</span>
                                    <input
                                        type="text"
                                        placeholder="database-password"
                                        prop:value={move || {
                                            secrets.field(index, |s| s.name.clone())
                                        }}
                                        on:input={move |event| {
                                            secrets
                                                .edit(index, |s| s.name = event_target_value(&event));
                                        }}
                                    />
                                </label>
                                <label class="field field-short">
                                    <span>"Generates"</span>
                                    <select
                                        prop:value={move || {
                                            if secrets.field(index, |s| s.rsa) {
                                                "rsa"
                                            } else {
                                                "random"
                                            }
                                        }}
                                        on:change={move |event| {
                                            let rsa = event_target_value(&event) == "rsa";
                                            secrets.edit(index, |s| s.set_kind(rsa));
                                        }}
                                    >
                                        <option value="random">"Random bytes"</option>
                                        <option value="rsa">"RSA key"</option>
                                    </select>
                                </label>
                                <label class="field field-short">
                                    <span>
                                        {move || {
                                            if secrets.field(index, |s| s.rsa) {
                                                "Bits"
                                            } else {
                                                "Bytes"
                                            }
                                        }}
                                    </span>
                                    <input
                                        type="number"
                                        prop:value={move || {
                                            secrets.field(index, |s| s.size.clone())
                                        }}
                                        on:input={move |event| {
                                            secrets
                                                .edit(index, |s| s.size = event_target_value(&event));
                                        }}
                                    />
                                </label>
                                <Show when={move || !secrets.field(index, |s| s.rsa)}>
                                    <label class="field field-short">
                                        <span>"Encoding"</span>
                                        <select
                                            prop:value={move || {
                                                secrets.field(index, |s| s.encoding.as_str())
                                            }}
                                            on:change={move |event| {
                                                if let Some(encoding) = SecretEncoding::parse(
                                                    &event_target_value(&event),
                                                ) {
                                                    secrets.edit(index, |s| s.encoding = encoding);
                                                }
                                            }}
                                        >
                                            {SecretEncoding::ALL
                                                .map(|encoding| {
                                                    view! {
                                                        <option value={encoding
                                                            .as_str()}>{encoding.as_str()}</option>
                                                    }
                                                })}
                                        </select>
                                    </label>
                                </Show>
                                {remove_button(move || secrets.remove(index))}
                            </div>
                        }
                    }}
                />
                <div>
                    {add_button(
                        "Add generated secret",
                        move || secrets.update(|secrets| secrets.push(DeclarationDraft::default())),
                    )}
                </div>
                {draft.actions(save, || false)}
            </fieldset>
        </section>
    }
}

/// The secrets piqueld generates, then every service's secret file
/// references, below the secret store on the application's Configuration tab.
#[component]
pub(super) fn SecretFileSettings() -> impl IntoView {
    let context = editor();
    view! {
        <div class="stack">
            <GeneratedSecretSettings />
            <For
                each={move || {
                    context
                        .saved
                        .get()
                        .application
                        .spec()
                        .services
                        .iter()
                        .map(|s| s.name.clone())
                        .collect::<Vec<_>>()
                }}
                key={|name| name.clone()}
                children={move |name| view! { <SecretFiles service_name={name} /> }}
            />
        </div>
    }
}

/// The secret file references `service` saves in `manifest`; none once it
/// is gone.
fn secret_files(manifest: &ApplicationManifest, service: &str) -> Vec<SecretMount> {
    manifest
        .spec
        .services
        .iter()
        .find(|s| s.name.as_str() == service)
        .map_or_default(|s| s.secrets.clone())
}

/// Editor for one service's secret file references (secret name and container
/// path), saved as part of the application configuration.
#[component]
fn SecretFiles(
    /// Name of the service whose secret files to edit.
    service_name: String,
) -> impl IntoView {
    let context = editor();
    let read = service_name.clone();
    let draft = Draft::synced(format!("secret-files:{service_name}"), move |manifest| {
        secret_files(manifest, &read)
    });
    let mounts = draft.value;
    let service = StoredValue::new(service_name.clone());
    let save = move || {
        let name = service.get_value();
        context.save(
            ApplicationEdit::Service {
                name: name.clone(),
                edit: ServiceEdit::Secrets(mounts.get_untracked()),
            },
            move |saved| draft.reset(secret_files(&saved.application.to_manifest(), &name)),
        );
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>{service_name} " · secret files"</h3>
                    <p>
                        "Mount secrets as files under /run/secrets. A name declared under spec.secrets is generated per environment; any other comes from the secret store above, and may reference variables, e.g. ${{ vars.stripe_key }}, so each environment mounts its own. This saves references only; deploy to mount the referenced versions."
                    </p>
                </div>
            </header>
            <div class="form-list">
                <For
                    each={move || mounts.indices()}
                    key={|i| *i}
                    children={move |index| {
                        view! {
                            <div class="form-row">
                                <label class="field">
                                    <span>"Secret name"</span>
                                    <input
                                        prop:value={move || {
                                            mounts.field(index, |m| m.name.to_string())
                                        }}
                                        on:input={move |e| {
                                            mounts
                                                .edit(index, |m| m.name = event_target_value(&e).into());
                                        }}
                                    />
                                </label>
                                <label class="field">
                                    <span>"Container path"</span>
                                    <input
                                        prop:value={move || {
                                            mounts.field(index, |m| m.target.clone())
                                        }}
                                        on:input={move |e| {
                                            mounts.edit(index, |m| m.target = event_target_value(&e));
                                        }}
                                    />
                                </label>
                                {remove_button(move || mounts.remove(index))}
                            </div>
                        }
                    }}
                />
            </div>
            {add_button(
                "Add secret file",
                move || {
                    mounts
                        .update(|items| {
                            items
                                .push(SecretMount {
                                    name: Template::default(),
                                    target: "/run/secrets/".into(),
                                });
                        });
                },
            )}
            {draft.actions(save, || false)}
        </section>
    }
}
