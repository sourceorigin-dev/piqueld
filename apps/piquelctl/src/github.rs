//! `github`: the GitHub App piqueld reads repositories and receives pushes
//! through. GitHub creates the app in a browser, so it is connected on the
//! dashboard's Settings page.
use crate::error::Result;
use crate::output::{Console, reports::report};
use clap::Subcommand;
use piqueld_client::{
    Client,
    github::{GithubApp, GithubStatus},
    observability::Timestamp,
};
use serde::Serialize;

/// `piquelctl github` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum GithubCommand {
    /// Show the connected GitHub App, and where to install it on
    /// repositories.
    ///
    /// Connect one on the dashboard's Settings page, where GitHub creates it.
    /// Needs `system:read`.
    Show,
    /// Disconnect the GitHub App, deleting its credentials.
    ///
    /// piqueld stops reading private repositories through it, and stops
    /// receiving its pushes. The app stays on GitHub: delete it on its
    /// settings page there. Needs `settings:manage`.
    Disconnect {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

impl GithubCommand {
    /// Runs a GitHub command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Show => console.emit(&client.github().await?),
            Self::Disconnect { yes } => {
                let status = client.github().await?;
                console
                    .confirm(
                        *yes,
                        "Disconnect the GitHub App? piqueld stops reading private repositories through it and receiving its pushes.",
                    )
                    .await?;
                client.disconnect_github_app().await?;
                console.emit(&DisconnectReport {
                    disconnected: status.app.as_ref(),
                })
            }
        }
    }
}

report!(GithubStatus, self, out, {
    let Some(app) = &self.app else {
        return out
            .line("No GitHub App is connected; connect one on the dashboard's Settings page.");
    };
    out.label(
        "GitHub App",
        format_args!("{} ({}), ID {}", app.name, app.slug, app.id),
    )?;
    out.label(
        "Owner",
        format_args!(
            "{} ({})",
            app.owner,
            if app.organization {
                "organization"
            } else {
                "account"
            }
        ),
    )?;
    out.label(
        "Pushes",
        if app.webhook {
            "reported to the webhook hostname"
        } else {
            "not reported; the daemon had no webhook hostname when it was created"
        },
    )?;
    out.label("Connected", Timestamp(app.connected_at_ms))?;
    out.label("Install", app.install_url())?;
    out.label("Settings", app.settings_url())
});

/// The disconnected app; JSON is the app, or `null` when none was connected.
#[derive(Serialize)]
struct DisconnectReport<'a> {
    /// The app that was connected.
    disconnected: Option<&'a GithubApp>,
}
report!(DisconnectReport<'_>, self, out, {
    match self.disconnected {
        Some(app) => out.line(format_args!(
            "Disconnected GitHub App {}. Delete it on GitHub: {}",
            app.slug,
            app.settings_url()
        )),
        None => out.line("Disconnected the GitHub App."),
    }
});
