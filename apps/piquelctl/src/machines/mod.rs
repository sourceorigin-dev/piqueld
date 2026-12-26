//! `machine`: the host and the other machines of its Swarm, what each may
//! take, and how placement ranks them.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::report},
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{
        Machine, MachineName, MachineSettings, MachineState, MachineView, Machines, NodeState,
        PreviewCapacity, SettingSource,
    },
};

/// `piquelctl machine` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum MachineCommand {
    /// List every machine, the host included, with its state, priority,
    /// capacity, where its settings come from, and what Swarm and its Docker
    /// Engine report.
    ///
    /// Needs `system:read` or `settings:manage`. It is what `machine` alone
    /// shows.
    List,
    /// Show one machine, and how to join it to the Swarm.
    ///
    /// Needs `system:read` or `settings:manage`.
    Show {
        /// The machine's name, such as `nixosbtw`; `host` is the host.
        name: MachineName,
    },
    /// Add a machine, or change its settings. Options you omit keep the
    /// current settings; a new machine needs `--docker`, and is active,
    /// alerts, runs no previews and has priority 0 unless you say so.
    ///
    /// It applies at once, and the change is recorded in the audit trail.
    /// A machine the configuration file declares can't be changed here.
    /// Needs `settings:manage`.
    Set(SetArgs),
    /// Remove a machine added with `set` or in the dashboard. Removing
    /// `host` resets its settings to their defaults. A machine the
    /// configuration file declares stays.
    ///
    /// Needs `settings:manage`.
    Remove {
        /// The machine's name.
        name: MachineName,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// `piquelctl machine set` options.
#[derive(Args, Debug)]
pub(crate) struct SetArgs {
    /// The machine's name, such as `nixosbtw`; `host` is the host.
    name: MachineName,
    /// Its Docker Engine, as `tcp://host:port`. Only the host should reach
    /// that port, over an encrypted network such as a tailnet. The host
    /// takes none.
    #[arg(long, value_name = "ENDPOINT")]
    docker: Option<String>,
    /// Run previews on it.
    #[arg(long, conflicts_with = "no_previews")]
    previews: bool,
    /// Run no previews on it.
    #[arg(long)]
    no_previews: bool,
    /// Millicores of CPU previews may reserve on it, or `none` for no limit.
    #[arg(long, value_name = "MILLICORES|none", value_parser = limit)]
    cpu_millis: Option<Limit>,
    /// Bytes of memory previews may reserve on it, or `none` for no limit.
    #[arg(long, value_name = "BYTES|none", value_parser = limit)]
    memory_bytes: Option<Limit>,
    /// How many previews may run on it, or `none` for no limit.
    #[arg(long, value_name = "COUNT|none", value_parser = limit)]
    max_previews: Option<Limit>,
    /// Placement prefers the machine with the highest priority.
    #[arg(long)]
    priority: Option<u16>,
    /// `active`; `draining`, where placement puts nothing new; or
    /// `disabled`, which also stops its alerts.
    #[arg(long, value_parser = state)]
    state: Option<MachineState>,
    /// Whether it being unreachable for 5 minutes records
    /// `machine_unavailable`: `true` or `false`, such as for a workstation
    /// that is off at night.
    #[arg(long, value_name = "true|false")]
    alert: Option<bool>,
}

/// A limit on the command line: a whole number, or `none` for no limit.
#[derive(Clone, Copy, Debug)]
struct Limit(Option<u64>);

/// Reads a [`Limit`].
fn limit(value: &str) -> std::result::Result<Limit, String> {
    match value {
        "none" => Ok(Limit(None)),
        value => value
            .parse()
            .map(|value| Limit(Some(value)))
            .map_err(|_unparsed| format!("expected a whole number or `none`, not {value:?}")),
    }
}

/// Reads a machine state.
fn state(value: &str) -> std::result::Result<MachineState, String> {
    MachineState::parse(value)
        .ok_or_else(|| format!("expected `active`, `draining` or `disabled`, not {value:?}"))
}

impl SetArgs {
    /// `current`, or a new machine's settings, changed by these options.
    ///
    /// # Errors
    /// An endpoint that isn't `tcp://host:port`, or a limit too large.
    fn apply(&self, current: Option<MachineSettings>) -> Result<MachineSettings> {
        let mut settings = current.unwrap_or(MachineSettings {
            docker: None,
            previews: None,
            priority: 0,
            state: MachineState::Active,
            alert: true,
        });
        if let Some(docker) = &self.docker {
            settings.docker =
                Some(docker.clone().try_into().map_err(|error| {
                    CliError::new(ErrorKind::Input, format!("--docker {error}"))
                })?);
        }
        if self.previews {
            settings.previews.get_or_insert_default();
        }
        if self.no_previews {
            settings.previews = None;
        }
        if let Some(capacity) = settings.previews.as_mut() {
            let narrow = |Limit(value): Limit| {
                value.map(u32::try_from).transpose().map_err(|error| {
                    CliError::new(ErrorKind::Input, format!("a limit is too large: {error}"))
                })
            };
            if let Some(cpu) = self.cpu_millis {
                capacity.cpu_millis = narrow(cpu)?;
            }
            if let Some(Limit(memory)) = self.memory_bytes {
                capacity.memory_bytes = memory;
            }
            if let Some(count) = self.max_previews {
                capacity.previews = narrow(count)?;
            }
        }
        settings.priority = self.priority.unwrap_or(settings.priority);
        settings.state = self.state.unwrap_or(settings.state);
        settings.alert = self.alert.unwrap_or(settings.alert);
        Ok(settings)
    }
}

impl MachineCommand {
    /// Runs a machine command; `None`, `machine` alone, lists them.
    pub(crate) async fn run(
        command: Option<&Self>,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
        match command.unwrap_or(&Self::List) {
            Self::List => console.emit(&client.machines().await?),
            Self::Show { name } => {
                let machines = client.machines().await?;
                let machine = machines
                    .machines
                    .iter()
                    .find(|machine| machine.machine.name == *name)
                    .ok_or_else(|| Self::unknown(name))?;
                console.emit(&JoinReport {
                    machine,
                    address: machines.address.configured.as_deref(),
                })
            }
            Self::Set(args) => {
                let current = client
                    .machines()
                    .await?
                    .machines
                    .into_iter()
                    .find(|machine| machine.machine.name == args.name)
                    .map(|machine| machine.machine.settings);
                let machine = Machine {
                    name: args.name.clone(),
                    settings: args.apply(current)?,
                };
                console.emit(&client.put_machine(&machine).await?)
            }
            Self::Remove { name, yes } => {
                console
                    .confirm(*yes, &format!("Remove machine {name:?}?"))
                    .await?;
                client.delete_machine(name).await?;
                console.emit(&crate::output::reports::NameDeletionReport {
                    deleted: name.as_str(),
                })
            }
        }
    }

    /// The error for a machine `machine list` doesn't have.
    fn unknown(name: &MachineName) -> CliError {
        CliError::new(
            ErrorKind::Input,
            format!("no machine is named {name:?}; `piquelctl machine list` lists them"),
        )
    }
}

/// A preview capacity in words: each limit, or `unlimited`.
fn capacity(capacity: Option<&PreviewCapacity>) -> String {
    let Some(capacity) = capacity else {
        return "no previews".into();
    };
    let limit = |value: Option<String>, unit: &str| {
        value.map_or_else(|| format!("any {unit}"), |value| format!("{value} {unit}"))
    };
    format!(
        "{}, {}, {}",
        limit(
            capacity.cpu_millis.map(|value| value.to_string()),
            "millicores"
        ),
        limit(
            capacity.memory_bytes.map(|value| value.to_string()),
            "bytes"
        ),
        limit(capacity.previews.map(|value| value.to_string()), "previews"),
    )
}

/// What Swarm and a machine's engine report, in words.
fn health(view: &MachineView) -> String {
    let swarm = match view.health.swarm {
        NodeState::Ready => "ready",
        NodeState::Down => "down",
        NodeState::NotJoined => "not joined",
        NodeState::Unknown => "unknown",
    };
    match (view.health.engine_reachable, &view.health.message) {
        (Some(false), message) => format!(
            "{swarm}, engine unreachable: {}",
            message.as_deref().unwrap_or("no reason given")
        ),
        _ => swarm.to_owned(),
    }
}

report!(Machines, self, out, {
    if self.address.needs_recreate() {
        out.label(
            "Swarm problem",
            format_args!(
                "other machines can't stay joined until the Swarm moves to docker.swarm_address {}: stop piqueld and run `piqueld swarm recreate`",
                self.address.configured.as_deref().unwrap_or_default()
            ),
        )?;
    }
    out.table(
        &self.machines,
        "No machines.",
        [
            "NAME", "STATE", "PRIORITY", "SWARM", "PREVIEWS", "ALERT", "SOURCE",
        ],
        |view| {
            let settings = &view.machine.settings;
            [
                view.machine.name.to_string(),
                settings.state.to_string(),
                settings.priority.to_string(),
                health(view),
                capacity(settings.previews.as_ref()),
                if settings.alert { "on" } else { "off" }.to_owned(),
                view.source.label().to_owned(),
            ]
        },
    )
});

report!(Machine, self, out, {
    let settings = &self.settings;
    out.line(format_args!("Machine {}", self.name))?;
    if let Some(docker) = &settings.docker {
        out.label("Docker Engine", docker)?;
    }
    out.label("State", settings.state)?;
    out.label("Priority", settings.priority)?;
    out.label("Previews", capacity(settings.previews.as_ref()))?;
    out.label(
        "Alert when unavailable",
        if settings.alert { "on" } else { "off" },
    )
});

/// `machine show` result: the machine, and how to join it to the Swarm.
#[derive(serde::Serialize)]
pub(crate) struct JoinReport<'a> {
    /// The machine, with its health.
    #[serde(flatten)]
    machine: &'a MachineView,
    /// `docker.swarm_address`, where it joins; `None` until it is set.
    #[serde(skip)]
    address: Option<&'a str>,
}

report!(JoinReport<'_>, self, out, {
    self.machine.machine.render_human(out)?;
    out.label("Source", self.machine.source.label())?;
    if self.machine.source == SettingSource::Configured && self.machine.overrides_stored {
        out.label(
            "Saved settings",
            "unused while the configuration file declares this machine",
        )?;
    }
    out.label("Swarm", health(self.machine))?;
    if let Some(node) = &self.machine.health.node_id {
        out.label("Node ID", node)?;
    }
    if self.machine.machine.name.is_host() || self.machine.health.node_id.is_some() {
        return Ok(());
    }
    match self.address {
        Some(address) => out.label(
            "Join it",
            format_args!(
                "on the host, `docker swarm join-token --quiet worker`; on the machine, `docker swarm join --token <token> --advertise-addr <its address> {address}:2377`"
            ),
        ),
        None => out.label(
            "Join it",
            "set docker.swarm_address in the daemon's configuration first",
        ),
    }
});

#[cfg(test)]
mod tests;
