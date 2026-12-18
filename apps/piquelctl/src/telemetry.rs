//! `telemetry`: the collector the daemon exports its own traces, metrics and
//! logs to.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{SettingSource, TelemetryExportRequest},
};
use std::path::PathBuf;

/// `piquelctl telemetry` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum TelemetryCommand {
    /// Show the collector in use, where it comes from, and whether headers
    /// are sent to it. Needs `system:read` or `settings:manage`.
    Status,
    /// Save the OTLP/gRPC collector and export to it at once, without a
    /// restart.
    ///
    /// piqueld sends the collector a test log record first, and saves
    /// nothing if it is refused. Headers, such as a collector token, are
    /// read from `--headers-file`, one `name: value` per line. Omit it to
    /// keep saved headers for the same endpoint. To change endpoints, replace
    /// saved headers or pass `--no-headers`. Refused while `[telemetry] endpoint` is set
    /// in the configuration file. Needs `settings:manage`.
    Set(SetArgs),
    /// Remove the saved collector and stop exporting to it at once.
    ///
    /// Works while `[telemetry] endpoint` is set in the configuration file,
    /// to delete a saved collector left behind. Needs `settings:manage`.
    Remove {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Send one test log record to the collector in use. Needs
    /// `settings:manage`.
    Test,
}

/// Arguments of `piquelctl telemetry set`.
#[derive(Debug, Args)]
pub(crate) struct SetArgs {
    /// The collector: `https://host[:port]`, `http://host[:port]` or
    /// `unix:///path`.
    #[arg(long, value_name = "URL")]
    endpoint: String,
    /// Read the headers sent with every export from this file, one
    /// `name: value` per line.
    #[arg(long, value_name = "PATH")]
    headers_file: Option<PathBuf>,
    /// Remove the saved headers.
    #[arg(long, conflicts_with = "headers_file")]
    no_headers: bool,
}

impl TelemetryCommand {
    /// Runs a telemetry command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.telemetry_export().await?),
            Self::Set(args) => {
                if client.telemetry_export().await?.source == SettingSource::Configured {
                    return Err(CliError::new(
                        ErrorKind::Conflict,
                        "the telemetry endpoint is set in the configuration file: change `[telemetry] endpoint` there",
                    ));
                }
                let headers = match (&args.headers_file, args.no_headers) {
                    (Some(file), _) => Some(
                        console
                            .read_credential("telemetry headers", Some(file.clone()))
                            .await?,
                    ),
                    (None, true) => Some(String::new()),
                    (None, false) => None,
                };
                let request = TelemetryExportRequest {
                    endpoint: args.endpoint.clone(),
                    headers,
                };
                console.emit(&client.put_telemetry_export(&request).await?)
            }
            Self::Remove { yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the saved telemetry collector? A collector set in the configuration file stays active.",
                    )
                    .await?;
                console.emit(&client.delete_telemetry_export().await?)
            }
            Self::Test => {
                console.emit(&client.test_telemetry_export().await?)?;
                console.info("The collector accepted a test log record")
            }
        }
    }
}
