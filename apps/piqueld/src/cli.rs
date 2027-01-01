//! The daemon's command line. `///` on derived items is the help text
//! `piqueld --help` prints, which `just generate` also renders into the
//! manual page `man/piqueld.8`, so it follows `docs/dev/documentation.md`:
//! the first paragraph is the `-h` summary, later paragraphs only appear
//! with `--help`.

use crate::updater::{Job, Layout, Updater};
use anyhow::{Context, Result};
use std::{os::unix::fs::OpenOptionsExt, path::PathBuf};

/// Configuration read when `--config` is not supplied.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/piqueld/config.toml";

/// The environment variable that sets `--replace-damaged` of
/// `restore-compatible`, to `true` or `false`.
pub(crate) const REPLACE_DAMAGED: &str = "PIQUELD_REPLACE_DAMAGED";

/// Run the piqueld single-node Docker control plane.
///
/// piqueld deploys applications to the Docker Engine of the host it runs
/// on, as a single-node Swarm. From each application's manifest, it pulls or
/// builds the images, runs the services, routes HTTPS traffic to them, and
/// keeps them running. You manage it through its dashboard, the `piquelctl`
/// CLI, or its HTTP API.
///
/// Without a command, `piqueld` runs the daemon until it is stopped. It
/// always serves the API on a Unix socket. To serve the dashboard and
/// API over HTTP on loopback, set `server.listen_mode` to `localhost`.
/// For HTTPS on your tailnet, connect a tailnet node.
#[derive(Debug, clap::Parser)]
#[command(name = "piqueld", version = piqueld_core::version::NUMBER)]
pub struct Args {
    /// Runs the daemon when omitted.
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Read daemon configuration from this TOML file.
    ///
    /// Without this flag, `/etc/piqueld/config.toml` is read if it exists;
    /// otherwise built-in defaults are used.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Also append JSON logs to this file, created with mode `0600`.
    ///
    /// Standard output keeps its usual format, so tools can query the logs
    /// while a person watches the terminal.
    #[arg(long, value_name = "PATH")]
    pub log_file: Option<PathBuf>,
}

/// One-shot commands that exit instead of running the daemon.
#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Check the local service, `SELinux` labels and live dependencies.
    ///
    /// Run as root on the server. Host checks run even when the daemon
    /// cannot answer. The command exits nonzero if a check fails or the
    /// dashboard HTTPS probe reports a warning.
    Doctor {
        /// Install the bundled `SELinux` policy, relabel gateway and telemetry mounts and restart piqueld.
        #[arg(long, group = "repair")]
        fix: bool,
        /// Remove piqueld's `SELinux` policy, restore host labels and restart piqueld.
        #[arg(long, group = "repair")]
        remove: bool,
        /// Confirm the requested policy change without prompting.
        #[arg(long, requires = "repair")]
        yes: bool,
        /// Offer the policy during installation, before systemd starts the daemon.
        #[arg(long, hide = true, conflicts_with = "repair")]
        install: bool,
    },
    /// Check a configuration file's syntax, types, ranges, and combinations,
    /// then exit.
    ///
    /// Nothing on the host is touched: no state, sockets, Docker, or network.
    /// Credential files are only located, not read, so the check also runs
    /// where they are absent, such as a Nix build.
    CheckConfig {
        /// The TOML file to check.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
    },
    /// Print the pending Tailscale login URL for piqueld's dedicated node.
    ///
    /// Run on the host as the daemon user or root while startup waits for
    /// login. Open the link in your browser and keep it private.
    TailnetLoginUrl,
    /// Restore a backup of the data directory into an empty data directory,
    /// then exit.
    ///
    /// Run it as the daemon's user while the daemon is stopped. It first
    /// checks the backup: the database's integrity, that the database is the
    /// one the backup describes, and that `secrets.key` decrypts its secrets.
    /// It restores nothing if a check fails. The daemon updates the restored
    /// database when it next starts.
    Restore {
        /// The backup, such as `/var/lib/piqueld/backups/pre-<schema>-<time>`.
        #[arg(value_name = "BACKUP")]
        backup: PathBuf,
        /// Restore into this data directory instead of the configuration's
        /// `server.data_dir`. The configuration isn't read then.
        #[arg(long, value_name = "PATH")]
        data_dir: Option<PathBuf>,
        /// Only check the backup, in a temporary directory, and restore
        /// nothing.
        #[arg(long)]
        check: bool,
    },
    /// Restore the newest backup this piqueld can open, when a newer piqueld
    /// updated the database, then exit.
    ///
    /// Run it as the daemon's user while the daemon is stopped, such as before
    /// each start. It finishes an interrupted restore, if any, and does nothing
    /// when this piqueld can open the database, or there is none. Otherwise it
    /// stops this installation's ingress containers, moves the state into the
    /// data directory's `rolled-back-<time>`, and restores the newest backup in
    /// `backups/` this piqueld can open, after `piqueld restore`'s checks; it
    /// moves nothing when none fits or a check fails. To go back to an earlier
    /// piqueld build instead, see `piqueld update rollback`.
    RestoreCompatible {
        /// Restore this pre-migration backup, such as `pre-41-1796300897000`,
        /// instead, even when this piqueld can open the database. The state
        /// goes aside as above.
        #[arg(long, value_name = "NAME")]
        backup: Option<String>,
        /// With `--backup`, also replace a damaged database. piqueld may then be
        /// unable to check that the backup is from this installation, so make
        /// sure it is.
        #[arg(long, requires = "backup", env = REPLACE_DAMAGED)]
        replace_damaged: bool,
    },
    /// Print the newest database schema version this piqueld reads.
    #[command(hide = true)]
    SchemaVersion {
        /// Print the schema version of the data directory's database instead,
        /// or 0 without one. Run it as the daemon's user.
        #[arg(long)]
        database: bool,
    },
    /// Install a newer piqueld build on a host the install script set up, or
    /// with NixOS's managed updates, and restart the service on it; run it
    /// as root.
    ///
    /// Without --version, it installs the newest build of the channel the
    /// daemon follows. It checks the build's SHA-256 and that it accepts the
    /// configuration first, and goes back to the previous build if the
    /// daemon doesn't start on it. It keeps that build for `rollback`.
    #[command(args_conflicts_with_subcommands = true)]
    Update {
        /// What to do instead of installing a build.
        #[command(subcommand)]
        action: Option<UpdateAction>,
        /// Install this published version, such as 0.3.0 or
        /// 0.4.0-nightly.20261125T143012, instead.
        #[arg(long, value_name = "VERSION")]
        version: Option<String>,
        /// Read the release archive and its SHA256SUMS from this directory
        /// instead of downloading them, such as on a host without internet
        /// access.
        #[arg(long, value_name = "DIR")]
        from: Option<PathBuf>,
        /// Run the update or rollback the daemon asked for in this request
        /// file, as the `piqueld-update` service does.
        #[arg(long, value_name = "PATH", hide = true, conflicts_with_all = ["version", "from"])]
        request: Option<PathBuf>,
    },
    /// Print the directory whose `piqueld` and `piquelctl` NixOS's managed
    /// updates run, and on stderr why the current build doesn't run, if so:
    /// the current build's, or the module's package's before the first
    /// update, and while the current build rejects the configuration or is
    /// older than the package. The module's launcher runs it.
    #[command(hide = true)]
    ManagedBuild,
}

/// What `piqueld update` does other than install a build.
#[derive(Debug, clap::Subcommand)]
pub enum UpdateAction {
    /// Go back to the build the last update replaced, and restart the
    /// service on it.
    ///
    /// It refuses when a newer build updated the database and the previous
    /// one can't read it. It then names the backup to restore instead, with
    /// `restore`, if the previous build can read one.
    Rollback,
    /// Restore a pre-migration backup of the database, and restart the
    /// service on the build it goes with.
    ///
    /// That is the previous build when it can't read the current build's
    /// database and the backup is the newest it can read, else the current
    /// build. Every change since the backup is discarded: the state it
    /// replaces is kept in the data directory's `rolled-back-<time>`. It also
    /// replaces a damaged database.
    Restore {
        /// The backup, such as `pre-41-1796300897000`, from
        /// `piquelctl update status`.
        #[arg(value_name = "BACKUP")]
        backup: String,
        /// Start the current build on the backup, whichever build it goes
        /// with. Use it when the previous build is damaged and can't say which
        /// databases it reads.
        #[arg(long)]
        current: bool,
    },
}

impl Args {
    /// Runs `piqueld update`, reporting each step on stdout: the update or
    /// rollback `request` asks for, `action`, or else installs `version`,
    /// read from `from` when given, or the newest build of the daemon's
    /// channel. It takes the request first, so a failure after doesn't leave
    /// it for the path unit to start the updater again.
    ///
    /// # Errors
    /// When tracing can't start, or the update or rollback fails.
    pub async fn update(
        &self,
        action: Option<&UpdateAction>,
        version: Option<&str>,
        from: Option<&std::path::Path>,
        request: Option<&std::path::Path>,
    ) -> Result<()> {
        Self::report_to(
            std::io::stdout,
            std::io::IsTerminal::is_terminal(&std::io::stdout()),
        )?;
        let config = self.config_path();
        let request = request.map(Updater::take_request).transpose()?;
        let layout = Layout::detect();
        let running = layout.running_build();
        let updater = Updater::new(layout, config)?;
        let job = match (action, request) {
            (_, Some(request)) => return updater.requested(request).await,
            (Some(UpdateAction::Rollback), None) => Job::Rollback,
            (Some(UpdateAction::Restore { backup, current }), None) => Job::Restore {
                backup,
                build: current.then_some(&running),
            },
            (None, None) => Job::Update { version, from },
        };
        updater.run(job, None).await
    }

    /// Runs `piqueld managed-build`: the directory of the build NixOS's
    /// managed updates run, for the caller to print, logging on stderr why
    /// the current build doesn't run, if so.
    ///
    /// # Errors
    /// When tracing can't start, outside the managed mode, or when the
    /// launcher named no package.
    pub fn managed_build(&self) -> Result<PathBuf> {
        Self::report_to(std::io::stderr, false)?;
        let launch = Layout::detect().launched(&self.config_path())?;
        if let Some(skipped) = launch.skipped {
            log_error!(WARN, *skipped, "running the NixOS module's package instead");
        }
        Ok(launch.directory)
    }

    /// Reports a one-shot command's `tracing` events on `writer`, without
    /// times or targets, in colour when `ansi`.
    ///
    /// # Errors
    /// When tracing can't start.
    fn report_to<W>(writer: W, ansi: bool) -> Result<()>
    where
        W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
    {
        tracing_subscriber::fmt()
            .with_writer(writer)
            .without_time()
            .with_target(false)
            .with_ansi(ansi)
            .try_init()
            .map_err(|error| anyhow::anyhow!(error))
            .context("failed to initialize tracing")
    }

    /// The configuration file: `--config`, or [`DEFAULT_CONFIG_PATH`].
    fn config_path(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH))
    }

    /// Opens `--log-file` for appending, creating it private when missing.
    ///
    /// # Errors
    /// If the file cannot be opened or created.
    pub fn open_log_file(&self) -> Result<Option<std::fs::File>> {
        self.log_file
            .as_ref()
            .map(|path| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(path)
                    .with_context(|| format!("failed to open log file {}", path.display()))
            })
            .transpose()
    }
}
