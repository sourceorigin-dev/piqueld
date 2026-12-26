//! Clap command-line surface. `///` on derived items is user-facing help text, so
//! internal notes use `//`. Flattened `Args` structs keep `//` because their doc
//! comments would become the `about` text of commands that flatten them.
//!
//! The help text is also published as `docs/user/reference/cli-commands.md`, so
//! it follows `docs/dev/documentation.md`: the first paragraph is the `-h`
//! summary, later paragraphs only appear with `--help`.
use clap::{Args, Parser, Subcommand};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Heading of the options every command accepts, which `--help` lists apart
/// from each command's own.
const GLOBAL: &str = "Global options";

/// Parses one of a fixed set of values, so clap lists them in `--help`.
/// `$values` yields the values, each written as its `as_str` form, and
/// `$help`, when given, describes each one. The parsed value is the one whose
/// `as_str` form was given.
///
/// ```text
/// one_of!(Preset::ALL)  →  `--preset <PRESET>  [possible values: read-only, …]`
/// ```
macro_rules! one_of {
    ($values:expr $(, $help:expr)?) => {{
        let values: Vec<_> = $values.into_iter().collect();
        clap::builder::TypedValueParser::try_map(
            clap::builder::PossibleValuesParser::new(values.iter().map(|&value| {
                let possible = clap::builder::PossibleValue::new(value.as_str());
                $(let possible = possible.help(($help)(value));)?
                possible
            })),
            move |chosen: String| {
                values
                    .iter()
                    .copied()
                    .find(|value| value.as_str() == chosen)
                    .ok_or("not one of the possible values")
            },
        )
    }};
}
pub(crate) use one_of;

/// Implements clap's `Args` for `$parsed`, a value built from the arguments
/// of `$flags`: `$parse`, a closure taking the parsed flags, returns it, or
/// the `clap::Error` that `piquelctl` reports as a usage error. It holds the
/// rules clap can't express, such as one argument's value ruling another out.
/// Flatten it like any `Args`.
///
/// ```text
/// parsed_args!(SyncSetting, SyncFlags, |flags: SyncFlags| flags.mode.with_interval(flags.interval).map(SyncSetting))
/// ```
macro_rules! parsed_args {
    ($parsed:ty, $flags:ty, $parse:expr) => {
        impl clap::FromArgMatches for $parsed {
            fn from_arg_matches(
                matches: &clap::ArgMatches,
            ) -> std::result::Result<Self, clap::Error> {
                let flags = <$flags as clap::FromArgMatches>::from_arg_matches(matches)?;
                ($parse)(flags)
            }

            fn update_from_arg_matches(
                &mut self,
                matches: &clap::ArgMatches,
            ) -> std::result::Result<(), clap::Error> {
                *self = Self::from_arg_matches(matches)?;
                Ok(())
            }
        }

        impl clap::Args for $parsed {
            fn group_id() -> Option<clap::Id> {
                <$flags as clap::Args>::group_id()
            }

            fn augment_args(command: clap::Command) -> clap::Command {
                <$flags as clap::Args>::augment_args(command)
            }

            fn augment_args_for_update(command: clap::Command) -> clap::Command {
                <$flags as clap::Args>::augment_args_for_update(command)
            }
        }
    };
}
pub(crate) use parsed_args;

/// Implements clap's `Args` for `$choice`, a type holding one of several
/// arguments: it declares the arguments of `$flags`, which must make clap
/// require exactly one of them, and `$choose`, a method of `$flags`, turns the
/// parsed flags into the choice. Flatten it like any `Args`.
///
/// ```text
/// choice_args!(NewSource, NewSourceFlags, NewSourceFlags::choice)
/// ```
macro_rules! choice_args {
    ($choice:ty, $flags:ty, $choose:path) => {
        crate::cli::parsed_args!($choice, $flags, |flags: $flags| {
            $choose(flags)
                .ok_or_else(|| clap::Error::new(clap::error::ErrorKind::MissingRequiredArgument))
        });
    };
}
pub(crate) use choice_args;

/// Operate a piqueld control plane.
///
/// `piquelctl` connects to the daemon's Unix socket, `/run/piqueld/piqueld.sock`,
/// unless `--socket`, `--url`, the `PIQUELD_SOCKET` or `PIQUELD_URL` variable,
/// or a connection profile names another endpoint. It authenticates with
/// `PIQUELD_TOKEN`, or with the login that `piquelctl login` saved. On the
/// daemon host, root and the daemon's user need no login.
#[derive(Debug, Parser)]
#[command(name = "piquelctl", version = piqueld_client::version::NUMBER)]
pub(crate) struct Cli {
    /// Where the effective endpoint and timeout came from, filled in by
    /// `Profiles::resolve` and shown in connection diagnostics.
    #[arg(skip)]
    pub(crate) connection_sources: crate::profiles::ConnectionSources,

    /// Connect with this profile from the profiles files.
    ///
    /// Defaults to `PIQUELD_PROFILE`, else to the profile named by the
    /// profiles file's top-level `default`, else to the profile named
    /// `default` if there is one.
    #[arg(long, global = true, value_name = "NAME", help_heading = GLOBAL)]
    pub(crate) profile: Option<String>,
    /// Read profiles only from this file.
    ///
    /// Defaults to `PIQUELD_PROFILES_FILE`. Without either, `piquelctl` reads
    /// `/etc/piqueld/profiles.toml`, then `~/.config/piqueld/profiles.toml`
    /// (in `$XDG_CONFIG_HOME` when it is set), whose profiles replace those of
    /// the same name.
    #[arg(long, global = true, value_name = "PATH", help_heading = GLOBAL)]
    pub(crate) profiles_file: Option<PathBuf>,

    /// Connect to the daemon's Unix socket at this path.
    ///
    /// It overrides `PIQUELD_SOCKET`, `PIQUELD_URL` and the profile's endpoint.
    /// Without any of them, `piquelctl` uses `/run/piqueld/piqueld.sock`.
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        conflicts_with = "url",
        help_heading = GLOBAL
    )]
    pub(crate) socket: Option<PathBuf>,

    /// The saved login to use, and whether plain HTTP may carry credentials.
    #[command(flatten)]
    pub(crate) auth: AuthArgs,

    /// Connect to the daemon over HTTP or HTTPS at this address.
    ///
    /// Give an origin without a path, query or credentials, such as
    /// `http://127.0.0.1:7845` or `https://piqueld.example.ts.net`. It
    /// overrides `PIQUELD_URL`, `PIQUELD_SOCKET` and the profile's endpoint.
    #[arg(
        long,
        global = true,
        value_name = "URL",
        value_parser = OriginParser,
        conflicts_with = "socket",
        help_heading = GLOBAL
    )]
    pub(crate) url: Option<String>,

    /// Give up on the command after this long, such as `500ms`, `30s`, `2m` or `1h`.
    ///
    /// A number without a unit is seconds. The limit also applies to each
    /// request. Confirmation prompts and waiting for an operation don't count
    /// towards it, and it doesn't limit the session of `app exec` and
    /// `preview exec`, or how long `login` waits for your approval.
    /// `PIQUELD_TIMEOUT` and a profile's `timeout` replace the default.
    #[arg(
        long,
        global = true,
        default_value = "30s",
        value_name = "DURATION",
        value_parser = parse_duration,
        help_heading = GLOBAL
    )]
    pub(crate) timeout: Duration,

    /// Stop waiting for an operation after this long, such as `5m` or `1h`.
    ///
    /// A number without a unit is seconds. Each wait, such as for a
    /// deployment, gets its own limit. Stopping to wait doesn't cancel the
    /// operation: the daemon goes on with it. `PIQUELD_WAIT_TIMEOUT`
    /// replaces the default.
    #[arg(
        long,
        global = true,
        default_value = "15m",
        value_name = "DURATION",
        value_parser = parse_duration,
        help_heading = GLOBAL
    )]
    pub(crate) wait_timeout: Duration,

    /// Print the result as JSON on standard output.
    ///
    /// Information, warnings and errors on standard error become one JSON
    /// object per line.
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) json: bool,

    /// Hide human-readable results, information and progress.
    ///
    /// JSON results, warnings, errors and prompts still appear, and so do
    /// secrets shown only once, such as a new token or invitation link.
    #[arg(long, short, global = true, help_heading = GLOBAL)]
    pub(crate) quiet: bool,
    /// Never prompt, even on a terminal.
    ///
    /// Commands that ask for confirmation then fail unless you pass `--yes`.
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) noninteractive: bool,

    /// Make a change to an application, environment or preview safe to run
    /// again: it is made only once.
    ///
    /// Run the same command with the same ID, such as after losing the
    /// connection, and the daemon returns the earlier result instead of
    /// making the change again, within 24 hours. Secret, notification,
    /// account, token and sign-in commands, and `preview prune`, ignore it,
    /// so rerunning one makes its change again. Use a new ID, of up to 128 letters, digits, `-`,
    /// `_`, `.` or `:`, for each command you mean to run. Defaults to
    /// `PIQUELD_REQUEST_ID`, else a new ID each time.
    #[arg(long, global = true, value_name = "ID", value_parser = parse_request_id, help_heading = GLOBAL)]
    pub(crate) request_id: Option<String>,

    /// The command to run.
    #[command(subcommand)]
    pub(crate) command: Command,
}

impl Cli {
    /// The daemon socket: `--socket`, or the daemon's default one.
    pub(crate) fn socket_path(&self) -> &Path {
        self.socket
            .as_deref()
            .unwrap_or(Path::new(crate::support::DEFAULT_SOCKET))
    }

    /// Where to connect: the URL when one is set, else the socket.
    pub(crate) fn endpoint(&self) -> Endpoint<'_> {
        match &self.url {
            Some(url) => Endpoint::Url(url),
            None => Endpoint::Socket(self.socket_path()),
        }
    }
}

/// Where `piquelctl` connects, from [`Cli::endpoint`].
#[derive(Clone, Copy)]
pub(crate) enum Endpoint<'a> {
    /// An HTTP or HTTPS origin.
    Url(&'a str),
    /// The daemon's Unix socket at this path.
    Socket(&'a Path),
}

impl Endpoint<'_> {
    /// Human description.
    ///
    /// ```text
    /// --url http://127.0.0.1:7845  →  TCP http://127.0.0.1:7845
    /// (no endpoint)                →  Unix socket /run/piqueld/piqueld.sock
    /// ```
    pub(crate) fn describe(self) -> String {
        match self {
            Self::Url(url) => format!("TCP {url}"),
            Self::Socket(path) => format!("Unix socket {}", path.to_string_lossy()),
        }
    }

    /// Key that scopes saved logins to one daemon.
    ///
    /// ```text
    /// --url https://ops.example/  →  https://ops.example
    /// --socket /tmp/p.sock        →  unix:/tmp/p.sock
    /// (neither)                   →  unix:/run/piqueld/piqueld.sock
    /// ```
    pub(crate) fn key(self) -> String {
        match self {
            Self::Url(url) => url.trim_end_matches('/').to_owned(),
            Self::Socket(path) => format!("unix:{}", path.to_string_lossy()),
        }
    }

    /// A client for it, without credentials or settings.
    ///
    /// # Errors
    /// Fails on a URL that isn't an HTTP origin, or a client that can't build.
    pub(crate) fn client(self) -> Result<piqueld_client::Client, piqueld_client::ClientError> {
        match self {
            Self::Url(url) => piqueld_client::Client::tcp(url),
            Self::Socket(path) => piqueld_client::Client::unix(path),
        }
    }
}

/// Global flags that choose the login and how far to trust the connection.
#[derive(Debug, Args)]
pub(crate) struct AuthArgs {
    /// Act as this saved login, by account ID, or by username ignoring case.
    ///
    /// Defaults to the login you saved last for this daemon. `PIQUELD_TOKEN`
    /// takes precedence over saved logins.
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) account: Option<String>,

    /// Allow sending credentials over plain HTTP to a remote daemon.
    ///
    /// Only use this for an HTTP proxy over a separately encrypted
    /// connection. `piquelctl` adds no encryption and doesn't check for it.
    /// HTTPS, loopback addresses and the Unix socket don't need it.
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub(crate) allow_insecure_http: bool,
}

/// The top-level `piquelctl` commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Sign in with a passkey through your browser, and save the login.
    ///
    /// `login` prints a link and a code. Open the link in any browser, even on
    /// another machine, and approve the code with your passkey. It waits until
    /// the code expires, at most 15 minutes, whatever `--timeout` says. It then
    /// saves the login for this daemon in `~/.config/piqueld/credentials.json`
    /// (in `$XDG_CONFIG_HOME` when it is set), or in the file
    /// `PIQUELD_CREDENTIALS_FILE` names.
    ///
    /// Grant options limit what the login may do; without them, it has all your
    /// account's access. Here `--app` takes application IDs, not names, which
    /// cannot be looked up before signing in.
    #[command(mut_arg("applications", |arg| arg.value_name("APPLICATION_ID")))]
    Login {
        /// The grants the login is limited to.
        #[command(flatten)]
        limit: crate::accounts::GrantArgs,
    },
    /// Sign out: revoke the current credential and delete its saved copy.
    ///
    /// With `PIQUELD_TOKEN` set, it revokes that token and leaves saved logins
    /// alone.
    Logout,
    /// Show who you are signed in as and what the current credential may do.
    Whoami,
    /// Manage accounts: list, edit and delete them, change their grants and passkeys, and create and revoke invitation and enrollment links.
    Account {
        /// The account operation to run.
        #[command(subcommand)]
        command: crate::accounts::AccountCommand,
    },
    /// Create, list and revoke your API tokens and sessions, or revoke an account's.
    Token {
        /// The token operation to run.
        #[command(subcommand)]
        command: crate::accounts::TokenCommand,
    },
    /// Create agents, the API tokens AI agents act with, change their access,
    /// pause, resume and revoke them, and read what they did.
    Agent {
        /// The agent operation to run.
        #[command(subcommand)]
        command: crate::agents::AgentCommand,
    },
    /// Read the audit trail of API requests, newest first.
    ///
    /// Each line is one request: when it was made, its outcome and status, what
    /// it did and to which application or environment, who made it with which
    /// credential, and from where. With `audit:read`, you see every account's
    /// requests. Without it, you see only your own account's, and an API token
    /// only its own.
    Audit(crate::accounts::AuditArgs),
    /// Print a one-time link that creates a new administrator account.
    ///
    /// Use it to regain access when no administrator can sign in. Run it on the
    /// daemon host as root or as the daemon's user, such as with `sudo`: the
    /// daemon serves it only over its Unix socket. The link works once within
    /// 24 hours and replaces any earlier one. Issuing it raises a security
    /// notification.
    RecoverAdmin,
    /// Print a one-time link that signs a browser in as the host operator.
    ///
    /// The browser gets full access for 12 hours. The link works once within 10
    /// minutes. Run it on the daemon host as root or as the daemon's user: the
    /// daemon serves it only over its Unix socket, to the host operator. It
    /// never sends `PIQUELD_TOKEN` or a saved login. Issuing it raises a
    /// security notification.
    SignInLink,
    /// Start setting up the installation: print the link that opens it in a
    /// browser, where you create the first account.
    ///
    /// Run it on the daemon host: the daemon serves the link only over its
    /// Unix socket. A `localhost` link comes with the `ssh` command that
    /// forwards its port. It says what to configure when nothing serves the
    /// link, and warns while the chosen address isn't served yet. Run it
    /// again after piqueld restarts or a setup session expires. Once the
    /// first account exists, it says setup is done. With `--localhost`,
    /// `--tailscale` or `--domain`, it first takes the steps to that address,
    /// as `piquelctl setup resume` does.
    #[command(args_conflicts_with_subcommands = true)]
    Setup {
        /// Show or resume the steps to a dashboard address.
        #[command(subcommand)]
        command: Option<crate::setup::SetupCommand>,
        /// The address to reach, and how to follow the steps.
        #[command(flatten)]
        args: crate::setup::SetupArgs,
    },
    /// List your connection profiles and their endpoints.
    ///
    /// It reads the profiles files without contacting a daemon, and ignores
    /// `--profile` and the endpoint options.
    Profiles,
    /// Print the completion script of a shell.
    ///
    /// Save it where your shell loads completions, such as
    /// `piquelctl completions bash > ~/.local/share/bash-completion/completions/piquelctl`.
    /// It contacts no daemon.
    Completions {
        /// The shell to complete in.
        shell: clap_complete::Shell,
    },
    /// Manage the daemon's encryption key for secrets.
    Secrets {
        /// The secrets key operation to run.
        #[command(subcommand)]
        action: crate::secrets::KeyAction,
    },
    /// Connect, check or disconnect the GitHub App piqueld reads
    /// repositories and receives pushes through, and turn its push delivery
    /// on or off.
    Github {
        /// The GitHub operation to run.
        #[command(subcommand)]
        command: crate::github::GithubCommand,
    },
    /// Manage notification destinations and their deliveries.
    Notification {
        /// The notification operation to run.
        #[command(subcommand)]
        command: crate::notifications::NotificationCommand,
    },
    /// Show whether the daemon responds, its version, and the health of its subsystems.
    Status,
    /// Show visible applications, active changes and unresolved problems (requires apps:read).
    Overview,
    /// Show the daemon process's resource usage, storage, retained history,
    /// and queues, measured at most every 5 seconds (requires system:read).
    Resources,
    /// Show and change the daemon's settings.
    ///
    /// Daemon settings, such as how long history is kept or how many
    /// previews may exist, change at once with `settings set`. The host's
    /// settings, such as its listeners, only change in the daemon's
    /// configuration file, with a restart. `settings` alone lists them all,
    /// or with `settings:manage` but not `system:read`, only the daemon
    /// settings.
    Settings {
        /// The settings operation to run; none lists them.
        #[command(subcommand)]
        command: Option<crate::settings::SettingsCommand>,
    },
    /// Check this CLI's connection and the installation's health.
    ///
    /// Shows the resolved endpoint and credential, then each daemon check as
    /// pass, warn, fail, or skip with a next step. Exits 6 when a check fails.
    Doctor,
    /// Check the daemon's DNS providers, and store their accounts.
    Dns {
        /// The DNS operation to run.
        #[command(subcommand)]
        command: crate::dns::DnsCommand,
    },
    /// Manage the Cloudflare Tunnel that carries public traffic. Changes need
    /// settings:manage.
    Tunnel {
        /// The tunnel operation to run.
        #[command(subcommand)]
        command: crate::tunnel::TunnelCommand,
    },
    /// Show where piqueld serves the dashboard, the MCP endpoint and GitHub
    /// webhooks, and set the public MCP and webhook hostnames.
    Addresses {
        /// The addresses operation to run.
        #[command(subcommand)]
        command: crate::addresses::AddressesCommand,
    },
    /// Connect piqueld to Tailscale, and show what each capability needs.
    ///
    /// The node serves the dashboard and API on
    /// `https://<hostname>.<tailnet>.ts.net`, only to your tailnet.
    Tailnet {
        /// The tailnet operation to run.
        #[command(subcommand)]
        command: crate::tailnet::TailnetCommand,
    },
    /// Set the collector the daemon exports its traces, metrics and logs to
    /// over OTLP.
    Telemetry {
        /// The telemetry operation to run.
        #[command(subcommand)]
        command: crate::telemetry::TelemetryCommand,
    },
    /// Let Git read private repositories over SSH with a key of piqueld's
    /// own, on hosts whose keys you trust.
    SshRepositories {
        /// The SSH hosts operation to run.
        #[command(subcommand)]
        command: crate::ssh_hosts::SshRepositoriesCommand,
    },
    /// Show and change the machines previews run on: the host and the other
    /// machines of its Swarm.
    ///
    /// Each machine has a priority, a state, a capacity for previews, and
    /// whether it alerts when it's unavailable. `machine` alone lists them.
    Machine {
        /// The machine operation to run; none lists them.
        #[command(subcommand)]
        command: Option<crate::machines::MachineCommand>,
    },
    /// Connect, check and disconnect the build machine images build on.
    Builder {
        /// The builder operation to run.
        #[command(subcommand)]
        command: crate::builder::BuilderCommand,
    },
    /// Check for, install and roll back piqueld updates.
    ///
    /// piqueld never updates on its own. Choose the channel with `piquelctl
    /// settings set updates.channel`.
    Update {
        /// The update operation to run.
        #[command(subcommand)]
        command: UpdateCommand,
    },
    /// Create, inspect, edit and deploy applications.
    App {
        /// The application operation to run.
        #[command(subcommand)]
        command: AppCommand,
    },
    /// Create, inspect, deploy and delete an application's environments.
    Env {
        /// The environment operation to run.
        #[command(subcommand)]
        command: crate::environments::EnvCommand,
    },
    /// Create, inspect, deploy and delete previews: disposable deployments of a branch.
    Preview {
        /// The preview operation to run.
        #[command(subcommand)]
        command: crate::previews::PreviewCommand,
    },
    /// List the volumes the daemon tracks, and attach or delete the detached
    /// volumes deleted environments leave.
    Volume {
        /// The volume operation to run.
        #[command(subcommand)]
        command: crate::volumes::VolumeCommand,
    },
    /// Inspect Git source builds and job runs, and read their output.
    #[command(alias = "builds")]
    Build(BuildArgs),
    /// Show an operation, waiting until it ends.
    ///
    /// Deployments, deletions and other long tasks run as operations, whose IDs
    /// commands print. Unless you pass `--no-wait`, it exits with code 5 if the
    /// operation failed.
    Operation(OperationArgs),
    /// Summarize deployment outcomes, retries, durations, and failure codes
    /// over a time window, for every readable application or one environment.
    Analytics(crate::analytics::AnalyticsArgs),
    /// Read one page of the event history, newest first.
    ///
    /// Events record what happened to applications, environments and the
    /// daemon, such as edits, deployments and failures. A deleted
    /// environment's events outlive it: find them with `--env` and its ID.
    #[command(alias = "events")]
    Event {
        /// Which application and environment's events to show.
        #[command(flatten)]
        scope: crate::commands::HistoryScope,
        /// Only show events of this kind, such as `operation_failed`.
        ///
        /// The dashboard's Events page lists the kinds recorded so far.
        #[arg(long)]
        kind: Option<String>,
        /// Only show failures: events that carry an error code.
        #[arg(long)]
        errors_only: bool,
        /// Which page of events to show.
        #[command(flatten)]
        page: crate::support::PageArgs,
    },
}

/// `piquelctl update` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum UpdateCommand {
    /// Show the release channel the daemon follows, and whether it has a
    /// newer build, as of the daemon's last check.
    ///
    /// While the daemon setting `updates.check` is on, the daemon checks every
    /// `updates.check_interval_minutes` minutes, an hour by default, and at
    /// once after an `updates` setting changes, such as with `piquelctl
    /// settings set updates.channel nightly`. Needs `system:read`.
    Status,
    /// Check the release channel for a newer build now.
    ///
    /// Exits 6 when the check couldn't read the channel's feed. Needs
    /// `system:operate`.
    Check,
    /// Install the channel's newer build on the daemon's host, then wait
    /// while piqueld restarts on it.
    ///
    /// Only where the install script set piqueld up, or with NixOS's managed
    /// updates; elsewhere, update it the way you installed it. If the daemon doesn't start on the build,
    /// the host goes back to the one it ran. Exits 6 when the update fails.
    /// Needs `system:operate`, and following it `system:read`.
    Apply,
    /// Return to the build the last update replaced, then wait while
    /// piqueld restarts on it.
    ///
    /// When the build you run updated the database, which the previous one
    /// can't read, it stops and names the backup to restore instead, with
    /// `piquelctl update restore`. Exits 6 when the rollback fails. Needs
    /// `system:operate`, and following it `system:read`.
    Rollback,
    /// Restore a pre-migration backup of the database, then wait while
    /// piqueld restarts on the build it goes with.
    ///
    /// `piquelctl update status` lists the backups. Every change since the
    /// backup is discarded; the state it replaces is kept in a
    /// `rolled-back-<time>` directory of the data directory. When the backup
    /// is the newest, which the build you run took, and the previous build is
    /// older, the previous build starts on it, as a rollback would. Exits 6
    /// when the restore fails. Needs `system:operate`, and following it
    /// `system:read`.
    Restore {
        /// The backup, such as `pre-41-1796300897000`.
        #[arg(value_name = "BACKUP")]
        backup: String,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// `piquelctl app` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AppCommand {
    /// Create an empty application.
    ///
    /// Add services, volumes and routes to it with the other `app` commands.
    /// Needs `apps:create`.
    Create(CreateArgs),
    /// Add, change and remove an application's services.
    Service {
        /// The service operation to run.
        #[command(subcommand)]
        command: crate::editing::ServiceCommand,
    },
    /// List, add and remove the read-only files services mount.
    File {
        /// The file operation to run.
        #[command(subcommand)]
        command: crate::editing::FileCommand,
    },
    /// Declare and remove named volumes.
    Volume {
        /// The volume operation to run.
        #[command(subcommand)]
        command: crate::editing::VolumeCommand,
    },
    /// Add, change and remove HTTPS routes and redirects.
    Route {
        /// The route operation to run.
        #[command(subcommand)]
        command: crate::editing::RouteCommand,
    },
    /// Add, reorder and remove the jobs that run before each rollout.
    Job {
        /// The job operation to run.
        #[command(subcommand)]
        command: crate::editing::JobCommand,
    },
    /// Let other applications reach this application's services privately.
    Export {
        /// The export operation to run.
        #[command(subcommand)]
        command: crate::editing::ExportCommand,
    },
    /// Reach the services other applications export, as `<service>.<application>`.
    Import {
        /// The import operation to run.
        #[command(subcommand)]
        command: crate::editing::ImportCommand,
    },
    /// Set and remove manifest variables, and their values per environment and for previews.
    Variable {
        /// The variable operation to run.
        #[command(subcommand)]
        command: crate::editing::VariableCommand,
    },
    /// Connect the application to a manifest in Git, and manage that connection.
    Repository {
        /// The repository operation to run.
        #[command(subcommand)]
        command: crate::editing::RepositoryCommand,
    },
    /// List applications with their environments and status.
    List,
    /// Show an application and its environments.
    Show {
        /// Application name or stable ID.
        name_or_id: String,
    },
    /// Show recent Docker logs of the application's only environment.
    ///
    /// With several environments, use `env logs`. Needs `logs:read`.
    Logs {
        /// Application name or stable ID.
        name_or_id: String,
        /// Which logs to show.
        #[command(flatten)]
        window: LogArgs,
    },
    /// Run a one-off command in a running task of a service.
    ///
    /// The command shares the task's image, environment, secrets, mounts and
    /// networks. Its output streams to your terminal, and `piquelctl` exits
    /// with its exit code. Stopping `piquelctl` early closes the stream, but the
    /// command may keep running. `--timeout` limits connecting, not the
    /// session. Needs `apps:exec`.
    Exec(crate::exec::ExecArgs<crate::exec::ApplicationTarget>),
    /// Declare the secrets piqueld generates for each environment.
    ///
    /// These commands edit `spec.secrets`. Changing or removing a declaration
    /// keeps values already generated; replace one with `env secret
    /// regenerate`.
    GeneratedSecret {
        /// The generated secret operation to run.
        #[command(subcommand)]
        command: crate::editing::GeneratedSecretCommand,
    },
    /// Manage the application's stored secrets and who may mount them.
    ///
    /// Values are write-only: no command prints them back.
    Secret {
        /// Application name or stable ID.
        application: String,
        /// The stored secret operation to run.
        #[command(subcommand)]
        action: crate::secrets::SecretAction,
    },
    /// Check a TOML manifest locally, without contacting a daemon.
    Validate {
        /// Manifest file: UTF-8 TOML of at most 2 MiB.
        #[arg(long, value_name = "PATH")]
        file: PathBuf,
    },
    /// Show what saving a TOML manifest would change, without saving it.
    ///
    /// It exits with code 3 when the plan is blocked.
    Plan(ManifestArgs),
    /// Save a TOML manifest, creating or replacing the application it names.
    ///
    /// With `--deploy`, it also deploys each declared environment not promoted
    /// from another (or the only environment when none is declared) and waits.
    ///
    /// Once confirmed, saving deletes the environments whose
    /// `[spec.environments.<name>]` block the file removes, with their secrets
    /// and history, detaching their volumes; this needs `apps:delete`. A file
    /// with no blocks left deletes none, and undeclared environments keep running.
    Apply(ApplyArgs),
    /// Delete an application with all its environments and previews.
    ///
    /// The environments' named volumes are kept; the previews' volumes are
    /// deleted. Needs `apps:delete`.
    Delete(DeleteArgs),
    /// Retry the latest operation of the application's only environment.
    ///
    /// It runs the operation again with its saved inputs, without fetching the
    /// manifest or resolving sources again. If the operation is still in
    /// progress, it waits for it instead. With several environments, use
    /// `env reconcile`. A stopped environment starts. Needs `apps:deploy`.
    Reconcile(TargetArgs),
    /// Stop the application's only environment.
    ///
    /// Its routes are withdrawn and its services scale to zero, until it is
    /// started, reconciled or deployed again. With several environments, use `env stop`.
    /// Needs `apps:deploy`.
    Stop(TargetArgs),
    /// Start the application's only environment again.
    ///
    /// Like `app reconcile`, it retries the latest operation with its saved
    /// inputs. With several environments, use `env start`. Needs
    /// `apps:deploy`.
    Start(TargetArgs),
    /// Deploy the application's only environment.
    ///
    /// It fetches the manifest again, from the environment's branch for a
    /// repository-backed application, and resolves images and Git sources
    /// again. With several environments, use `env deploy`. Needs `apps:deploy`.
    Deploy(DeployArgs),
    /// Rename an application.
    ///
    /// It fails while an operation of the application is running, and for
    /// repository-backed applications, whose manifests set their name. Update
    /// `metadata.name` in your manifest files afterwards.
    Rename(RenameArgs),
    /// Print the saved manifest as TOML.
    Manifest {
        /// Application name or stable ID.
        name_or_id: String,
    },
    /// List the application's releases, newest first.
    ///
    /// A release records what a deployment prepared: the manifest, and each
    /// service's image and where it came from.
    Releases {
        /// Application name or stable ID.
        name_or_id: String,
        /// Read the page after this cursor, which the previous page printed.
        #[arg(long)]
        cursor: Option<String>,
    },
}

/// Arguments of `piquelctl app create`.
#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    /// Name of the new application, unused by any other.
    pub(crate) name: String,
    /// Whether to also deploy, and whether to wait for the result.
    #[command(flatten)]
    pub(crate) deployment: DeploymentArgs,
    /// Skip the confirmation prompt.
    #[arg(long, short)]
    pub(crate) yes: bool,
}

/// Arguments of `piquelctl build`.
#[derive(Debug, Args)]
pub(crate) struct BuildArgs {
    /// The build operation to run.
    #[command(subcommand)]
    pub(crate) command: BuildCommand,
}

/// `piquelctl build` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum BuildCommand {
    /// List Git source builds and job runs, newest first.
    List {
        /// Which application and environment's builds to list.
        #[command(flatten)]
        scope: crate::commands::HistoryScope,
        /// Which page of builds to show.
        #[command(flatten)]
        page: crate::support::PageArgs,
    },
    /// Read the newest page of a build's output.
    ///
    /// To read older output, pass the `--before` offset it prints. Needs
    /// `logs:read`.
    Logs {
        /// Build ID, from `build list`.
        id: i64,
        /// Read the output before this byte offset, which the previous page printed.
        #[arg(long, value_name = "OFFSET")]
        before: Option<i64>,
    },
}

/// The manifest file of a plan or validation, with the expected generation and
/// the environment to render for.
#[derive(Debug, Args)]
pub(crate) struct ManifestArgs {
    /// Manifest file: UTF-8 TOML of at most 2 MiB.
    #[arg(long, value_name = "PATH")]
    pub(crate) file: PathBuf,
    /// Fail unless the application is at this generation; `0` requires that it
    /// doesn't exist.
    #[arg(long, value_name = "GENERATION")]
    pub(crate) expected_generation: Option<u64>,
    /// Render the manifest for this environment, and compare it with that
    /// environment's deployment.
    ///
    /// Defaults to the application's only environment. With several, the plan
    /// compares the manifest as written.
    #[arg(long = "env", value_name = "ENV")]
    pub(crate) environment: Option<String>,
}

/// Arguments of `piquelctl app apply`: the manifest to save, and how to deploy
/// it.
#[derive(Debug, Args)]
pub(crate) struct ApplyArgs {
    /// Whether to also deploy, and whether to wait for the result.
    #[command(flatten)]
    pub(crate) deployment: DeploymentArgs,
    /// Manifest file: UTF-8 TOML of at most 2 MiB.
    #[arg(long, value_name = "PATH")]
    pub(crate) file: PathBuf,
    /// Fail unless the application is at this generation; `0` requires that it
    /// doesn't exist.
    ///
    /// Defaults to the generation it inspects, or `0` when no application has
    /// the manifest's name.
    #[arg(long, value_name = "GENERATION")]
    pub(crate) expected_generation: Option<u64>,

    /// Skip the confirmation prompt, confirming the deletion of the
    /// environments whose block the manifest removes too.
    #[arg(long, short)]
    pub(crate) yes: bool,

    /// Replace whichever application has the manifest's name now, or create it.
    ///
    /// It skips the generation and identity checks, but still asks for
    /// confirmation.
    #[arg(long, conflicts_with = "expected_generation")]
    pub(crate) force: bool,
}

/// Whether a change also deploys, and whether to wait for the result.
#[derive(Debug, Args)]
pub(crate) struct DeploymentArgs {
    /// Also deploy the saved configuration: to each environment the manifest
    /// declares that isn't promoted from another or, when it declares none, to
    /// the application's only environment.
    #[arg(long)]
    pub(crate) deploy: bool,
    /// Return once the change is saved, or its deployments accepted, without
    /// waiting for them to end.
    #[arg(long)]
    pub(crate) no_wait: bool,
}

/// Arguments of `piquelctl app delete`.
#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    /// Application name or stable ID.
    pub(crate) name_or_id: String,
    /// Names of all the application's environments, comma-separated.
    ///
    /// Required when it has several, to confirm that you delete them all.
    #[arg(long, value_delimiter = ',', value_name = "NAMES")]
    pub(crate) environments: Vec<String>,
    /// How to confirm, check and wait for the deletion.
    #[command(flatten)]
    pub(crate) deletion: DeletionFlags,
}

/// How a deletion is confirmed, checked against the generation, and waited for.
#[derive(Debug, Args)]
pub(crate) struct DeletionFlags {
    /// Fail unless the application is at this generation.
    ///
    /// Defaults to the generation it inspects.
    #[arg(long, value_name = "GENERATION")]
    pub(crate) expected_generation: Option<u64>,

    /// Skip the confirmation prompt.
    #[arg(long, short)]
    pub(crate) yes: bool,

    /// Skip the generation check.
    ///
    /// It still asks for confirmation.
    #[arg(long, conflicts_with = "expected_generation")]
    pub(crate) force: bool,

    /// Return once the daemon accepts the deletion, without waiting for it to end.
    #[arg(long)]
    pub(crate) no_wait: bool,
}

/// Arguments of `piquelctl operation`: which operation to show, and whether to
/// wait for it.
#[derive(Debug, Args)]
pub(crate) struct OperationArgs {
    /// Operation ID.
    pub(crate) operation_id: String,

    /// Show the operation's current state instead of waiting for it to end.
    #[arg(long)]
    pub(crate) no_wait: bool,
}

/// Accepts an HTTP or HTTPS origin, such as `https://piqueld.example`, as
/// `--url`. Unlike clap's own errors, its error leaves the value out: a URL
/// may hold credentials.
#[derive(Clone)]
struct OriginParser;

impl clap::builder::TypedValueParser for OriginParser {
    type Value = String;

    fn parse_ref(
        &self,
        command: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<String, clap::Error> {
        let refuse = |problem: &dyn std::fmt::Display| {
            let arg = arg.map_or_else(|| "--url".to_owned(), ToString::to_string);
            let message = format!("invalid value for '{arg}': {problem}\n");
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, message).with_cmd(command)
        };
        let value = value.to_str().ok_or_else(|| refuse(&"it is not UTF-8"))?;
        piqueld_client::Client::check_origin(value).map_err(|error| refuse(&error))?;
        Ok(value.to_owned())
    }
}

/// Accepts a request ID the daemon accepts: 1 to 128 ASCII letters, digits,
/// `-`, `_`, `.` or `:`.
pub(crate) fn parse_request_id(value: &str) -> Result<String, String> {
    if piqueld_client::is_request_id(value) {
        Ok(value.to_owned())
    } else {
        Err("use 1 to 128 letters, digits, `-`, `_`, `.` or `:`".into())
    }
}

/// Parses a positive integer duration with an optional unit (`ms`, `s`, `m`, `h`,
/// `d`; bare numbers are seconds). Used for `--timeout`, `PIQUELD_TIMEOUT`,
/// profiles, and the `analytics` window.
///
/// ```text
/// "500ms" → 500ms    "30" → 30s    "2m" → 120s    "7d" → 604800s    "0s" / "1.5s" / "-1" → error
/// ```
pub(crate) fn parse_duration(value: &str) -> Result<Duration, String> {
    /// Converts a number of the unit, `None` when it overflows.
    type Unit = fn(u64) -> Option<Duration>;
    let units: [(&str, Unit); 5] = [
        ("ms", |number| Some(Duration::from_millis(number))),
        ("s", |number| Some(Duration::from_secs(number))),
        ("m", |number| Duration::from_secs(number).checked_mul(60)),
        ("h", |number| {
            Duration::from_secs(number).checked_mul(60 * 60)
        }),
        ("d", |number| {
            Duration::from_secs(number).checked_mul(24 * 60 * 60)
        }),
    ];
    let (number, unit) = units
        .into_iter()
        .find_map(|(suffix, unit)| value.strip_suffix(suffix).map(|number| (number, unit)))
        .unwrap_or((value, units[1].1));
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("expected an integer duration such as 500ms, 30s, 2m, or 7d".to_owned());
    }
    let duration = number
        .parse()
        .ok()
        .and_then(unit)
        .ok_or_else(|| "duration is too large".to_owned())?;
    if duration.is_zero() {
        return Err("duration must be greater than zero".to_owned());
    }
    Ok(duration)
}

/// The application revision a change is conditioned on: `--expected-generation`,
/// else the inspected `current` one; none with `--force`, which overrides it.
pub(crate) fn expected_generation(force: bool, expected: Option<u64>, current: u64) -> Option<u64> {
    (!force).then_some(expected.unwrap_or(current))
}

/// Arguments of `piquelctl app rename`.
#[derive(Debug, Args)]
pub(crate) struct RenameArgs {
    /// Application name or stable ID.
    pub(crate) name_or_id: String,
    /// New name of the application, unused by any other.
    pub(crate) new_name: String,
    /// How to check and confirm the edit.
    #[command(flatten)]
    pub(crate) edit: crate::editing::EditFlags,
}

/// Arguments of `piquelctl app deploy`: the application, and what to override
/// in this deployment.
#[derive(Debug, Args)]
pub(crate) struct DeployArgs {
    /// The application to deploy, and how to run the operation.
    #[command(flatten)]
    pub(crate) target: TargetArgs,
    /// What to override in this deployment.
    #[command(flatten)]
    pub(crate) overrides: DeployOverrides,
}

/// The overrides of one deployment: the manifest revision to read, and whether
/// to rebuild images.
#[derive(Debug, Args)]
pub(crate) struct DeployOverrides {
    /// Fetch the repository manifest from this branch, for this deployment only.
    ///
    /// The environment keeps following its own branch.
    #[arg(long, conflicts_with = "commit")]
    pub(crate) branch: Option<String>,
    /// Fetch the repository manifest at this full commit hash, for this
    /// deployment only.
    #[arg(long, value_name = "SHA")]
    pub(crate) commit: Option<String>,
    /// Build every service's image from Git again.
    ///
    /// Without it, a service whose commit and build settings an earlier
    /// build of the application already built reuses that build's image.
    /// A rebuild also pulls newer base images.
    #[arg(long)]
    pub(crate) rebuild: bool,
}

impl DeployOverrides {
    /// The one-time manifest revision, if overridden.
    pub(crate) fn revision(&self) -> Option<piqueld_client::ManifestRevision> {
        self.branch
            .clone()
            .map(piqueld_client::ManifestRevision::Branch)
            .or_else(|| {
                self.commit
                    .clone()
                    .map(piqueld_client::ManifestRevision::Commit)
            })
    }
}

/// An application to act on, and how to run the operation.
#[derive(Debug, Args)]
pub(crate) struct TargetArgs {
    /// Application name or stable ID.
    pub(crate) name_or_id: String,
    /// How to check, confirm and wait for the operation.
    #[command(flatten)]
    pub(crate) flags: OperationFlags,
}

/// How an operation is checked against the generation, confirmed and waited
/// for.
#[derive(Debug, Args)]
pub(crate) struct OperationFlags {
    /// Fail unless the application is at this generation.
    ///
    /// Without it, a deployment uses the generation it inspects, and a retry
    /// checks none.
    #[arg(long, value_name = "GENERATION")]
    pub(crate) expected_generation: Option<u64>,
    /// Skip the confirmation prompt.
    #[arg(long, short)]
    pub(crate) yes: bool,
    /// Return once the daemon accepts the operation, without waiting for it to end.
    #[arg(long)]
    pub(crate) no_wait: bool,
}

/// Which logs to show: the service, the amount, the time range, and whether to
/// follow.
#[derive(Debug, Args)]
pub(crate) struct LogArgs {
    /// Only show this service's output.
    ///
    /// Defaults to every service.
    #[arg(long)]
    pub(crate) service: Option<String>,
    /// Show at most this many of the most recent lines, from 1 to 1000, merged
    /// across services.
    #[arg(
        long,
        default_value_t = 200,
        value_parser = clap::value_parser!(u16).range(1..=1000)
    )]
    pub(crate) tail: u16,
    /// Only show output written within this many seconds, from 1 to 86400 (a day).
    #[arg(
        long,
        default_value_t = 3600,
        value_name = "SECONDS",
        value_parser = clap::value_parser!(u32).range(1..=86400)
    )]
    pub(crate) since_seconds: u32,
    /// Keep printing output as it is written, until interrupted. Tasks that
    /// start meanwhile, such as a deployment's, are followed too, and a
    /// daemon restart is followed through. With `--json`, each line is one
    /// JSON object.
    #[arg(long, short)]
    pub(crate) follow: bool,
}
