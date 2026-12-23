//! The `/dashboard/settings` page: the installation's settings in General,
//! Networking, Connections, Resources, Retention and Host tabs.
use super::github::{self, GithubCard};
use super::management::remember_tab;
use super::observability::Refresh;
use super::ui::{
    Icon, Modal, PageHeader, TabSet, Tone, confirm_if, empty, focus, guide, help, key_values,
    loading, prose,
};
use super::{ClientErrorExt, UserError, access::can, live_row};
use crate::application::{Tab, named_tab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use leptos_router::hooks::use_query_map;
use piqueld_client::{
    Client, ClientError,
    access::{GlobalPermission, Permission},
    observability::Bytes,
    system::{HostConfiguration, Pruning, Setting, SettingApplies, SettingKind, SettingSource},
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// How often the page reads the settings again, for changes made elsewhere.
const REFRESH: Duration = Duration::from_secs(30);

/// Tabs of the `/settings` page, for an account with `system:read`.
const SETTINGS_TABS: [Tab; 6] = [
    Tab::General,
    Tab::Networking,
    Tab::Connections,
    Tab::Resources,
    Tab::Retention,
    Tab::Host,
];

/// Tabs of the `/settings` page for a manager without `system:read`.
const MANAGER_TABS: [Tab; 2] = [Tab::Networking, Tab::Connections];

/// The settings tab holding the ingress switches and the dashboard, MCP and
/// webhook addresses.
pub(super) const NETWORKING: &str = "/dashboard/settings?tab=networking";

/// The `?tab=` that also opens the Connections tab.
const FORMER_CONNECTIONS: &str = "integrations";

/// Shows every tab with `system:read`, else Networking and Connections to
/// managers.
#[component]
pub(super) fn SettingsPage() -> impl IntoView {
    let readable = can(Permission::Global(GlobalPermission::SystemRead));
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    view! {
        <PageHeader
            title="Settings"
        >
            <super::setup::ShowHiddenSetup />
            {guide("operations/settings", "Settings guide")}
        </PageHeader>
        <Show when={move || readable.get()} fallback={move || view! {
            <Show when={move || manage.get()}>
                <SettingsTabs tabs={&MANAGER_TABS} daemon={None} />
            </Show>
        }}>
            <SettingsTabs tabs={&SETTINGS_TABS} daemon={Some(Daemon::new())} />
        </Show>
    }
}

/// The `tabs` of the `/settings` page, opening the one `?tab=` names, or
/// Connections for `?tab=integrations` and when GitHub sends the browser
/// back. The `daemon` settings, `None` without `system:read`, stay on the
/// page while another tab is shown; the cards that poll are there only
/// while their tab is.
#[component]
fn SettingsTabs(tabs: &'static [Tab], daemon: Option<Daemon>) -> impl IntoView {
    let query = use_query_map().get_untracked();
    let requested = query.get("tab");
    let set = TabSet::new(
        "Settings sections",
        RwSignal::new(
            if github::Return::parse(&query).is_some()
                || requested.as_deref() == Some(FORMER_CONNECTIONS)
            {
                Tab::Connections
            } else {
                named_tab(tabs, requested.as_deref())
            },
        ),
    );
    remember_tab(set.selected);
    let shown = move |tab: Tab, cards: fn(Option<Refresh>) -> AnyView| {
        view! { <Show when={move || set.selected.get() == tab}>{cards(daemon.map(|settings| settings.refresh))}</Show> }
    };
    let cards = move |tab: Tab, description: &'static str| {
        daemon.map(|daemon| daemon.searchable(tab, description))
    };
    let panel = move |tab: Tab| -> AnyView {
        match tab {
            Tab::General => view! {
                {cards(tab, "Daemon settings apply as soon as they are saved.")}
                {elsewhere()}
            }
            .into_any(),
            Tab::Networking => view! {
                {lead("How piqueld serves routes, and the addresses of its dashboard, MCP endpoint and webhooks.")}
                <div class="stack">
                    {daemon.map(|daemon| daemon.cards(tab, RwSignal::new(String::new())))}
                    {shown(tab, |_| view! {
                        <div class="stack connections">
                            <super::addresses::Addresses />
                            <super::public_dns::PublicAddresses />
                            <super::acme::CertificateAuthority />
                        </div>
                    }.into_any())}
                </div>
            }
            .into_any(),
            Tab::Connections => view! {
                {lead("Manage Git access, DNS providers, Cloudflare, Tailscale, the build machine and telemetry export.")}
                {shown(tab, |settings| view! {
                    <div class="stack connections">
                        <GithubCard />
                        <super::ssh_hosts::SshHosts />
                        <super::dns::DnsProviders />
                        <super::tunnel::Tunnel />
                        <super::tailnet::Tailscale />
                        <super::build_machine::BuildMachineCard settings={settings} />
                        <super::telemetry::TelemetryCollector />
                    </div>
                }.into_any())}
            }
            .into_any(),
            Tab::Resources => cards(
                tab,
                "How many builds run at once, how many previews exist and what they use, and the disk Git checkouts and uploads may take.",
            )
            .into_any(),
            Tab::Retention => cards(
                tab,
                "Shorter retention deletes older history, build output and images after confirmation.",
            )
            .into_any(),
            Tab::Host => daemon
                .map(|daemon| {
                    view! {
                        {lead(
                            "Set in the daemon's configuration file, read-only here. A change needs a restart.",
                        )}
                        {daemon.status()}
                        {move || daemon.host()}
                    }
                })
                .into_any(),
            _ => ().into_any(),
        }
    };
    view! {
        {set.bar(tabs, None)}
        {tabs.iter().map(|&tab| set.panel(tab, panel(tab))).collect_view()}
    }
}

/// Links to the Notifications and Agents pages.
fn elsewhere() -> impl IntoView {
    view! {
        <p class="settings-elsewhere">
            "Notification destinations and agents have their own pages: "
            <A href="/dashboard/notifications">"Notifications"</A>
            " and "
            <A href="/dashboard/agents">"Agents"</A>
            "."
        </p>
    }
}

/// The line under the tab bar saying what the tab holds.
fn lead(text: &'static str) -> impl IntoView {
    view! { <p class="tab-lead">{text}</p> }
}

/// The daemon's configuration as the page last read it. Each setting keeps
/// its row across reloads, so a reload never takes the focus or what is
/// being typed, and one that fails shows nothing over settings already on
/// the page: the sidebar says when the daemon can't be reached, and each
/// field why its change failed.
#[derive(Clone, Copy)]
struct Daemon {
    /// The last read, while it runs or once done.
    data: LocalResource<Result<HostConfiguration, String>>,
    /// Reads the configuration again.
    refresh: Refresh,
    /// Whether the account may change settings.
    manage: Signal<bool>,
    /// The daemon settings, in the order the daemon lists them.
    settings: RwSignal<Vec<Setting>>,
    /// The host's settings by group, `None` until first read.
    groups: RwSignal<Option<BTreeMap<String, BTreeMap<String, String>>>>,
}

impl Daemon {
    /// Reads the configuration now and every [`REFRESH`].
    fn new() -> Self {
        let refresh = Refresh::every(REFRESH);
        let data = LocalResource::new(move || {
            refresh.track();
            async move { Client::browser().system_configuration().await.user_error() }
        });
        let settings = RwSignal::new(Vec::<Setting>::new());
        let groups = RwSignal::new(None);
        Effect::new(move |_| {
            if let Some(Ok(configuration)) = data.get() {
                settings.set(configuration.settings);
                if groups.with_untracked(|groups| groups.as_ref() != Some(&configuration.groups)) {
                    groups.set(Some(configuration.groups));
                }
            }
        });
        Self {
            data,
            refresh,
            manage: can(Permission::Global(GlobalPermission::SettingsManage)),
            settings,
            groups,
        }
    }

    /// That the first read is running, or why it failed; nothing once
    /// settings are on the page.
    fn status(self) -> impl IntoView {
        move || match self.data.get() {
            None => Some(loading("Loading settings…")),
            Some(Err(error)) if self.settings.with(Vec::is_empty) => Some(Tone::Bad.notice(error)),
            Some(_) => None,
        }
    }

    /// [`Self::cards`] for `tab`, under `description` and a search that
    /// filters them.
    fn searchable(self, tab: Tab, description: &'static str) -> impl IntoView {
        let query = RwSignal::new(String::new());
        view! {
            <div class="settings-tools">
                {lead(description)}
                <super::ui::Search label="Find settings" hint="Name, section or key" query={query} />
            </div>
            {self.cards(tab, query)}
        }
    }

    /// A card for each section of daemon settings on `tab`, showing the
    /// settings `query` matches.
    fn cards(self, tab: Tab, query: RwSignal<String>) -> impl IntoView {
        let groups = Memo::new(move |_| sections(self.settings.get(), tab));
        let matches = move |setting: &Setting| {
            query.with(|query| {
                query.is_empty()
                    || setting.section.to_lowercase().contains(query)
                    || setting.label.to_lowercase().contains(query)
                    || setting.key.contains(query)
            })
        };
        let no_matches = move || {
            groups.with(|groups| {
                !groups.is_empty()
                    && !groups
                        .iter()
                        .any(|(_, settings)| settings.iter().any(matches))
            })
        };
        view! {
            {self.status()}
            <div class="stack">
                {move || no_matches().then(|| empty("No settings match this search."))}
                <For
                    each={move || groups.get()}
                    key={|(title, settings)| {
                        let keys: Vec<String> = settings
                            .iter()
                            .map(|setting| setting.key.clone())
                            .collect();
                        (title.clone(), keys)
                    }}
                    children={move |(title, initial)| {
                        let fields = initial.into_iter().map(|setting| {
                            Field::new(self.settings, self.refresh, self.manage, setting)
                        }).collect::<Vec<_>>();
                        let visible = move |field: &Field| field.setting.with(matches);
                        let rows = fields.iter().copied().map(|field| {
                            field.row(Signal::derive(move || !visible(&field)))
                        }).collect_view();
                        view! {
                            <section class="card" hidden={move || !fields.iter().any(visible)}>
                                <header>
                                    <h3>{title}</h3>
                                </header>
                                <ul class="setting-list">{rows}</ul>
                            </section>
                        }
                    }}
                />
            </div>
        }
    }

    /// A card for each group of the host's settings, once read.
    fn host(self) -> Option<AnyView> {
        let groups = self.groups.get()?;
        if groups.is_empty() {
            return Some(empty("The daemon reports no host settings."));
        }
        Some(
            view! {
                <div class="stack">
                    {groups
                        .into_iter()
                        .map(|(group, values)| {
                            view! {
                                <section class="card">
                                    <header>
                                        <h3>{group}</h3>
                                    </header>
                                    {key_values(values)}
                                </section>
                            }
                        })
                        .collect_view()}
                </div>
            }
            .into_any(),
        )
    }
}

/// The daemon settings on `tab` by section, in the order the daemon lists
/// them.
fn sections(settings: Vec<Setting>, tab: Tab) -> Vec<(String, Vec<Setting>)> {
    let mut sections: Vec<(String, Vec<Setting>)> = Vec::new();
    for setting in settings {
        match sections.last_mut() {
            Some((section, settings)) if *section == setting.section => settings.push(setting),
            _ => sections.push((setting.section.clone(), vec![setting])),
        }
    }
    sections.retain(|(_, settings)| section_tab(settings) == tab);
    sections
}

/// The tab of a section of daemon settings: Retention for one with a
/// setting that keeps history or images, else by the key's section,
/// General for any the page doesn't place.
fn section_tab(settings: &[Setting]) -> Tab {
    if settings.iter().any(|setting| setting.prunes.is_some()) {
        return Tab::Retention;
    }
    match settings
        .first()
        .and_then(|setting| setting.key.split_once('.'))
        .map(|(section, _)| section)
    {
        Some("ingress") => Tab::Networking,
        Some("build" | "previews" | "checkouts" | "snapshots") => Tab::Resources,
        _ => Tab::General,
    }
}

/// A setting's value as people read it: `No limit` for `null`, `On` or
/// `Off` for a switch, `0 (forever)` for one that keeps history, and sizes
/// in bytes with their binary-prefixed size, such as `4294967296 (4.0 GiB)`.
fn display(setting: &Setting, value: &Value) -> String {
    match value {
        Value::Null => "No limit".into(),
        Value::Number(number)
            if setting.prunes == Some(Pruning::History) && number.as_u64() == Some(0) =>
        {
            "0 (forever)".into()
        }
        Value::Bool(true) => "On".into(),
        Value::Bool(false) => "Off".into(),
        Value::String(choice) => choice.clone(),
        Value::Number(number) => match number.as_u64() {
            Some(bytes) if setting.key.ends_with("_bytes") => {
                format!("{bytes} ({})", Bytes(bytes))
            }
            _ => number.to_string(),
        },
        value => value.to_string(),
    }
}

/// A value as its field holds it: empty for no limit, and `true` or `false`
/// for a switch.
fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(choice) => choice.clone(),
        value => value.to_string(),
    }
}

/// One setting's row: its field, and the change it is saving.
#[derive(Clone, Copy)]
struct Field {
    /// The setting as the daemon last reported it.
    setting: Memo<Setting>,
    /// Every setting; a saved change replaces this one there.
    settings: RwSignal<Vec<Setting>>,
    /// Reads the settings again after a change, in case a read already
    /// running brings back the value from before it.
    refresh: Refresh,
    /// Whether the account may change settings.
    manage: Signal<bool>,
    /// Whether the field takes changes: the account may make them, and the
    /// daemon says the setting takes them.
    editable: Memo<bool>,
    /// What the field shows: the setting's value, until typed over.
    draft: RwSignal<String>,
    /// Whether the value editor is open.
    opened: RwSignal<bool>,
    /// Whether a change is being sent.
    saving: RwSignal<bool>,
    /// What the last change did, such as `Saved` or `Reset, was 30`, and
    /// the value it left: the note says so while the setting keeps it.
    done: RwSignal<Option<(String, Value)>>,
    /// Why the last change was refused.
    refused: RwSignal<Option<String>>,
}

impl Field {
    /// The field of `initial`, following its setting in `settings`.
    fn new(
        settings: RwSignal<Vec<Setting>>,
        refresh: Refresh,
        manage: Signal<bool>,
        initial: Setting,
    ) -> Self {
        let draft = RwSignal::new(text(&initial.value));
        let live = live_row(settings, initial, |setting| &setting.key);
        let setting = Memo::new(move |_| live.get());
        let editable = Memo::new(move |_| manage.get() && setting.with(|setting| setting.editable));
        let saving = RwSignal::new(false);
        let done = RwSignal::new(None::<(String, Value)>);
        Effect::new(move |shown: Option<String>| {
            setting.with(|setting| {
                let value = text(&setting.value);
                if shown.is_none_or(|shown| draft.with_untracked(|draft| draft.trim() == shown)) {
                    draft.set(value.clone());
                }
                if done.with_untracked(|done| {
                    done.as_ref()
                        .is_some_and(|(_, left)| *left != setting.value)
                }) {
                    done.set(None);
                }
                value
            })
        });
        Self {
            setting,
            settings,
            refresh,
            manage,
            editable,
            draft,
            opened: RwSignal::new(false),
            saving,
            done,
            refused: RwSignal::new(None),
        }
    }

    /// The ID of the row's `part`: its field, or the description and the
    /// note that describe the field.
    fn id(self, part: &str) -> String {
        self.setting
            .with_untracked(|setting| format!("setting-{}-{part}", setting.key))
    }

    /// Moves the focus to the field, when the row has one, before the
    /// button that `click` pressed with the keyboard goes away. A tap or a
    /// mouse click leaves the focus alone: on a phone, focusing the field
    /// would bring the keypad back over the outcome.
    fn focus(self, click: &web_sys::MouseEvent) {
        if click.detail() == 0
            && let Some(field) = document().get_element_by_id(&self.id("field"))
        {
            focus(&field);
        }
    }

    /// Shows the setting's value again, dropping what was typed and why it
    /// was refused, unless it is being saved, which nothing takes back.
    fn revert(self) {
        if self.saving.get_untracked() {
            return;
        }
        self.draft
            .set(self.setting.with_untracked(|setting| text(&setting.value)));
        self.refused.set(None);
    }

    /// Sends `request`, which changes the setting, unless one is running.
    /// On success the note says `done`; a refusal shows there instead, and
    /// the editor keeps the draft for another attempt. Switches revert.
    fn send(
        self,
        done: String,
        request: impl Future<Output = Result<Setting, ClientError>> + 'static,
    ) {
        if self.saving.get_untracked() {
            return;
        }
        self.saving.set(true);
        self.done.set(None);
        self.refused.set(None);
        spawn_local(async move {
            let outcome = request.await;
            self.saving.try_set(false);
            match outcome {
                Ok(saved) => {
                    self.opened.try_set(false);
                    self.done.try_set(Some((done, saved.value.clone())));
                    self.settings.try_update(|settings| {
                        if let Some(setting) =
                            settings.iter_mut().find(|setting| setting.key == saved.key)
                        {
                            *setting = saved;
                        }
                    });
                    self.refresh.request();
                }
                Err(error) => {
                    self.refused.try_set(Some(error.user_message()));
                    if let Some(setting) = self.setting.try_get_untracked()
                        && matches!(setting.kind, SettingKind::Boolean)
                    {
                        self.draft.try_set(text(&setting.value));
                    }
                }
            }
        });
    }

    /// The value the field shows, or why it isn't one the setting takes,
    /// in fewer words than the daemon's refusal, which names the setting,
    /// and without a maximum nobody means to reach: the note has one line.
    fn typed(self) -> Result<Value, String> {
        let draft = self.draft.get_untracked();
        Ok(
            match self.setting.with_untracked(|setting| setting.kind.clone()) {
                SettingKind::Boolean => Value::Bool(draft == "true"),
                SettingKind::Choice { .. } => Value::String(draft),
                SettingKind::Integer { nullable: true, .. } if draft.trim().is_empty() => {
                    Value::Null
                }
                SettingKind::Integer {
                    minimum, maximum, ..
                } => match draft.trim().parse::<u64>() {
                    Ok(number)
                        if number >= minimum && maximum.is_none_or(|maximum| number <= maximum) =>
                    {
                        Value::from(number)
                    }
                    _ => {
                        let takes = SettingKind::Integer {
                            minimum,
                            maximum: maximum.filter(|&maximum| maximum < u64::from(u32::MAX)),
                            nullable: false,
                        };
                        return Err(format!("Enter {takes}."));
                    }
                },
            },
        )
    }

    /// Saves what the field shows, when it differs from the setting's
    /// value.
    fn save(self) {
        if self.saving.get_untracked() {
            return;
        }
        let value = match self.typed() {
            Ok(value) => value,
            Err(refused) => {
                self.refused.set(Some(refused));
                return;
            }
        };
        let (key, same) = self
            .setting
            .with_untracked(|setting| (setting.key.clone(), setting.value == value));
        if same {
            self.opened.set(false);
            self.revert();
            return;
        }
        let saved = value.clone();
        self.confirmed(&value, move || {
            self.send("Saved".into(), async move {
                Client::browser().put_setting(&key, saved).await
            });
        });
    }

    /// Runs `then`, the change to `value`, at once, or once confirmed in the
    /// dashboard's dialog when it keeps less than now, which deletes the
    /// rest for good. Declined, a number stays in its field, not saved.
    fn confirmed(self, value: &Value, then: impl FnOnce() + 'static) {
        let (keeps_less, action, message) = self.setting.with_untracked(|setting| {
            let (action, deletes) = match setting.prunes {
                Some(Pruning::Images) => (
                    "Keep fewer images",
                    "That keeps fewer images, and fewer deployments in history: the next cleanup deletes the rest, from a build registry for good.",
                ),
                _ => (
                    "Keep less history",
                    "That keeps less history: piqueld deletes the rest for good.",
                ),
            };
            let message = format!(
                "Change {} from {} to {}? {deletes}",
                setting.label,
                display(setting, &setting.value),
                display(setting, value),
            );
            (setting.keeps_less(value), action, message)
        });
        confirm_if(keeps_less, action, message, then);
    }

    /// Resets the setting to its default, once confirmed if it keeps less
    /// history; the note then says what it was. Pressed with the keyboard,
    /// `click` gives the field the focus, as the button goes away.
    fn reset(self, click: &web_sys::MouseEvent) {
        let default = self
            .setting
            .with_untracked(|setting| setting.default.clone());
        let click = click.clone();
        self.confirmed(&default, move || {
            self.focus(&click);
            let (key, was) = self
                .setting
                .with_untracked(|setting| (setting.key.clone(), display(setting, &setting.value)));
            self.send(format!("Reset, was {was}"), async move {
                Client::browser().reset_setting(&key).await
            });
        });
    }

    /// The current value and its editor, or a switch for a boolean.
    fn row(self, hidden: Signal<bool>) -> impl IntoView {
        let setting = self.setting.get_untracked();
        let switch = matches!(setting.kind, SettingKind::Boolean);
        let label = setting.label.clone();
        let value = move || {
            self.setting
                .with(|setting| display(setting, &setting.value))
        };
        view! {
            <li hidden={move || hidden.get()}>
                <div class="setting-name">
                    {help(&setting.label, prose(&setting.description))}
                    <div>
                        <label for={self.id("field")}>{setting.label}</label>
                        <code>{setting.key}</code>
                    </div>
                </div>
                <div class="setting-value">
                    <div class="setting-control">
                        {move || if !self.editable.get() {
                            view! { <span class="setting-fixed">{value}</span> }.into_any()
                        } else if switch {
                            self.switch().into_any()
                        } else {
                            self.editor(label.clone(), value).into_any()
                        }}
                        {self.reset_button()}
                    </div>
                    <p class="setting-note" id={self.id("note")}>
                        {self.status()}
                        {self.note()}
                    </p>
                </div>
            </li>
        }
    }

    /// Opens a draft of one setting. Save submits the draft. Enter also submits a numeric value.
    fn editor(
        self,
        label: String,
        value: impl Fn() -> String + Copy + Send + Sync + 'static,
    ) -> impl IntoView {
        let cancel = move || {
            self.revert();
            self.opened.set(false);
        };
        let about = self.setting.with_untracked(|setting| {
            let mut about = setting.description.clone();
            if matches!(setting.kind, SettingKind::Integer { nullable: true, .. }) {
                about.push_str(" Leave empty for no limit.");
            }
            about
        });
        let action = format!("Edit {label}");
        view! {
            <button type="button" class="btn btn-ghost" aria-label={move || format!("{action}, {}", value())}
                aria-haspopup="dialog" id={self.id("field")} disabled={move || self.saving.get()}
                on:click={move |_| {
                    self.revert();
                    self.opened.set(true);
                }}
            >
                {value} {Icon::Pencil.view()}
            </button>
            <Modal title="Edit setting" opened={self.opened} busy={self.saving}
                on_close={Callback::new(move |()| self.revert())}
            >
                <div class="stack-sm">
                    <label class="field" for={self.id("input")}>{label}</label>
                    <p class="hint" id={self.id("about")}>{prose(&about)}</p>
                    {self.control()}
                    {move || self.refused.get().map(|message| Tone::Bad.notice(message))}
                </div>
                <div class="form-actions">
                    <button type="button" class="btn" disabled={move || self.saving.get()}
                        on:click={move |_| cancel()}>"Cancel"</button>
                    <button type="button" class="btn btn-primary" disabled={move || self.saving.get()}
                        on:click={move |_| self.save()}>"Save"</button>
                </div>
            </Modal>
        }
    }

    /// Resets a changed setting, keeping the column aligned when unavailable.
    fn reset_button(self) -> impl IntoView {
        let name = move || {
            self.setting.with(|setting| {
                format!(
                    "Reset {} to its default, {}",
                    setting.label,
                    display(setting, &setting.default)
                )
            })
        };
        view! {
            <button
                type="button"
                class="btn btn-ghost btn-icon"
                aria-label={name}
                title={name}
                disabled={move || {
                    !self.manage.get()
                        || self.saving.get()
                        || self.setting.with(|setting| setting.source != SettingSource::Changed)
                }}
                on:click={move |click| self.reset(&click)}
            >
                {Icon::Restore.view()}
            </button>
        }
    }

    /// What a change is doing or did, announced to assistive technology:
    /// why it was refused, that it is being saved, or what it did.
    fn status(self) -> impl IntoView {
        let status = move || {
            self.refused
                .get()
                .map(|refused| ("bad", refused))
                .or_else(|| {
                    if self.saving.get() {
                        Some(("pending", "Saving…".to_owned()))
                    } else {
                        self.done.get().map(|(done, _)| ("ok", done))
                    }
                })
        };
        view! {
            <span
                class="setting-status"
                aria-live="polite"
                data-tone={move || status().map(|(tone, _)| tone)}
            >
                {move || status().map(|(_, message)| message)}
            </span>
        }
    }

    /// The default of a changed setting or why the value is read-only,
    /// with the value the configuration file overrides, then, for an
    /// editable setting that applies on restart, that a change waits for a
    /// restart.
    fn note(self) -> impl Fn() -> AnyView {
        move || {
            self.setting
                .with(|setting| {
                    let note = if setting.source == SettingSource::Configured {
                        Some(setting.overridden.as_ref().map_or_else(
                            || "Set in the configuration file".to_owned(),
                            |overridden| {
                                format!(
                                    "Set in the configuration file, over {}",
                                    display(setting, overridden)
                                )
                            },
                        ))
                    } else if let Some(needs) = &setting.needs {
                        Some(format!("Applies only with {needs}"))
                    } else if setting.source == SettingSource::Changed {
                        Some(format!("Default: {}", display(setting, &setting.default)))
                    } else {
                        None
                    };
                    let restart = (setting.editable
                        && setting.applies == SettingApplies::OnRestart)
                        .then(|| format!("Applies {}", setting.applies.label()));
                    match (note, restart) {
                        (Some(note), Some(restart)) => Some(format!("{note}. {restart}")),
                        (note, restart) => note.or(restart),
                    }
                })
                .into_any()
        }
    }

    /// The field itself, by what the setting takes: a switch, a choice or
    /// a number.
    fn control(self) -> AnyView {
        let (key, kind) = self
            .setting
            .with_untracked(|setting| (setting.key.clone(), setting.kind.clone()));
        match kind {
            SettingKind::Boolean => self.switch().into_any(),
            SettingKind::Choice { values } => self.choice(values).into_any(),
            SettingKind::Integer { nullable, .. } => {
                let size = key.ends_with("_bytes");
                self.number(nullable, size).into_any()
            }
        }
    }

    /// A switch, with `On` or `Off` beside it. It saves when changed, and
    /// takes no other change until that is saved.
    fn switch(self) -> impl IntoView {
        view! {
            <span class="setting-aside">
                {move || if self.draft.with(|draft| draft == "true") { "On" } else { "Off" }}
            </span>
            <input
                type="checkbox"
                role="switch"
                class="switch"
                id={self.id("field")}
                aria-describedby={self.id("note")}
                prop:checked={move || self.draft.with(|draft| draft == "true")}
                on:click={move |click| {
                    if self.saving.get_untracked() {
                        click.prevent_default();
                    }
                }}
                on:change={move |event| {
                    self.draft.set(event_target_checked(&event).to_string());
                    self.save();
                }}
            />
        }
    }

    /// A draft choice among `values`.
    fn choice(self, values: Vec<String>) -> impl IntoView {
        view! {
            <span class="field">
                <select
                    id={self.id("input")}
                    aria-describedby={self.id("about")}
                    disabled={move || self.saving.get()}
                    on:change={move |event| {
                        self.draft.set(event_target_value(&event));
                        self.refused.set(None);
                    }}
                >
                    {values
                        .into_iter()
                        .map(|choice| {
                            let (name, chosen) = (choice.clone(), choice.clone());
                            view! {
                                <option
                                    value={choice}
                                    prop:selected={move || self.draft.with(|draft| *draft == chosen)}
                                >
                                    {name}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            </span>
        }
    }

    /// A number, empty for no limit when `nullable`, with a size preview for bytes.
    fn number(self, nullable: bool, bytes: bool) -> impl IntoView {
        view! {
            {bytes
                .then(|| {
                    view! {
                        <span class="setting-aside">
                            {move || {
                                self.draft
                                    .with(|draft| draft.trim().parse().ok())
                                    .map(|bytes| Bytes(bytes).to_string())
                            }}
                        </span>
                    }
                })}
            <span class="field">
                <input
                    type="text"
                    inputmode="numeric"
                    autocomplete="off"
                    id={self.id("input")}
                    aria-describedby={self.id("about")}
                    aria-invalid={move || self.refused.with(Option::is_some).then_some("true")}
                    placeholder={nullable.then_some("No limit")}
                    readonly={move || self.saving.get()}
                    prop:value={move || self.draft.get()}
                    on:input={move |event| {
                        self.draft.set(event_target_value(&event));
                        self.refused.set(None);
                        self.done.set(None);
                    }}
                    on:keydown={move |event| match event.key().as_str() {
                        "Enter" => {
                            event.prevent_default();
                            self.save();
                        }
                        "Escape" => self.revert(),
                        _ => {}
                    }}
                />
            </span>
        }
    }
}
