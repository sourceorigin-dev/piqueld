//! `/machines` page: the host and the machines that join its Swarm, what
//! each may take, and how placement ranks them.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, PageHeader, Tone, checkbox, empty, loaded, text_field};
use super::{UserError, access::can, confirm};
use crate::overview::MachineDraft;
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    observability::Bytes,
    system::{
        Machine, MachineState, MachineView, Machines, NodeState, PreviewCapacity, SettingSource,
    },
};

/// `/machines` page: every machine, with forms to add, change and remove
/// them for accounts with `settings:manage`. Machines the configuration
/// file declares are read-only.
#[component]
pub(super) fn MachinesPage() -> impl IntoView {
    let refresh = Refresh::new();
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let outcome = Outcome::new();
    let form = MachineForm::new();
    let opened = RwSignal::new(false);
    let invalid = RwSignal::new(None::<String>);
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().machines().await.user_error() }
    });
    let edit = move |machine: Option<Machine>| {
        form.load(machine.as_ref());
        invalid.set(None);
        opened.set(true);
    };
    let save = move || match form.draft().request() {
        Ok(machine) => {
            opened.set(false);
            outcome.run(
                async move { Client::browser().put_machine(&machine).await },
                |machine| format!("Saved {}.", machine.name),
                refresh,
            );
        }
        Err(message) => invalid.set(Some(message)),
    };
    let rows = Rows {
        manage,
        outcome,
        refresh,
        edit: Callback::new(edit),
    };
    view! {
        <PageHeader
            title="Machines"
            description="The host and the machines that join its Swarm: each one's room for previews, priority and health. Machines set in the configuration file are read-only."
        >
            <button type="button" class="btn" on:click={move |_| refresh.request()}>
                {Icon::Refresh.view()}
                "Refresh"
            </button>
        </PageHeader>
        <section class="card">
            <header>
                <div>
                    <h3>"Machines"</h3>
                    <p>
                        "Each machine's state, priority and room for previews, and what its Swarm node and Docker Engine report."
                    </p>
                </div>
                <Show when={move || manage.get()}>
                    <button type="button" class="btn btn-sm btn-primary" on:click={move |_| edit(None)}>
                        {Icon::Plus.view()}
                        "Add machine"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || outcome.message.get().map(|(tone, message)| tone.notice(message))}
                {loaded(data, "Loading machines…", move |machines| rows.table(&machines))}
            </div>
            <Modal title="Machine" opened={opened} wide=true>
                {form.view()}
                {move || invalid.get().map(|message| Tone::Bad.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || outcome.busy.get()}
                        on:click={move |_| save()}
                    >
                        "Save machine"
                    </button>
                </div>
            </Modal>
        </section>
    }
}

/// What the rows of the machine table need to change machines.
#[derive(Clone, Copy)]
struct Rows {
    /// Whether the account may change machines.
    manage: Signal<bool>,
    /// The outcome of the last change.
    outcome: Outcome,
    /// Reloads the list after a change.
    refresh: Refresh,
    /// Opens the form for a machine, or for a new one.
    edit: Callback<Option<Machine>>,
}

impl Rows {
    /// The row of `view`, with buttons to edit and remove it, unless the
    /// configuration file declares it.
    fn row(self, view: &MachineView) -> AnyView {
        let machine = view.machine.clone();
        let name = machine.name.clone();
        let host = name.is_host();
        let configured = view.source == SettingSource::Configured;
        let removable = match view.source {
            SettingSource::Default => None,
            SettingSource::Configured => view.overrides_stored.then(|| (
                "Remove saved",
                format!("Remove the settings saved for {name}? The configuration file's stay in use."),
                "Saved settings removed.",
            )),
            SettingSource::Changed if host => Some((
                "Reset",
                "Reset this host's settings to their defaults? It runs previews without limits again.".to_owned(),
                "Host settings reset.",
            )),
            SettingSource::Changed => Some((
                "Remove",
                format!("Remove {name}? Nothing is placed on it any more."),
                "Machine removed.",
            )),
        };
        view! {
            <tr>
                <td>
                    <strong>{if host { "This host".to_owned() } else { name.to_string() }}</strong>
                    {machine.settings.docker.as_ref().map(|docker| view! { <div class="muted">{docker.to_string()}</div> })}
                    {configured.then(|| view! { <div class="muted">"Set in the configuration file"</div> })}
                </td>
                <td>{state_badge(machine.settings.state)}</td>
                <td>{machine.settings.priority}</td>
                <td>{swarm(view)}</td>
                <td>{capacity(machine.settings.previews.as_ref())}</td>
                <td>{if host { "—" } else if machine.settings.alert { "On" } else { "Off" }}</td>
                <td class="actions">
                    <Show when={move || self.manage.get()}>
                        <span class="btn-group btn-group-end">
                            {(!configured).then(|| view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    disabled={move || self.outcome.busy.get()}
                                    on:click={
                                        let machine = machine.clone();
                                        move |_| self.edit.run(Some(machine.clone()))
                                    }
                                >
                                    "Edit"
                                </button>
                            })}
                            {removable.clone().map(|(label, question, done)| view! {
                                <button
                                    type="button"
                                    class="btn btn-ghost btn-sm"
                                    disabled={move || self.outcome.busy.get()}
                                    on:click={
                                        let name = name.clone();
                                        move |_| {
                                            let name = name.clone();
                                            confirm(
                                                label,
                                                question.clone(),
                                                move || {
                                                    self.outcome.run(
                                                        async move { Client::browser().delete_machine(&name).await },
                                                        move |()| done.into(),
                                                        self.refresh,
                                                    );
                                                },
                                            );
                                        }
                                    }
                                >
                                    {label}
                                </button>
                            })}
                        </span>
                    </Show>
                </td>
            </tr>
        }
        .into_any()
    }

    /// The table of `machines`, with a notice when the Swarm must move first,
    /// and how to join each machine that hasn't joined.
    fn table(self, machines: &Machines) -> AnyView {
        let address = machines.address.clone();
        let moved = address.needs_recreate().then(|| {
            Tone::Bad.notice(
                format!(
                    "The Swarm advertises {}, where other machines can't stay joined. Stop piqueld and run piqueld swarm recreate to move it to {}.",
                    address.advertised.as_deref().unwrap_or_default(),
                    address.configured.as_deref().unwrap_or_default(),
                ),
            )
        });
        let joins = machines
            .machines
            .iter()
            .filter(|view| {
                !view.machine.name.is_host() && view.health.swarm == NodeState::NotJoined
            })
            .map(|view| {
                join_notice(
                    &view.machine.name.to_string(),
                    address.configured.as_deref(),
                )
            })
            .collect_view();
        if machines.machines.is_empty() {
            return empty("No machines.");
        }
        view! {
            {moved}
            <div class="table-wrap">
                <table class="table">
                    <thead>
                        <tr>
                            <th>"Name"</th>
                            <th>"State"</th>
                            <th>"Priority"</th>
                            <th>"Swarm"</th>
                            <th>"Previews"</th>
                            <th>"Alerts"</th>
                            <th></th>
                        </tr>
                    </thead>
                    <tbody>{machines.machines.iter().map(|view| self.row(view)).collect_view()}</tbody>
                </table>
            </div>
            {joins}
        }
        .into_any()
    }
}

/// How to join machine `name` to the Swarm listening on `address`.
fn join_notice(name: &str, address: Option<&str>) -> AnyView {
    match address {
        Some(address) => Tone::Info.notice(
            view! {
                <p>{format!("Join {name} to the Swarm: print the token on the host, then join from {name}.")}</p>
                <pre>
                    {format!(
                        "docker swarm join-token --quiet worker\ndocker swarm join --token <token> --advertise-addr <{name}'s address> {address}:2377",
                    )}
                </pre>
            },
        ),
        None => Tone::Warn.notice(
            format!(
                "{name} can't join the Swarm until docker.swarm_address is set in the daemon's configuration."
            ),
        ),
    }
}

/// A machine's state as a badge.
fn state_badge(state: MachineState) -> AnyView {
    match state {
        MachineState::Active => Tone::Ok.badge("Active"),
        MachineState::Draining => Tone::Warn.badge("Draining"),
        MachineState::Disabled => Tone::Neutral.badge("Disabled"),
    }
}

/// What Swarm and a machine's engine report, as a badge and why it fails.
fn swarm(view: &MachineView) -> AnyView {
    let health = &view.health;
    let (tone, label) = match health.swarm {
        NodeState::Ready if health.engine_reachable == Some(false) => {
            (Tone::Bad, "Engine unreachable")
        }
        NodeState::Ready => (Tone::Ok, "Ready"),
        NodeState::Down if view.machine.settings.alert => (Tone::Bad, "Down"),
        NodeState::Down => (Tone::Neutral, "Off"),
        NodeState::NotJoined => (Tone::Pending, "Not joined"),
        NodeState::Unknown => (Tone::Neutral, "Unknown"),
    };
    view! {
        {tone.badge(label)}
        {health.message.clone().map(|message| view! { <div class="muted">{message}</div> })}
    }
    .into_any()
}

/// A preview capacity in words: each limit, or no limit.
fn capacity(capacity: Option<&PreviewCapacity>) -> String {
    let Some(capacity) = capacity else {
        return "None".into();
    };
    let limits = [
        capacity
            .cpu_millis
            .map(|millis| format!("{millis} millicores")),
        capacity.memory_bytes.map(|bytes| Bytes(bytes).to_string()),
        capacity.previews.map(|count| format!("{count} previews")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if limits.is_empty() {
        "No limit".into()
    } else {
        limits.join(", ")
    }
}

/// Declares `MachineForm`, one signal per `MachineDraft` field for the
/// dialog's inputs to bind to, and its conversions from and to the draft.
macro_rules! machine_form {
    ($($field:ident: $type:ty),* $(,)?) => {
        /// The fields of the `MachineDraft` the dialog edits.
        #[derive(Clone, Copy)]
        struct MachineForm {
            $($field: RwSignal<$type>,)*
        }

        impl MachineForm {
            /// The form of a new machine.
            fn new() -> Self {
                let draft = MachineDraft::new(None);
                Self { $($field: RwSignal::new(draft.$field),)* }
            }

            /// Shows `machine`, or a new machine's defaults.
            fn load(self, machine: Option<&Machine>) {
                let draft = MachineDraft::new(machine);
                $(self.$field.set(draft.$field);)*
            }

            /// The draft as currently edited.
            fn draft(self) -> MachineDraft {
                MachineDraft { $($field: self.$field.get_untracked(),)* }
            }
        }
    };
}

machine_form! {
    name: String,
    existing: bool,
    docker: String,
    previews: bool,
    cpu_millis: String,
    memory_mib: String,
    max_previews: String,
    priority: String,
    state: MachineState,
    alert: bool,
}

impl MachineForm {
    /// Renders the form's fields. The host has no engine endpoint or alerts.
    fn view(self) -> impl IntoView {
        let host = move || self.draft().is_host();
        view! {
            <div class="stack-sm">
                <fieldset class="stack-sm" disabled={move || self.existing.get()}>
                    {text_field("Name", self.name)}
                </fieldset>
                <div class="stack-sm" hidden={host}>
                    {text_field("Docker Engine", self.docker)}
                    <p class="hint">
                        "tcp://host:port. The connection isn't encrypted and controls the machine's engine: only this host should reach that port, over an encrypted network such as a tailnet."
                    </p>
                </div>
                {checkbox("Runs previews", self.previews)}
                <div class="stack-sm" hidden={move || !self.previews.get()}>
                    {text_field("CPU for previews (millicores)", self.cpu_millis)}
                    {text_field("Memory for previews (MiB)", self.memory_mib)}
                    {text_field("Previews at most", self.max_previews)}
                    <p class="hint">
                        "Previews reserve their services' CPU and memory limits times their replicas. Leave a field empty for no limit."
                    </p>
                </div>
                {text_field("Priority", self.priority)}
                <p class="hint">"Placement prefers the active machine with the highest priority."</p>
                <label class="field">
                    <span>"State"</span>
                    <select
                        prop:value={move || self.state.get().to_string()}
                        on:change={move |event| {
                            if let Some(state) = MachineState::parse(&event_target_value(&event)) {
                                self.state.set(state);
                            }
                        }}
                    >
                        <option value="active">"Active"</option>
                        <option value="draining">"Draining: place nothing new on it"</option>
                        <option value="disabled">"Disabled: place nothing new, and stop its alerts"</option>
                    </select>
                </label>
                <div class="stack-sm" hidden={host}>
                    {checkbox("Alert when unavailable", self.alert)}
                    <p class="hint">
                        "Turn it off for a machine that's often off, such as a workstation, so it isn't reported down."
                    </p>
                </div>
            </div>
        }
    }
}
