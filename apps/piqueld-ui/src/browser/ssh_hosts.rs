//! The SSH hosts card on `/settings`: hosts Git reads private repositories
//! from with a key of piqueld's own, the host keys it trusts there, and the
//! dialogs adding, changing and checking one.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, checkbox, copy_button, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{SettingSource, SshHost, SshHostKey, SshHostRequest, SshHostView},
};

/// The SSH hosts, the configuration file's first, with buttons to add,
/// change, check and remove them for accounts with `settings:manage`.
#[component]
pub(super) fn SshHosts() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().ssh_hosts().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        host: RwSignal::new(String::new()),
        host_keys: RwSignal::new(String::new()),
        scanned: RwSignal::new(Vec::new()),
        trusted: RwSignal::new(false),
        private_key: RwSignal::new(String::new()),
        editing: RwSignal::new(false),
        opened: RwSignal::new(false),
        checking: RwSignal::new(None),
        check_opened: RwSignal::new(false),
        repository: RwSignal::new(String::new()),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"SSH hosts"</h3>
                    <p>
                        "Hosts Git reads private repositories from with a key of piqueld's own. Other hosts use the daemon user's ~/.ssh."
                    </p>
                    {super::ui::guide("applications/git-builds", "Git builds guide")}
                </div>
                <Show when={move || card.manage.get()}>
                    <button type="button" class="btn btn-sm" on:click={move |_| card.edit(None)}>
                        {Icon::Plus.view()}
                        "Add host"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get() && !card.check_opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading SSH hosts…", move |hosts| card.hosts(hosts))}
            </div>
            {card.dialog()}
            {card.check_dialog()}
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
    /// The dialog's host, as typed.
    host: RwSignal<String>,
    /// The dialog's trusted host keys, one a line.
    host_keys: RwSignal<String>,
    /// The keys the host presented when last read, with their fingerprints.
    scanned: RwSignal<Vec<piqueld_client::system::HostKey>>,
    /// Whether the fingerprints were compared with the host's own.
    trusted: RwSignal<bool>,
    /// The dialog's private key; empty keeps or generates one.
    private_key: RwSignal<String>,
    /// Whether the dialog changes a saved host.
    editing: RwSignal<bool>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The host the check dialog checks.
    checking: RwSignal<Option<SshHost>>,
    /// Whether the check dialog is open.
    check_opened: RwSignal<bool>,
    /// The check dialog's repository, as typed.
    repository: RwSignal<String>,
    /// Whether the account may change hosts.
    manage: Signal<bool>,
}

impl Card {
    /// Opens the dialog on `saved`, or empty to add a host.
    fn edit(self, saved: Option<&SshHostView>) {
        self.host
            .set(saved.map_or_else(String::new, |saved| saved.host.to_string()));
        self.host_keys.set(saved.map_or_else(String::new, |saved| {
            (saved.host_keys.iter())
                .map(|key| key.key.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        }));
        self.scanned.set(Vec::new());
        self.trusted.set(saved.is_some());
        self.private_key.set(String::new());
        self.editing.set(saved.is_some());
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// The dialog's host, or an error notice.
    fn parsed_host(self) -> Option<SshHost> {
        let parsed = SshHost::parse(self.host.get_untracked().trim().to_owned());
        if let Err(error) = &parsed {
            self.outcome
                .message
                .set(Some((Tone::Bad, error.to_string())));
        }
        parsed.ok()
    }

    /// Reads the keys the dialog's host presents, to compare before trusting
    /// them.
    fn scan(self) {
        let Some(host) = self.parsed_host() else {
            return;
        };
        self.trusted.set(false);
        self.outcome.run(
            async move { Client::browser().scan_ssh_host(&host).await },
            move |keys| {
                self.host_keys.set(
                    (keys.iter())
                        .map(|key| key.key.to_string())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
                self.scanned.set(keys);
                "Compare each fingerprint with the one the host publishes.".to_owned()
            },
            self.refresh,
        );
    }

    /// Saves the dialog's host, closing it once saved.
    fn save(self) {
        let Some(host) = self.parsed_host() else {
            return;
        };
        let host_keys = match SshHostKey::of_lines(&self.host_keys.get_untracked()) {
            Ok(keys) => keys,
            Err(error) => {
                self.outcome
                    .message
                    .set(Some((Tone::Bad, error.to_string())));
                return;
            }
        };
        let private_key = self.private_key.get_untracked();
        let request = SshHostRequest {
            host_keys,
            private_key: Some(private_key).filter(|key| !key.trim().is_empty()),
        };
        self.outcome.run(
            async move { Client::browser().put_ssh_host(&host, &request).await },
            move |saved| {
                self.opened.set(false);
                format!(
                    "Saved {}. Grant its public key read access to your repositories, such as a deploy key.",
                    saved.host
                )
            },
            self.refresh,
        );
    }

    /// Asks, then removes the saved `host`.
    fn remove(self, host: SshHost, pinned: bool) {
        let message = if pinned {
            format!("Delete the saved {host}? The configuration file's key stays in use.")
        } else {
            format!("Remove {host} and its key? Git then reads it with the daemon user's ~/.ssh.")
        };
        confirm("Remove", message, move || {
            let removed = host.clone();
            self.outcome.run(
                async move { Client::browser().delete_ssh_host(&host).await },
                move |()| format!("Removed {removed}."),
                self.refresh,
            );
        });
    }

    /// Lists a repository's branches through the checked host's key.
    fn check(self) {
        let Some(host) = self.checking.get_untracked() else {
            return;
        };
        let repository = self.repository.get_untracked().trim().to_owned();
        let checked = repository.clone();
        self.outcome.run(
            async move { Client::browser().check_ssh_host(&host, &repository).await },
            move |()| format!("piqueld's key reads {checked}."),
            self.refresh,
        );
    }

    /// Each host, or a badge without any.
    fn hosts(self, hosts: Vec<SshHostView>) -> AnyView {
        if hosts.is_empty() {
            return Tone::Neutral.badge("No hosts");
        }
        view! { <div class="stack">{hosts.into_iter().map(|host| self.host(host)).collect_view()}</div> }
            .into_any()
    }

    /// One host: its keys, then its buttons.
    fn host(self, host: SshHostView) -> impl IntoView {
        let pinned = host.source == SettingSource::Configured;
        let busy = move || self.outcome.busy.get();
        let source =
            pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> });
        let fingerprints = (host.host_keys.iter())
            .map(|key| {
                view! {
                    <div>
                        {key.key.kind().to_owned()} " " <code>{key.fingerprint.clone()}</code>
                    </div>
                }
            })
            .collect_view();
        let public_key = host.public_key.clone();
        let removable = !pinned || host.overrides_stored;
        let name = host.host.clone();
        view! {
            <div class="stack-sm">
                <dl class="kv">
                    <dt>"Host"</dt>
                    <dd>
                        <strong>{host.host.to_string()}</strong>
                        {source}
                    </dd>
                    <dt>"Trusted host keys"</dt>
                    <dd>{fingerprints}</dd>
                    <dt>"Public key"</dt>
                    <dd>
                        <code>{public_key.clone()}</code>
                    </dd>
                </dl>
                <span class="btn-group">
                        {copy_button("Copy public key", public_key)}
                        <Show when={move || self.manage.get()}>
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={
                                    let name = name.clone();
                                    move |_| {
                                        self.repository.set(String::new());
                                        self.outcome.message.set(None);
                                        self.checking.set(Some(name.clone()));
                                        self.check_opened.set(true);
                                    }
                                }
                            >
                                "Check access"
                            </button>
                            {(!pinned)
                                .then(|| {
                                    let host = host.clone();
                                    view! {
                                        <button
                                            type="button"
                                            class="btn btn-sm"
                                            disabled={busy}
                                            on:click={move |_| self.edit(Some(&host))}
                                        >
                                            "Edit"
                                        </button>
                                    }
                                })}
                            {removable
                                .then(|| {
                                    let name = name.clone();
                                    view! {
                                        <button
                                            type="button"
                                            class="btn btn-ghost btn-sm"
                                            disabled={busy}
                                            on:click={move |_| self.remove(name.clone(), pinned)}
                                        >
                                            {if pinned { "Delete saved" } else { "Remove" }}
                                        </button>
                                    }
                                })}
                        </Show>
                </span>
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
        let fingerprints = move || {
            let scanned = self.scanned.get();
            (!scanned.is_empty()).then(|| {
                view! {
                    <ul class="stack-sm">
                        {scanned
                            .into_iter()
                            .map(|key| {
                                view! {
                                    <li>{key.key.kind().to_owned()} " " <code>{key.fingerprint}</code></li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
            })
        };
        view! {
            <Modal
                title={move || if self.editing.get() { "Change SSH host" } else { "Add SSH host" }}
                opened={self.opened}
                busy={self.outcome.busy}
            >
                <fieldset class="stack-sm" disabled={busy}>
                    <fieldset class="stack-sm" disabled={move || self.editing.get()}>
                        {text_field("Host", self.host)}
                        <p class="hint">"Such as github.com, or git.example.com:2222 on another port."</p>
                    </fieldset>
                    <label class="field">
                        <span>"Trusted host keys"</span>
                        <textarea
                            autocomplete="off"
                            spellcheck="false"
                            rows="3"
                            placeholder="ssh-ed25519 AAAAC3Nza…"
                            prop:value={move || self.host_keys.get()}
                            on:input={move |e| {
                                self.host_keys.set(event_target_value(&e));
                                self.scanned.set(Vec::new());
                                self.trusted.set(false);
                            }}
                        ></textarea>
                    </label>
                    <div class="btn-group">
                        <button type="button" class="btn btn-sm" on:click={move |_| self.scan()}>
                            "Read from host"
                        </button>
                    </div>
                    {fingerprints}
                    {checkbox(
                        "These fingerprints match the ones the host publishes",
                        self.trusted,
                    )}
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
                        disabled={move || busy() || !self.trusted.get()}
                        on:click={move |_| self.save()}
                    >
                        "Save"
                    </button>
                </div>
            </Modal>
        }
    }

    /// The dialog checking a repository through a host's key.
    fn check_dialog(self) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        view! {
            <Modal title="Check access" opened={self.check_opened} busy={self.outcome.busy}>
                <fieldset class="stack-sm" disabled={busy}>
                    {text_field("Repository", self.repository)}
                    <p class="hint">"An SSH URL on this host, such as git@github.com:example/notes.git."</p>
                </fieldset>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={busy}
                        on:click={move |_| self.check()}
                    >
                        "Check"
                    </button>
                </div>
            </Modal>
        }
    }
}
