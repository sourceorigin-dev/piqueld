//! The SSH repositories card on `/settings`: hosts Git reads private repositories
//! from with a key of piqueld's own, the host keys it trusts there, and the
//! dialogs adding, changing and checking one.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, checkbox, copy_button, loaded, text_input};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        HostKey, SettingSource, SshHostKey, SshRepository, SshRepositoryRequest, SshRepositoryView,
    },
};

/// The SSH repositories, the configuration file's first, with buttons to add,
/// change, check and remove them for accounts with `settings:manage`.
#[component]
pub(super) fn SshHosts() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().ssh_repositories().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        repository: RwSignal::new(String::new()),
        host_keys: RwSignal::new(String::new()),
        trusted: RwSignal::new(false),
        private_key: RwSignal::new(String::new()),
        expanded: RwSignal::new(None),
        editing: RwSignal::new(false),
        trust_configured: RwSignal::new(false),
        opened: RwSignal::new(false),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header class="integration-head">
                <div class="integration-brand">
                    <span class="integration-mark">{Icon::Key.view()}</span>
                    <div class="integration-title">
                        <h3>"SSH repositories"</h3>
                        <p>"Read private Git repositories with a separate deploy key for each."</p>
                        {super::ui::guide("applications/git-builds", "Git builds guide")}
                    </div>
                </div>
                <Show when={move || card.manage.get()}>
                    <button type="button" class="btn btn-sm" aria-haspopup="dialog" on:click={move |_| card.edit(None)}>
                        {Icon::Plus.view()}
                        "Add repository"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading SSH repositories…", move |hosts| card.hosts(hosts))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The card's state, shared by its buttons and dialogs.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the hosts.
    refresh: Refresh,
    /// The last request's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's repository, as typed.
    repository: RwSignal<String>,
    /// The dialog's trusted host keys, one a line.
    host_keys: RwSignal<String>,
    /// Whether the fingerprints were compared with the host's own.
    trusted: RwSignal<bool>,
    /// The dialog's private key; empty keeps or generates one.
    private_key: RwSignal<String>,
    /// The repository whose keys stay visible across refreshes.
    expanded: RwSignal<Option<SshRepository>>,
    /// Whether the dialog changes a saved repository.
    editing: RwSignal<bool>,
    /// Whether the configuration file sets the edited repository's host keys.
    trust_configured: RwSignal<bool>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether the account may change hosts.
    manage: Signal<bool>,
}

impl Card {
    /// Fills the trusted keys field with one key per line.
    fn show_keys(self, keys: &[HostKey]) {
        self.host_keys.set(
            keys.iter()
                .map(|key| key.key.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }

    /// Opens the dialog on `saved`, or empty to add a host.
    fn edit(self, saved: Option<&SshRepositoryView>) {
        self.repository
            .set(saved.map_or_else(String::new, |saved| saved.repository.to_string()));
        self.host_keys.set(String::new());
        self.trusted.set(false);
        self.private_key.set(String::new());
        self.editing.set(saved.is_some());
        self.trust_configured
            .set(saved.is_some_and(|row| row.trust_configured));
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// The dialog's repository, or an error notice.
    fn parsed_repository(self) -> Option<SshRepository> {
        let parsed = SshRepository::parse(self.repository.get_untracked().trim().to_owned());
        if let Err(error) = &parsed {
            self.outcome
                .message
                .set(Some((Tone::Bad, error.to_string())));
        }
        parsed.ok()
    }

    /// Reads the keys the dialog's repository presents, to compare before trusting
    /// them.
    fn scan(self) {
        let Some(host) = self.parsed_repository() else {
            return;
        };
        self.trusted.set(false);
        self.outcome.run(
            async move { Client::browser().scan_ssh_host(host.host()).await },
            move |keys| {
                self.trusted.set(false);
                self.show_keys(&keys);
                "Compare each fingerprint with the one the host publishes.".to_owned()
            },
            self.refresh,
        );
    }

    /// Saves the dialog's repository, closing it once saved.
    fn save(self, host_keys: Vec<SshHostKey>) {
        let Some(host) = self.parsed_repository() else {
            return;
        };
        let private_key = self.private_key.get_untracked();
        let request = SshRepositoryRequest {
            host_keys: (!host_keys.is_empty()).then_some(host_keys),
            private_key: Some(private_key).filter(|key| !key.trim().is_empty()),
        };
        self.outcome.run(
            async move { Client::browser().put_ssh_repository(&host, &request).await },
            move |saved| {
                self.private_key.set(String::new());
                self.opened.set(false);
                self.expanded.set(Some(saved.repository.clone()));
                format!(
                    "Saved {}. Grant its public key read access to this repository.",
                    saved.repository
                )
            },
            self.refresh,
        );
    }

    /// Asks, then removes the saved `host`.
    fn remove(self, host: SshRepository, pinned: bool) {
        let message = if pinned {
            format!("Delete the saved {host}? The configuration file's key stays in use.")
        } else {
            format!("Remove {host} and its key? Git then reads it with the daemon user's ~/.ssh.")
        };
        confirm("Remove", message, move || {
            let removed = host.clone();
            self.outcome.run(
                async move { Client::browser().delete_ssh_repository(&host).await },
                move |()| format!("Removed {removed}."),
                self.refresh,
            );
        });
    }

    /// Checks access with the selected deploy key.
    fn check(self, repository: SshRepository) {
        let checked = repository.clone();
        self.outcome.run(
            async move { Client::browser().check_ssh_repository(&repository).await },
            move |()| format!("The deploy key reads {checked}."),
            self.refresh,
        );
    }

    /// Repositories with their deploy keys and trust details on demand.
    fn hosts(self, hosts: Vec<SshRepositoryView>) -> AnyView {
        if hosts.is_empty() {
            return Tone::Neutral.badge("No repositories");
        }
        view! {
            <ul class="status-list ssh-repositories">
                {hosts.into_iter().map(|repo| self.row(repo)).collect_view()}
            </ul>
        }
        .into_any()
    }

    /// The repository path and exact URL, with configuration pins and missing trust visible.
    fn row(self, repo: SshRepositoryView) -> impl IntoView {
        let pinned = repo.source == SettingSource::Configured;
        let name = repo.repository.clone();
        let path = name
            .key()
            .split_once('/')
            .map_or(name.as_str(), |(_, path)| path);
        let title = path
            .strip_suffix(".git")
            .filter(|s| !s.is_empty())
            .unwrap_or(path)
            .to_owned();
        let selected = name.clone();
        let expanded = Signal::derive(move || {
            self.expanded
                .with(|open| open.as_ref().map(SshRepository::key) == Some(selected.key()))
        });
        let toggle = move |_| {
            self.expanded
                .set((!expanded.get_untracked()).then(|| name.clone()));
        };
        let trust = match (pinned, repo.trust_configured) {
            (true, _) => Some("Pinned"),
            (false, true) => Some("Host keys pinned"),
            (false, false) => None,
        };
        view! {
            <li>
                <button type="button" class="expander-summary ssh-summary"
                    aria-expanded={move || expanded.get().to_string()} on:click={toggle}>
                    {Icon::GitBranch.view()}
                    <span class="integration-title">
                        <span class="integration-heading">
                            <strong>{title}</strong>
                            {trust.map(|label| Tone::Neutral.badge(label))}
                            {repo.host_keys.is_empty().then(|| Tone::Warn.badge("Host keys needed"))}
                        </span>
                        <span class="ssh-url">{repo.repository.to_string()}</span>
                    </span>
                    <span class="meta">"Keys and access"</span>
                    <span class="chevron">{Icon::ChevronRight.view()}</span>
                </button>
                <div class="ssh-details" hidden={move || !expanded.get()}>
                    {self.details(repo, pinned)}
                </div>
            </li>
        }
    }

    /// Public credentials and the actions available to this account.
    fn details(self, repo: SshRepositoryView, pinned: bool) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        let removable = !pinned || repo.overrides_stored;
        let name = repo.repository.clone();
        let missing = repo.host_keys.is_empty();
        let fingerprints = repo
            .host_keys
            .iter()
            .map(|key| {
                view! {
                    <li>
                        <span>{key.key.kind().to_owned()}</span>
                        <code>{key.fingerprint.clone()}</code>
                    </li>
                }
            })
            .collect_view();
        view! {
            <div class="stack-sm">
                <div class="integration-heading">
                    <h4>"Public deploy key"</h4>
                    {copy_button("Copy public key", repo.public_key.clone())}
                </div>
                <code>{repo.public_key.clone()}</code>
                <h4>"Trusted host keys"</h4>
                {missing.then(|| view! { <p class="hint">"Edit this repository to verify the host keys before checking access."</p> })}
                <ul class="ssh-fingerprints">{fingerprints}</ul>
                {repo.trust_configured.then(|| view! {
                    <p class="hint">
                        {if pinned { "The configuration file sets the deploy key and host keys." }
                        else { "The configuration file sets the host keys." }}
                    </p>
                })}
                <Show when={move || self.manage.get()}>
                    <div class="btn-group">
                        <button type="button" class="btn btn-sm" disabled={move || busy() || missing}
                            on:click={let name = name.clone(); move |_| self.check(name.clone())}>
                            "Check access"
                        </button>
                        {(!pinned).then(|| {
                            let repo = repo.clone();
                            view! {
                                <button type="button" class="btn btn-sm" disabled={busy}
                                    on:click={move |_| self.edit(Some(&repo))}>
                                    "Edit"
                                </button>
                            }
                        })}
                        {removable.then(|| {
                            let name = name.clone();
                            view! {
                                <button type="button" class="btn btn-ghost btn-sm" disabled={busy}
                                    on:click={move |_| self.remove(name.clone(), pinned)}>
                                    {if pinned { "Delete saved" } else { "Remove" }}
                                </button>
                            }
                        })}
                    </div>
                </Show>
            </div>
        }
    }

    /// The dialog adding or changing a host.
    fn dialog(self) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        let key_placeholder = move || {
            if self.editing.get() {
                "Leave empty to keep the current key"
            } else {
                "Leave empty to generate a key"
            }
        };
        let keys = Memo::new(move |_| {
            let text = self.host_keys.get();
            if text.trim().is_empty() {
                return Ok(Vec::new());
            }
            let host = SshRepository::parse(self.repository.get().trim())
                .map_err(|error| error.to_string())?;
            host.host()
                .host_keys(&text)
                .map_err(|error| format!("{error}. Check that each line belongs to its server."))
        });
        let invalid = move || {
            keys.with(Result::is_err) || SshRepository::parse(self.repository.get().trim()).is_err()
        };
        let verify = move || !self.host_keys.get().trim().is_empty();
        let fingerprints = move || {
            let scanned = keys.get().unwrap_or_default();
            (!scanned.is_empty()).then(|| {
                view! {
                    <ul class="stack-sm">
                        {scanned
                            .into_iter()
                            .map(|key| {
                                view! {
                                    <li>{key.kind().to_owned()} " " <code>{key.fingerprint()}</code></li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
            })
        };
        view! {
            <Modal
                title={move || if self.editing.get() { "Change SSH repository" } else { "Add SSH repository" }}
                opened={self.opened}
                busy={self.outcome.busy}
            >
                <fieldset class="stack-sm" disabled={busy}>
                    <fieldset class="stack-sm" disabled={move || self.editing.get()}>
                        {text_input("Repository", self.repository, String::clone, move |host, value| {
                            *host = value;
                            self.trusted.set(false);
                        })}
                        <p class="hint">"Such as git@github.com:example/notes.git."</p>
                    </fieldset>
                    <label class="field">
                        <span>"Trusted host keys"</span>
                        <span class="hint">{move || if self.trust_configured.get() {
                            "The configuration file sets these host keys."
                        } else {
                            "Leave blank to reuse verified keys. Changing them affects every repository on this host and port."
                        }}</span>
                        <textarea
                            autocomplete="off"
                            spellcheck="false"
                            rows="3"
                            disabled={move || self.trust_configured.get()}
                            placeholder="ssh-ed25519 AAAAC3Nza…"
                            prop:value={move || self.host_keys.get()}
                            on:input={move |e| {
                                self.host_keys.set(event_target_value(&e));
                                self.trusted.set(false);
                            }}
                        ></textarea>
                    </label>
                    <div class="btn-group">
                        <button type="button" class="btn btn-sm" disabled={move || self.trust_configured.get()} on:click={move |_| self.scan()}>
                            "Read from host"
                        </button>
                    </div>
                    {fingerprints}
                    {move || keys.get().err().map(|message| Tone::Bad.notice(message))}
                    <fieldset disabled={move || invalid() || !verify()}>
                    {checkbox(
                        "These fingerprints match the ones the host publishes",
                        self.trusted,
                    )}
                    </fieldset>
                    <label class="field">
                        <span>"Private key"</span>
                        <textarea
                            autocomplete="off"
                            spellcheck="false"
                            rows="3"
                            placeholder={key_placeholder}
                            prop:value={move || self.private_key.get()}
                            on:input={move |e| self.private_key.set(event_target_value(&e))}
                        ></textarea>
                    </label>
                    <p class="hint">
                        "An OpenSSH key without a passphrase. It's stored encrypted and never shown again."
                    </p>
                </fieldset>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || busy() || invalid() || (verify() && !self.trusted.get())}
                        on:click={move |_| if let Ok(keys) = keys.get_untracked() { self.save(keys); }}
                    >
                        "Save"
                    </button>
                </div>
            </Modal>
        }
    }
}
