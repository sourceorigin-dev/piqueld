//! The addresses piqueld serves itself at: the dashboard's origin, the
//! public MCP hostname and the webhook hostname, and changing the last two
//! once set up.
use super::{PendingDashboardMove, PublicTraffic, SettingSource};
use crate::github::WEBHOOK_PATH;
use crate::manifest::Hostname;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The addresses piqueld serves itself at, and where each comes from. A
/// change applies when piqueld restarts.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Addresses {
    /// The dashboard's origin (`auth.public_url`).
    pub public_url: String,
    /// Where it comes from. The configuration file sets it directly, through
    /// `ingress.private.dashboard_hostname`, or through `[tailscale]`.
    pub public_url_source: SettingSource,
    /// The public hostname serving the MCP endpoint
    /// (`ingress.mcp_hostname`), which agents on the internet, such as
    /// claude.ai, connect to; none when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_hostname: Option<Hostname>,
    /// Where it comes from.
    pub mcp_hostname_source: SettingSource,
    /// The public hostname GitHub webhook deliveries arrive on
    /// (`ingress.webhook_hostname`), which serves nothing else; none when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_hostname: Option<Hostname>,
    /// Where it comes from; `default` from older daemons.
    #[serde(default)]
    pub webhook_hostname_source: SettingSource,
    /// How public traffic reaches piqueld now, which decides what forwards
    /// the MCP and webhook hostnames to it: the gateway, on ports 80 and 443
    /// or through the Cloudflare Tunnel, or, while it is `off`, only a
    /// reverse proxy of your own. `off` from older daemons.
    #[serde(default)]
    pub public_traffic: PublicTraffic,
    /// The dashboard move waiting for an administrator to sign in at the new
    /// address, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_move: Option<PendingDashboardMove>,
}

impl Addresses {
    /// Whether the configuration file sets the dashboard's address.
    #[must_use]
    pub const fn public_url_pinned(&self) -> bool {
        matches!(self.public_url_source, SettingSource::Configured)
    }

    /// Whether the configuration file sets the MCP hostname.
    #[must_use]
    pub const fn mcp_hostname_pinned(&self) -> bool {
        matches!(self.mcp_hostname_source, SettingSource::Configured)
    }

    /// Whether the configuration file sets the webhook hostname.
    #[must_use]
    pub const fn webhook_hostname_pinned(&self) -> bool {
        matches!(self.webhook_hostname_source, SettingSource::Configured)
    }

    /// The URL GitHub delivers pushes to, `https://<webhook hostname>/hooks/github`,
    /// when a webhook hostname is set.
    #[must_use]
    pub fn webhook_url(&self) -> Option<String> {
        self.webhook_hostname
            .as_ref()
            .map(|hostname| format!("https://{hostname}{WEBHOOK_PATH}"))
    }

    /// What delivers webhooks on the webhook hostname now, and what it
    /// needs, as [`PublicTraffic::webhook_delivery`] says; `None` without a
    /// webhook hostname.
    #[must_use]
    pub fn webhook_readiness(&self) -> Option<&'static str> {
        self.webhook_hostname.as_ref()?;
        Some(self.public_traffic.webhook_delivery())
    }
}

impl PublicTraffic {
    /// How webhooks arrive on the webhook hostname in this mode, and what
    /// that needs, as a sentence for the CLI and the dashboard. It doesn't
    /// say whether the tunnel is connected.
    #[must_use]
    pub const fn webhook_delivery(self) -> &'static str {
        match self {
            Self::Direct => {
                "The gateway serves it on ports 80 and 443: its DNS record must point at this server."
            }
            Self::Tunnel => {
                "It goes through the Cloudflare Tunnel: its DNS record must be a proxied CNAME record to the tunnel."
            }
            Self::Off => {
                "Public traffic is off, so the gateway doesn't serve it: only a reverse proxy of your own, forwarding /hooks/github to piqueld's webhook socket, delivers pushes."
            }
        }
    }
}

/// Sets the public hostname serving the MCP endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHostnameRequest {
    /// The hostname, such as `mcp.example.com`. Its DNS record must point at
    /// this server, and the gateway serve public routes.
    pub hostname: Hostname,
}

/// Sets the public hostname GitHub webhook deliveries arrive on.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookHostnameRequest {
    /// The hostname, such as `hooks.example.com`. Its DNS record must point
    /// at this server or its tunnel, or at a reverse proxy of your own.
    pub hostname: Hostname,
}

/// A change to the addresses: the addresses piqueld serves once it
/// restarts, whether it is restarting to apply them, and what a connected
/// GitHub App needs.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct AddressesChange {
    /// The addresses once the change applies.
    pub addresses: Addresses,
    /// Whether piqueld is restarting to apply them, or, for a check, would
    /// restart; `false` when nothing changed.
    pub restart: bool,
    /// Whether this only checked the change, saving nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// What the connected GitHub App needs on GitHub once the webhook
    /// hostname changes; `none` from older daemons.
    #[serde(default)]
    pub github_app: GithubAppFollowUp,
}

impl AddressesChange {
    /// What the change did, or what saving the checked one does, followed
    /// by [`Self::github_app_advice`], for the CLI and the dashboard.
    #[must_use]
    pub fn summary(&self) -> String {
        self.with_advice(match (self.restart, self.checked) {
            (true, true) => "The hostname is free to use. Saving it restarts piqueld.",
            (true, false) => "Saved. piqueld restarts to apply the change.",
            (false, _) => "Nothing changed.",
        })
    }

    /// [`Self::summary`] of a saved change once piqueld restarted with it.
    #[must_use]
    pub fn restarted_summary(&self) -> String {
        self.with_advice("Saved. piqueld restarted with the change.")
    }

    /// `result` followed by [`Self::github_app_advice`].
    fn with_advice(&self, result: &str) -> String {
        match self.github_app_advice() {
            Some(advice) => format!("{result} {advice}"),
            None => result.to_owned(),
        }
    }

    /// What to do on GitHub after this change, as a sentence for the CLI and
    /// the dashboard; `None` when nothing.
    #[must_use]
    pub fn github_app_advice(&self) -> Option<String> {
        let then = if self.checked {
            "Once saved and piqueld runs with it"
        } else {
            "Then, once piqueld runs with it"
        };
        match (self.github_app, self.addresses.webhook_url()) {
            (GithubAppFollowUp::None, _) => None,
            (GithubAppFollowUp::ConfiguredWebhook, Some(url)) => Some(format!(
                "{then}, set the webhook URL to {url} in the app's settings on GitHub. To receive pushes, select Active and subscribe to Push on GitHub. Set `github.app.webhook_secret_file` to a file containing the same secret and restart piqueld if the configuration changed."
            )),
            (GithubAppFollowUp::ConfiguredWebhook, None) => Some(format!(
                "{then}, clear Active under Webhook in the app's settings on GitHub. Remove `github.app.webhook_secret_file` from the configuration file and restart piqueld to stop accepting deliveries."
            )),
            (GithubAppFollowUp::UpdateWebhookUrl, Some(url)) => Some(format!(
                "{then}, point the connected GitHub App's webhook at {url}: select Update webhook on the GitHub card, or run `piquelctl github webhook enable`."
            )),
            (GithubAppFollowUp::UpdateWebhookUrl, None) => Some(format!(
                "{then}, turn off the connected GitHub App's push delivery, with Turn off push delivery on the GitHub card or `piquelctl github webhook disable`, then clear Active under Webhook in the app's settings on GitHub. Applications that deploy on push with the webhook stop following pushes."
            )),
            (GithubAppFollowUp::EnableWebhook, _) => Some(format!(
                "{then}, turn the connected GitHub App's push delivery on to receive its pushes: select Turn on push delivery on the GitHub card, or run `piquelctl github webhook enable`. It gives repository access only so far."
            )),
        }
    }
}

/// What the connected GitHub App needs after the webhook hostname changes.
/// Changing the hostname changes nothing on GitHub: turning the app's push
/// delivery on or off, through the GitHub API, is a separate step.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GithubAppFollowUp {
    /// Nothing to do on GitHub: no app is connected, the webhook hostname
    /// didn't change, or it was removed from an app created without one.
    #[default]
    None,
    /// The app reports pushes to the previous webhook URL: point it at the
    /// new one, or turn its push delivery off once the hostname is removed.
    UpdateWebhookUrl,
    /// The app gives repository access only: turn its push delivery on to
    /// receive its pushes on the new hostname.
    EnableWebhook,
    /// Manage the webhook in the configured app's settings on GitHub and
    /// its secret in the daemon's configuration file.
    ConfiguredWebhook,
}
