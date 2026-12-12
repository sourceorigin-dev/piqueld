//! `/settings` page, in tabs: the daemon settings, each changed in its own
//! field and applied at once, split into those that keep history and the
//! rest; the integrations; then the host's settings, read-only.
use super::github::{self, GithubCard};
use super::management::remember_tab;
use super::observability::Refresh;
use super::ui::{
    Icon, PageHeader, TabSet, Tone, confirm_if, empty, focus, key_values, loading, prose,
};
use super::{ClientErrorExt, UserError, access::can, live_row};
use crate::application::{Tab, named_tab};
use crate::terminal::KeyName;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_query_map;
use piqueld_client::{
    Client, ClientError,
    access::{GlobalPermission, Permission},
    observability::Bytes,
    system::{HostConfiguration, Pruning, Setting, SettingKind, SettingSource},
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// How often the page reads the settings again, for changes made elsewhere.
const REFRESH: Duration = Duration::from_secs(30);

/// Tabs of the `/settings` page.
const SETTINGS_TABS: [Tab; 4] = [Tab::General, Tab::Retention, Tab::Integrations, Tab::Host];

/// Shows only integrations to managers without access to the host configuration.
#[component]
pub(super) fn SettingsPage() -> impl IntoView {
    let readable = can(Permission::Global(GlobalPermission::SystemRead));
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    view! {
        <PageHeader
            title="Settings"
            description="How this installation runs, and the services it connects to."
        />
        <Show when={move || readable.get()} fallback={move || view! {
            <Show when={move || manage.get()}>
                <h2>"Integrations"</h2>
                <Integrations />
            </Show>
        }}>
            <SettingsTabs />
        </Show>
    }
}

/// Integration cards shared by the standalone view and the Integrations tab.
#[component]
fn Integrations() -> impl IntoView {
    view! {
        <div class="stack">
            <super::dns::DnsProviders />
            <super::tailnet::Tailnet />
            <super::tailnet_services::TailnetServices />
            <super::addresses::Addresses />
            <GithubCard />
        </div>
    }
}

/// `/settings` page, opening the tab `?tab=` names, or Integrations when
/// GitHub sends the browser back. The daemon settings stay on the page while
/// another tab is shown, so a number being typed keeps its field; the
/// integrations, which poll, are only there while their tab is.
#[component]
fn SettingsTabs() -> impl IntoView {
    let daemon = Daemon::new();
    let query = use_query_map().get_untracked();
    let tabs = TabSet::new(
        "Settings sections",
        RwSignal::new(if github::Return::parse(&query).is_some() {
            Tab::Integrations
        } else {
            named_tab(&SETTINGS_TABS, query.get("tab").as_deref())
        }),
    );
    remember_tab(tabs.selected);
    view! {
        {tabs.bar(&SETTINGS_TABS, None)}
        {tabs
            .panel(
                Tab::General,
                view! {
                    {lead("Daemon settings apply as soon as they are saved.")}
                    {daemon.status()}
                    {daemon.cards(Tab::General)}
                },
            )}
        {tabs
            .panel(
                Tab::Retention,
                view! {
                    {lead(
                        "How long piqueld keeps history, build output and images. Keeping less asks first, then deletes the rest for good.",
                    )}
                    {daemon.status()}
                    {daemon.cards(Tab::Retention)}
                },
            )}
        {tabs
            .panel(
                Tab::Integrations,
                view! {
                    {lead("External services this installation connects to.")}
                    <Show when={move || tabs.selected.get() == Tab::Integrations}>
                        <Integrations />
                    </Show>
                },
            )}
        {tabs
            .panel(
                Tab::Host,
                view! {
                    {lead(
                        "Set in the daemon's configuration file, read-only here. A change needs a restart.",
                    )}
                    {daemon.status()}
                    {move || daemon.host()}
                },
            )}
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

    /// A card for each section of daemon settings: those keeping history
    /// or images on [`Tab::Retention`], else the others.
    fn cards(self, tab: Tab) -> impl IntoView {
        let retention = tab == Tab::Retention;
        view! {
            <div class="stack">
                <For
                    each={move || sections(self.settings.get(), retention)}
                    key={|(title, settings)| {
                        let keys: Vec<String> = settings
                            .iter()
                            .map(|setting| setting.key.clone())
                            .collect();
                        (title.clone(), keys)
                    }}
                    children={move |(title, initial)| {
                        view! {
                            <section class="card">
                                <header>
                                    <h3>{title}</h3>
                                </header>
                                <ul class="setting-list">
                                    {initial
                                        .into_iter()
                                        .map(|initial| {
                                            Field::new(self.settings, self.refresh, self.manage, initial)
                                                .row()
                                        })
                                        .collect_view()}
                                </ul>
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

/// The daemon settings by section, in the order the daemon lists them: the
/// sections with a setting that keeps history or images when `retention`,
/// else the others.
fn sections(settings: Vec<Setting>, retention: bool) -> Vec<(String, Vec<Setting>)> {
    let mut sections: Vec<(String, Vec<Setting>)> = Vec::new();
    for setting in settings {
        match sections.last_mut() {
            Some((section, settings)) if *section == setting.section => settings.push(setting),
            _ => sections.push((setting.section.clone(), vec![setting])),
        }
    }
    sections.retain(|(_, settings)| {
        settings.iter().any(|setting| setting.prunes.is_some()) == retention
    });
    sections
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
        #[cfg_attr(
            dylint_lib = "standard_lints",
            expect(
                string_literal_logic,
                reason = "a setting's key is free text; `_bytes` names a size"
            )
        )]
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
    /// Whether the field takes changes: the account may make them, the
    /// configuration file doesn't set the setting, and the installation has
    /// what it needs.
    editable: Memo<bool>,
    /// What the field shows: the setting's value, until typed over.
    draft: RwSignal<String>,
    /// Whether a number typed over the setting's value isn't saved, nor
    /// being saved.
    unsaved: Memo<bool>,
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
        let editable = Memo::new(move |_| {
            manage.get()
                && setting.with(|setting| {
                    setting.needs.is_none() && setting.source != SettingSource::Configured
                })
        });
        let saving = RwSignal::new(false);
        let unsaved = Memo::new(move |_| {
            !saving.get()
                && setting.with(|setting| {
                    matches!(setting.kind, SettingKind::Integer { .. })
                        && draft.with(|draft| draft.trim() != text(&setting.value))
                })
        });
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
            unsaved,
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
    /// the field keeps what was typed, but not a switch or a choice.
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
                        && !matches!(setting.kind, SettingKind::Integer { .. })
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
                SettingKind::Boolean => Value::Bool(draft.parse() == Ok(true)),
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

    /// The setting's row: what it is, then its field with the button
    /// resetting it and the note under them. The button's place and the
    /// note keep their size, so a change moves nothing; only a refusal from
    /// the daemon too long for the note takes a second line.
    fn row(self) -> impl IntoView {
        let setting = self.setting.get_untracked();
        view! {
            <li>
                <div class="setting-name">
                    <label for={self.id("field")}>{setting.label}</label>
                    <code>{setting.key}</code>
                    <div id={self.id("about")}>
                        {setting
                            .description
                            .lines()
                            .map(|paragraph| view! { <p class="hint">{prose(paragraph)}</p> })
                            .collect_view()}
                    </div>
                </div>
                <div class="setting-value">
                    <div class="setting-control">
                        <Show
                            when={move || self.editable.get()}
                            fallback={move || {
                                view! {
                                    <span class="setting-fixed">
                                        {move || {
                                            self.setting
                                                .with(|setting| match &setting.value {
                                                    Value::String(choice) => {
                                                        view! { <code>{choice.clone()}</code> }
                                                            .into_any()
                                                    }
                                                    value => display(setting, value).into_any(),
                                                })
                                        }}
                                    </span>
                                }
                            }}
                        >
                            {self.control()}
                        </Show>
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

    /// The icon button resetting a changed setting, with its default as its
    /// name. It keeps its place, hidden, while there is nothing to reset,
    /// the account may not, or a number isn't saved, so that Tab goes from
    /// the field to **Save**.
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
                        || self.unsaved.get()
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

    /// The rest of the note, for a number that isn't saved: that it isn't,
    /// unless its refusal says so, then **Save**, unless the page refused
    /// a number that saving would refuse again, and **Cancel**.
    /// Otherwise why the setting has no field, such as the configuration
    /// file setting it, the default of a changed setting, or how to set no
    /// limit.
    fn note(self) -> impl Fn() -> AnyView {
        let button = move |name: &'static str, act: fn(Self)| {
            view! {
                <button
                    type="button"
                    on:click={move |click| {
                        self.focus(&click);
                        act(self);
                    }}
                >
                    {name}
                </button>
            }
        };
        move || {
            let refused = self.refused.with(Option::is_some);
            if self.unsaved.get() {
                return view! {
                    {(!refused).then(|| view! { <span class="setting-unsaved">"Not saved"</span> })}
                    {(!refused || self.typed().is_ok()).then(|| button("Save", Self::save))}
                    {button("Cancel", Self::revert)}
                }
                .into_any();
            }
            if refused {
                return ().into_any();
            }
            self.setting
                .with(|setting| {
                    if setting.source == SettingSource::Configured {
                        Some("Set in the configuration file".to_owned())
                    } else if let Some(needs) = &setting.needs {
                        Some(format!("Applies only with {needs}"))
                    } else if setting.source == SettingSource::Changed {
                        Some(format!("Default: {}", display(setting, &setting.default)))
                    } else if self.editable.get()
                        && matches!(setting.kind, SettingKind::Integer { nullable: true, .. })
                    {
                        Some("Empty for no limit".to_owned())
                    } else {
                        None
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
                #[cfg_attr(
                    dylint_lib = "standard_lints",
                    expect(
                        string_literal_logic,
                        reason = "a setting's key is free text; `_bytes` names a size"
                    )
                )]
                let size = key.ends_with("_bytes");
                self.number(nullable, size).into_any()
            }
        }
    }

    /// What describes the field to assistive technology: its note, then
    /// the setting's description.
    fn described(self) -> String {
        format!("{} {}", self.id("note"), self.id("about"))
    }

    /// A switch, with `On` or `Off` beside it. It saves when changed, and
    /// takes no other change until that is saved.
    fn switch(self) -> impl IntoView {
        view! {
            <span class="setting-aside">
                {move || if self.draft.with(|draft| draft.parse() == Ok(true)) { "On" } else { "Off" }}
            </span>
            <input
                type="checkbox"
                role="switch"
                class="switch"
                id={self.id("field")}
                aria-describedby={self.described()}
                prop:checked={move || self.draft.with(|draft| draft.parse() == Ok(true))}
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

    /// A choice among `values`. It saves when changed, and takes no other
    /// change until that is saved.
    fn choice(self, values: Vec<String>) -> impl IntoView {
        view! {
            <span class="field">
                <select
                    id={self.id("field")}
                    aria-describedby={self.described()}
                    on:change={move |event| {
                        if self.saving.get_untracked() {
                            event_target::<web_sys::HtmlSelectElement>(&event)
                                .set_value(&self.draft.get_untracked());
                            return;
                        }
                        self.draft.set(event_target_value(&event));
                        self.save();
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

    /// A number, empty for no limit when `nullable`. It saves on Enter, or
    /// with **Save** in the note, and Escape drops it: leaving the field
    /// does neither, so a half-typed number is never saved. Enter goes no
    /// further, so it never also answers the confirmation it may open. A size in
    /// `bytes` shows its binary-prefixed size beside it.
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
                    id={self.id("field")}
                    aria-describedby={self.described()}
                    aria-invalid={move || self.refused.with(Option::is_some).then_some("true")}
                    data-unsaved={move || self.unsaved.get()}
                    placeholder={nullable.then_some("No limit")}
                    readonly={move || self.saving.get()}
                    prop:value={move || self.draft.get()}
                    on:input={move |event| {
                        self.draft.set(event_target_value(&event));
                        self.refused.set(None);
                        self.done.set(None);
                    }}
                    on:keydown={move |event| {
                        let key = KeyName::parse(&event.key());
                        if matches!(key, KeyName::Enter) {
                            event.prevent_default();
                            self.save();
                        } else if matches!(key, KeyName::Escape) {
                            self.revert();
                        }
                    }}
                />
            </span>
        }
    }
}
