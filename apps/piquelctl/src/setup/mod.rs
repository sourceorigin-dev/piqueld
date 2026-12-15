//! `piquelctl setup`: the first-account setup link, and the steps that
//! remain to reach a dashboard address, which piqueld derives and takes,
//! for a person or, over MCP, an agent.
mod mcp;

use crate::{
    cli::Cli,
    error::{CliError, ErrorKind, Result},
    output::{Console, HumanWriter, reports::report},
    support::{MAX_POLL_INTERVAL, Waiting},
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client, ClientError, Hostname,
    auth::{SetupLink, SetupLinkAccess},
    setup::{SetupAction, SetupGoal, SetupPlan, SetupStep},
    system::TailnetHostname,
};
use piqueld_core::api::{ApiErrorCode, CheckState};
use piqueld_core::wait;
use serde::Serialize;
use tokio::time::Instant;

/// Why nothing serves the setup link while `server.listen_mode` is `off`, and
/// how to serve it.
const LISTENER_OFF: &str = "piqueld serves no browser address yet: the dashboard is on localhost, and \
server.listen_mode is off. Set server.listen_mode = \"localhost\" in piqueld's configuration file \
(services.piqueld.settings.server.listen_mode on NixOS), or configure [tailscale] to serve it on your \
tailnet, restart piqueld, then run `piquelctl setup` again.";

/// `piquelctl setup` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SetupCommand {
    /// Show the steps that remain to reach a dashboard address, without
    /// taking any.
    ///
    /// Each step says whether it is ready, pending or blocked, and what to do
    /// next. Without an address, it shows the steps to the address piqueld
    /// is at now, so name the address to check a move. Run it on the daemon
    /// host as root or piqueld's user.
    Status {
        /// The address to reach.
        #[command(flatten)]
        goal: GoalArgs,
    },
    /// Take the steps that remain to reach a dashboard address, then print
    /// the setup link at that address.
    ///
    /// It picks up where an earlier run, onboarding or the configuration
    /// file left off. It waits, up to `--wait-timeout`, while a person
    /// approves a tailnet node at the URL it prints, or piqueld restarts. It
    /// stops with an error at a step only you or the configuration file can
    /// take, saying what to change. Without an address, it keeps the
    /// dashboard where it is, so name the address again to go on moving it.
    /// Run it on the daemon host as root or piqueld's user.
    Resume(SetupArgs),
    /// Serve first-run setup to an AI agent over MCP, on stdin and stdout.
    ///
    /// Register it as a local stdio server in the agent's client, such as
    /// `claude mcp add piqueld-setup -- sudo piquelctl setup mcp`. Its tools
    /// show and take the same steps as `status` and `resume`. The agent never
    /// sees approval links or the setup link: it asks you to approve a
    /// tailnet device and to create the first account's passkey yourself,
    /// with `piquelctl setup status` and `piquelctl setup`. It refuses to
    /// start, and its tools say setup is done, once the first account exists.
    /// Run it on the daemon host as root or piqueld's user.
    Mcp,
}

/// The dashboard address to reach, and how to follow the steps.
#[derive(Args, Debug)]
pub(crate) struct SetupArgs {
    /// The address to reach.
    #[command(flatten)]
    goal: GoalArgs,
    /// Also open the setup link in your default browser.
    #[arg(long)]
    open: bool,
    /// Take the steps piqueld can take, then stop instead of waiting for a
    /// person or a restart. Run `piquelctl setup resume` with the same
    /// address to go on.
    #[arg(long)]
    no_wait: bool,
}

/// The dashboard address setup works toward; at most one.
#[derive(Args, Debug)]
#[group(multiple = false)]
pub(crate) struct GoalArgs {
    /// The localhost listener, such as when the address chosen during setup
    /// never came up.
    ///
    /// It needs `server.listen_mode = "localhost"`, and can't be reached
    /// when the configuration file sets `auth.public_url` to another address.
    #[arg(long)]
    localhost: bool,
    /// piqueld's own tailnet node's HTTPS address, on a dedicated node named
    /// NODE, `piqueld` by default.
    ///
    /// NODE names a new node only: when piqueld already has a tailnet node,
    /// setup keeps it and its name. A person approves a new node on the
    /// tailnet at its login URL.
    #[arg(
        long,
        value_name = "NODE",
        num_args = 0..=1,
        default_missing_value = "piqueld",
        value_parser = Self::node
    )]
    tailscale: Option<TailnetHostname>,
    /// HOSTNAME on your tailnet, through the private gateway.
    ///
    /// It needs a DNS provider managing HOSTNAME's zone, and private traffic,
    /// whose apps node a person approves on the tailnet. Setup never turns
    /// public traffic on.
    #[arg(long, value_name = "HOSTNAME", value_parser = Hostname::parse_canonical)]
    domain: Option<Hostname>,
}

impl GoalArgs {
    /// Parses `--tailscale`'s node name, refusing a `setup` subcommand's
    /// name, which goes before the flag.
    fn node(value: &str) -> std::result::Result<TailnetHostname, String> {
        if value == "help" {
            return Err("for help, run `piquelctl setup --help`".to_owned());
        }
        if matches!(value, "status" | "resume" | "mcp") {
            return Err(format!(
                "`{value}` is a `setup` subcommand, not a node name; put it before the address"
            ));
        }
        TailnetHostname::parse(value).map_err(|error| error.to_string())
    }

    /// The goal named, if any.
    fn goal(&self) -> Option<SetupGoal> {
        if self.localhost {
            return Some(SetupGoal::Localhost);
        }
        if let Some(hostname) = &self.domain {
            return Some(SetupGoal::Domain {
                hostname: hostname.clone(),
            });
        }
        self.tailscale.clone().map(|hostname| SetupGoal::Tailscale {
            hostname: Some(hostname),
        })
    }
}

/// Setup is open: the first account doesn't exist yet.
#[derive(Serialize)]
#[serde(tag = "state", rename = "open")]
struct SetupOpen {
    /// The one-time link that opens setup in a browser.
    url: String,
    /// How a browser reaches it.
    access: SetupLinkAccess,
}

/// Setup is done: the first account exists.
#[derive(Serialize)]
#[serde(tag = "state", rename = "done")]
struct SetupDone {}

/// `setup resume --no-wait` stopped at a step that waits.
#[derive(Serialize)]
#[serde(tag = "state", rename = "waiting")]
struct SetupWaiting {
    /// The steps, the one it waits on included.
    plan: SetupPlan,
    /// The address the command named, which `setup resume` names again.
    #[serde(skip)]
    goal: Option<SetupGoal>,
}

report!(once SetupOpen, self, out, { out.line(&self.url) });
report!(SetupDone, self, out, {
    out.line(
        "Setup is done: the first account exists. Sign in to the dashboard with your passkey, or sign this CLI in with `piquelctl login`.",
    )
});
report!(SetupPlan, self, out, { render_plan(self, out) });
report!(SetupWaiting, self, out, {
    render_plan(&self.plan, out)?;
    out.line(format_args!(
        "Run `{}` to go on.",
        setup_command("resume", self.goal.as_ref())
    ))
});

/// Writes `plan`'s goal, the dashboard's address, and each step with what
/// to do next.
fn render_plan(plan: &SetupPlan, out: &mut HumanWriter<'_>) -> std::io::Result<()> {
    out.label("Goal", goal_label(plan.goal.as_ref()))?;
    out.label("Dashboard", &plan.url)?;
    if plan.restarting {
        out.line("piqueld is restarting.")?;
    }
    for step in &plan.steps {
        out.line(format_args!(
            "{:<9} {}: {}",
            step.state.as_str(),
            step.id.label(),
            step.message
        ))?;
        if let Some(next) = &step.next_step {
            out.value("          ")?;
            out.label("Next step", next)?;
        }
        if let Some(url) = &step.url {
            out.value("          ")?;
            out.label("Approve at", url)?;
        }
    }
    Ok(())
}

/// How the CLI names `goal`.
fn goal_label(goal: Option<&SetupGoal>) -> String {
    match goal {
        None => "the address the configuration file sets".to_owned(),
        Some(SetupGoal::Localhost) => "localhost".to_owned(),
        Some(SetupGoal::Tailscale { .. }) => "piqueld's tailnet node".to_owned(),
        Some(SetupGoal::Domain { hostname }) => format!("https://{hostname} on the tailnet"),
    }
}

/// The `piquelctl setup <subcommand>` command toward `goal`.
fn setup_command(subcommand: &str, goal: Option<&SetupGoal>) -> String {
    let flag = match goal {
        None => String::new(),
        Some(SetupGoal::Localhost) => " --localhost".to_owned(),
        Some(SetupGoal::Tailscale { hostname: None }) => " --tailscale".to_owned(),
        Some(SetupGoal::Tailscale {
            hostname: Some(hostname),
        }) => format!(" --tailscale {hostname}"),
        Some(SetupGoal::Domain { hostname }) => format!(" --domain {hostname}"),
    };
    format!("piquelctl setup {subcommand}{flag}")
}

/// Whether `error` says the first account exists.
fn completed(error: &CliError) -> bool {
    error.code_name() == ApiErrorCode::SetupCompleted.as_str()
}

/// Maps a refusal to anyone but the host operator to what to run.
fn operator_error(error: ClientError) -> CliError {
    match error {
        ClientError::Api { error, .. } if error.code == ApiErrorCode::AuthenticationRequired => {
            CliError::new(
                ErrorKind::Unauthorized,
                "setup needs root or piqueld's user: run it with `sudo`",
            )
        }
        error => error.into(),
    }
}

impl Cli {
    /// Runs `piquelctl setup`: shows or takes the steps to a dashboard
    /// address, or prints the setup link. Says setup is done once the first
    /// account exists.
    ///
    /// # Errors
    /// Refuses TCP connections, a step only the operator can take, waits
    /// past `--wait-timeout`, and the daemon's errors.
    pub(crate) async fn setup(
        &self,
        client: &Client,
        console: &mut Console,
        command: Option<&SetupCommand>,
        args: &SetupArgs,
    ) -> Result<()> {
        self.require_socket("setup")?;
        let result = match command {
            Some(SetupCommand::Status { goal }) => client
                .setup_plan(goal.goal())
                .await
                .map_err(operator_error)
                .and_then(|plan| console.emit(&plan)),
            Some(SetupCommand::Resume(resume)) => self.resume(client, console, resume).await,
            Some(SetupCommand::Mcp) => return Box::pin(self.setup_mcp(client)).await,
            None if args.goal.goal().is_some() => self.resume(client, console, args).await,
            None => match client.auth_setup_link().await {
                Ok(link) => Self::print_link(console, link, args.open),
                Err(error) => Err(error.into()),
            },
        };
        match result {
            Err(error) if completed(&error) => console.emit(&SetupDone {}),
            result => result,
        }
    }

    /// Takes the steps to `args`' goal, or the inferred one, through the
    /// daemon: each automatic step once, waiting while a step is pending,
    /// such as a person approving a node or piqueld restarting. Prints the
    /// setup link once only the first account remains, or, with
    /// `--no-wait`, the plan at the first pending step.
    ///
    /// # Errors
    /// The daemon's errors, or a conflict at a blocked step, carrying the
    /// plan.
    async fn resume(&self, client: &Client, console: &mut Console, args: &SetupArgs) -> Result<()> {
        let goal = args.goal.goal();
        let mut plan = client
            .setup_plan(goal.clone())
            .await
            .map_err(operator_error)?;
        let mut taken = Vec::new();
        let mut shown: Option<SetupStep> = None;
        while let Some(next) = plan.next().cloned() {
            if shown.as_ref() != Some(&next) {
                Self::show_step(console, &next, shown.as_ref())?;
                shown = Some(next.clone());
            }
            match plan.action() {
                SetupAction::Account => break,
                SetupAction::Advance { step } if !taken.contains(&step) => {
                    let advance = client.setup_advance(goal.clone()).await?;
                    taken.extend(advance.applied);
                    plan = advance.plan;
                    continue;
                }
                SetupAction::Blocked { .. } => return Err(Self::blocked(&next, &plan)),
                SetupAction::Advance { .. } if next.state == CheckState::Blocked => {
                    return Err(Self::blocked(&next, &plan));
                }
                SetupAction::Advance { .. } | SetupAction::Wait { .. } | SetupAction::Restart => {}
            }
            if args.no_wait {
                return console.emit(&SetupWaiting { plan, goal });
            }
            let _waiting = Waiting::start();
            plan = match Self::changed(client, goal.as_ref(), Some(&plan), None).await? {
                Some(changed) => changed,
                None => plan,
            };
        }
        Self::print_link(console, client.auth_setup_link().await?, args.open)
    }

    /// Shows `step`, the next one, and the page where a person approves it
    /// when it is new since `before`.
    fn show_step(
        console: &mut Console,
        step: &SetupStep,
        before: Option<&SetupStep>,
    ) -> Result<()> {
        console.info(format_args!("{}: {}", step.id.label(), step.message))?;
        match &step.url {
            Some(url) if before.and_then(|before| before.url.as_ref()) != Some(url) => console
                .warning(format_args!(
                    "a person must approve this on the tailnet: open {url}"
                )),
            _ => Ok(()),
        }
    }

    /// The plan toward `goal` once its next step or restart differs from
    /// `plan`'s, or once piqueld answers when there is no `plan`, polling
    /// through errors while piqueld restarts. `None` once `until` passes.
    ///
    /// # Errors
    /// Setup-completed.
    async fn changed(
        client: &Client,
        goal: Option<&SetupGoal>,
        plan: Option<&SetupPlan>,
        until: Option<Instant>,
    ) -> Result<Option<SetupPlan>> {
        loop {
            match client.setup_plan(goal.cloned()).await {
                Ok(next)
                    if plan.is_none_or(|plan| {
                        next.restarting != plan.restarting || next.next() != plan.next()
                    }) =>
                {
                    return Ok(Some(next));
                }
                Ok(_) => {}
                Err(error) => {
                    let error = CliError::from(error);
                    if completed(&error) {
                        return Err(error);
                    }
                    Waiting::failed(error.code_name());
                }
            }
            let pause = until.map_or(MAX_POLL_INTERVAL, |until| {
                until
                    .saturating_duration_since(Instant::now())
                    .min(MAX_POLL_INTERVAL)
            });
            if pause.is_zero() {
                return Ok(None);
            }
            wait::pause(pause).await;
        }
    }

    /// The conflict for `step`, which only the operator or the configuration
    /// file can take, carrying `plan` in its details.
    fn blocked(step: &SetupStep, plan: &SetupPlan) -> CliError {
        let next = step
            .next_step
            .as_deref()
            .map_or(String::new(), |next| format!(" {next}"));
        CliError::new(
            ErrorKind::Conflict,
            format!("{}: {}{next}", step.id.label(), step.message),
        )
        .with_details(serde_json::json!({ "plan": plan }))
    }

    /// Prints the setup `link`, warning when its address is pending, with
    /// the `ssh` command forwarding a localhost port, and opens it in a
    /// browser when `open` is set.
    ///
    /// # Errors
    /// A conflict naming what to configure when nothing serves the link.
    fn print_link(console: &mut Console, link: SetupLink, open: bool) -> Result<()> {
        match link.access {
            SetupLinkAccess::ListenerOff => {
                return Err(CliError::new(ErrorKind::Conflict, LISTENER_OFF));
            }
            SetupLinkAccess::Pending { listener } => console.warning(format_args!(
                "piqueld doesn't serve this address yet: its tailnet node or private gateway isn't running. {}",
                if listener.is_some() {
                    "If it never comes up, move the dashboard back with `sudo piquelctl setup --localhost`."
                } else {
                    "If it never comes up, set server.listen_mode = \"localhost\", restart piqueld, and move the dashboard back with `sudo piquelctl setup --localhost`."
                }
            ))?,
            SetupLinkAccess::Localhost { .. } | SetupLinkAccess::Origin => {}
        }
        let setup = SetupOpen {
            url: link.url,
            access: link.access,
        };
        console.emit(&setup)?;
        if let SetupLinkAccess::Localhost { port } = setup.access {
            console.info(format_args!(
                "To open it from another computer, forward its port first: ssh -L {port}:localhost:{port} <host>, with the host you reach this one at over SSH"
            ))?;
        }
        if open {
            crate::support::open_in_browser(&setup.url)?;
        }
        Ok(())
    }
}
