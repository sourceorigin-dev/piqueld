//! `github`: the GitHub App piqueld reads repositories and receives pushes
//! through. GitHub creates the app in a browser, which `connect` sends to
//! GitHub through a page on a loopback port, where GitHub sends it back, or,
//! with `--dashboard`, through the dashboard, which any browser can reach.
use crate::error::{CliError, ErrorKind, Result};
use crate::output::{Console, reports::report};
use axum::{
    Router,
    extract::{Query, State},
    response::Html,
    routing::get,
};
use clap::{Subcommand, ValueEnum};
use piqueld_client::{
    Client,
    github::{
        GithubApp, GithubAppCode, GithubAppForm, GithubAppMode, GithubAppStart, GithubCheck,
        GithubLogin, GithubPush, GithubStatus, GithubWebhookChange,
    },
    observability::Timestamp,
    system::SettingSource,
};
use piqueld_core::wait;
use serde::{Deserialize, Serialize};
use std::{net::Ipv4Addr, num::NonZeroU16, sync::Arc, time::Duration};
use tokio::sync::{Notify, oneshot};

/// How often `connect --dashboard` asks whether the app is connected.
const POLL: Duration = Duration::from_secs(3);

/// `piquelctl github` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum GithubCommand {
    /// Show the connected GitHub App, where to install it on repositories,
    /// and how far its push delivery got, with the next step.
    ///
    /// Needs `system:read`.
    Show,
    /// Check the connected GitHub App on GitHub: the accounts it is
    /// installed on, the URL its webhook delivers to, and GitHub's latest
    /// delivery.
    ///
    /// Needs `system:read`.
    Check,
    /// Create a GitHub App for piqueld on GitHub, and connect it.
    ///
    /// GitHub creates the app in a browser on this machine: piquelctl opens a
    /// page on a `127.0.0.1` port that continues to GitHub, and GitHub sends
    /// the browser back there once the app exists. Then install the app on
    /// repositories at the address it prints. Over SSH, or anywhere a
    /// browser can't open `127.0.0.1`, add `--dashboard`. Needs
    /// `settings:manage`.
    Connect {
        /// The organization to create the app in, such as `example`. By
        /// default, the account signed in to GitHub in the browser owns it.
        #[arg(long, value_parser = |value: &str| GithubLogin::parse(value))]
        organization: Option<GithubLogin>,
        /// What the app does: `repositories` reads them only, and
        /// applications deploy pushes by polling; `push` also reports each
        /// push to the webhook hostname, which piqueld must have. By
        /// default, `push` when piqueld has a webhook hostname.
        #[arg(long, value_enum)]
        mode: Option<Mode>,
        /// Finish in the dashboard, from a browser on any machine: print a
        /// link to its Settings page, without opening a browser here, then
        /// wait until the app is connected.
        #[arg(long)]
        dashboard: bool,
        /// Print the page's address without opening a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Turn the GitHub App's push delivery on or off.
    Webhook {
        /// What to do.
        #[command(subcommand)]
        command: WebhookCommand,
    },
    /// Delete the saved GitHub App credentials.
    ///
    /// A configured app stays in use. Otherwise piqueld stops receiving
    /// pushes and reading private repositories through the app. The app
    /// stays on GitHub. Needs `settings:manage`.
    Disconnect {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// `piquelctl github webhook` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum WebhookCommand {
    /// Turn push delivery on: point the app's webhook on GitHub at the
    /// webhook hostname, with a new secret.
    ///
    /// The app and its installations stay. Run it again after the webhook
    /// hostname changes. An app that gave repository access only still needs
    /// its webhook made Active, and subscribed to Push, in its settings on
    /// GitHub: the output links there. Needs `settings:manage`.
    Enable,
    /// Turn push delivery off: piqueld forgets the webhook's secret and
    /// refuses its deliveries.
    ///
    /// Applications that deploy on push with the webhook stop following
    /// pushes. Turn the webhook off in the app's settings on GitHub too.
    /// Needs `settings:manage`.
    Disable {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// What a new app does, as `connect --mode` takes it.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Mode {
    /// Repository access only.
    Repositories,
    /// Repository access and push delivery.
    Push,
}

impl From<Mode> for GithubAppMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Repositories => Self::Repositories,
            Mode::Push => Self::Push,
        }
    }
}

impl GithubCommand {
    /// Runs a GitHub command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Show => console.emit(&client.github().await?),
            Self::Check => {
                let status = client.github().await?;
                let Some(app) = status.app.clone() else {
                    return console.emit(&status);
                };
                let check = client
                    .check_github_app()
                    .await?
                    .for_status(&status)
                    .map_err(|message| CliError::new(ErrorKind::Unavailable, message))?;
                console.emit(&CheckReport { app, status, check })
            }
            Self::Connect {
                organization,
                mode,
                dashboard,
                no_open,
            } => {
                let start = GithubAppStart {
                    organization: organization.clone(),
                    mode: mode.map(GithubAppMode::from),
                    loopback_port: None,
                };
                let app = if *dashboard {
                    Self::through_dashboard(client, console, &start).await?
                } else {
                    let code = Loopback::open()
                        .await?
                        .code(client, console, start, !*no_open)
                        .await?;
                    client.connect_github_app(&code).await?
                };
                console.emit(&ConnectReport(app))
            }
            Self::Webhook {
                command: WebhookCommand::Enable,
            } => console.emit(&client.enable_github_webhook().await?),
            Self::Webhook {
                command: WebhookCommand::Disable { yes },
            } => {
                console
                    .confirm(
                        *yes,
                        "Turn off the GitHub App's push delivery? piqueld refuses its deliveries, and applications that deploy on push with the webhook stop following pushes.",
                    )
                    .await?;
                console.emit(&DisableReport(client.disable_github_webhook().await?))
            }
            Self::Disconnect { yes } => {
                console
                    .confirm(
                        *yes,
                        "Delete the saved GitHub App credentials? Without a configured app, piqueld stops reading private repositories and receiving pushes through this app. An app set in the configuration file stays active.",
                    )
                    .await?;
                console.emit(&DisconnectReport(client.disconnect_github_app().await?))
            }
        }
    }

    /// Hands connecting over to the dashboard: prints the link to its
    /// Settings page with `start`'s choices, then waits until an app is
    /// connected and returns it. Starting a flow with `start` first has the
    /// daemon refuse what it would refuse the dashboard.
    async fn through_dashboard(
        client: &Client,
        console: &mut Console,
        start: &GithubAppStart,
    ) -> Result<GithubApp> {
        client.start_github_app(start).await?;
        let mode = start.mode.map_or("", |mode| match mode {
            GithubAppMode::Repositories => "&mode=repositories",
            GithubAppMode::Push => "&mode=push",
        });
        let organization = start
            .organization
            .as_ref()
            .map_or(String::new(), |login| format!("&organization={login}"));
        let url = format!(
            "{}/dashboard/settings?tab=connections&github=connect{mode}{organization}",
            client.addresses().await?.public_url
        );
        console.prompt_lines(&[
            format!("Continue in a browser on any machine: {url}"),
            "Select Create GitHub App there, then again on GitHub. piquelctl waits until the app is connected; if you stop it, `piquelctl github show` says whether it was."
                .into(),
        ])?;
        let _waiting = crate::support::Waiting::start();
        loop {
            wait::pause(POLL).await;
            match client.github().await {
                Ok(GithubStatus { app: Some(app), .. }) => return Ok(app),
                Ok(_) => {}
                Err(error) => crate::support::Waiting::failed(CliError::from(error).code_name()),
            }
        }
    }
}

/// The loopback listener a browser goes to GitHub from, and comes back to
/// with the code.
struct Loopback {
    /// Listens on `127.0.0.1`.
    listener: tokio::net::TcpListener,
    /// The port it listens on.
    port: NonZeroU16,
}

/// What the loopback page serves: the form posting the manifest to GitHub,
/// and where the code GitHub returns goes, once.
struct Page {
    /// The form, as a page that submits itself.
    form: String,
    /// The expected flow state from GitHub's form URL.
    state: String,
    /// Receives the code; taken by the first return with the expected state.
    returned: parking_lot::Mutex<Option<oneshot::Sender<GithubAppCode>>>,
}

/// The flow state carried in the GitHub form's query string.
#[derive(Deserialize)]
struct FlowState {
    /// The flow's random state.
    state: String,
}

/// The query GitHub sends the browser back with.
#[derive(Deserialize)]
struct Returned {
    /// The manifest code.
    code: String,
    /// The flow's state.
    state: String,
}

impl Loopback {
    /// Listens on a free port of `127.0.0.1`.
    async fn open() -> Result<Self> {
        let failed = |error: std::io::Error| {
            CliError::new(
                ErrorKind::General,
                format!("could not listen on 127.0.0.1 for GitHub's return: {error}"),
            )
        };
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let port = NonZeroU16::new(port)
            .ok_or_else(|| failed(std::io::Error::other("the system chose port 0")))?;
        Ok(Self { listener, port })
    }

    /// Starts creating the app `start` asks for, serves the page that
    /// continues to GitHub, opening it in a browser when `open`, and returns
    /// the code GitHub sends the browser back with.
    async fn code(
        self,
        client: &Client,
        console: &mut Console,
        start: GithubAppStart,
        open: bool,
    ) -> Result<GithubAppCode> {
        let start = GithubAppStart {
            loopback_port: Some(self.port),
            ..start
        };
        let form = client.start_github_app(&start).await?;
        let (sender, receiver) = oneshot::channel();
        let state = form
            .url
            .parse::<http::Uri>()
            .ok()
            .and_then(|uri| Query::<FlowState>::try_from_uri(&uri).ok())
            .map(|Query(flow)| flow.state)
            .ok_or_else(|| {
                CliError::new(
                    ErrorKind::General,
                    "the daemon returned a GitHub form URL without a flow state",
                )
            })?;
        let page = Arc::new(Page {
            form: Page::form(&form),
            state,
            returned: parking_lot::Mutex::new(Some(sender)),
        });
        let random_half = || {
            uuid::Uuid::new_v7(uuid::Timestamp::now(uuid::NoContext))
                .as_u64_pair()
                .1
        };
        let launch_path = format!("/{:016x}{:016x}", random_half(), random_half());
        let router = Router::new()
            .route(
                &launch_path,
                get(async |State(page): State<Arc<Page>>| Html(page.form.clone())),
            )
            .route(
                GithubAppStart::LOOPBACK_PATH,
                get(
                    async |State(page): State<Arc<Page>>, Query(returned): Query<Returned>| {
                        if returned.state != page.state {
                            return (http::StatusCode::BAD_REQUEST, Html(Page::IGNORED));
                        }
                        if let Some(sender) = page.returned.lock().take() {
                            drop(sender.send(GithubAppCode {
                                code: returned.code,
                                state: returned.state,
                            }));
                        }
                        (http::StatusCode::OK, Html(Page::RETURNED))
                    },
                ),
            )
            .with_state(page);
        let url = format!("http://127.0.0.1:{}{launch_path}", self.port);
        console.prompt_lines(&[
            format!("Continue in a browser on this machine: {url}"),
            "GitHub shows the app it is about to create; select Create GitHub App there.".into(),
        ])?;
        if open {
            crate::support::open_in_browser(&url)?;
        }
        let stop = Arc::new(Notify::new());
        let stopped = Arc::clone(&stop);
        let server = axum::serve(self.listener, router)
            .with_graceful_shutdown(async move { stopped.notified().await });
        let returned = crate::support::interactive(async {
            tokio::select! {
                code = receiver => code.ok(),
                _ = server => None,
            }
        })
        .await;
        stop.notify_one();
        returned.ok_or_else(|| {
            CliError::new(
                ErrorKind::General,
                "the page for GitHub's return stopped before GitHub returned",
            )
        })
    }
}

impl Page {
    /// What the browser shows once GitHub sent it back.
    const RETURNED: &str = "<!doctype html><meta charset=\"utf-8\"><title>piqueld</title><p>GitHub sent you back. Return to the terminal, where piquelctl connects the app.</p>";
    /// What the browser shows when a callback does not match the started flow.
    const IGNORED: &str = "<!doctype html><meta charset=\"utf-8\"><title>piqueld</title><p>This return does not match the running connect flow.</p>";

    /// A page that posts `form`'s manifest to GitHub as soon as it loads.
    fn form(form: &GithubAppForm) -> String {
        let escape = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        format!(
            "<!doctype html><meta charset=\"utf-8\"><title>piqueld</title>\
            <form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"manifest\" value=\"{}\">\
            <button>Continue to GitHub</button></form><script>document.forms[0].submit()</script>",
            escape(&form.url),
            escape(&form.manifest)
        )
    }
}

/// A newly connected app.
#[derive(Serialize)]
#[serde(transparent)]
struct ConnectReport(GithubApp);
report!(ConnectReport, self, out, {
    out.line(format_args!(
        "Connected GitHub App {} of {}.",
        self.0.slug, self.0.owner
    ))?;
    out.label("Install", self.0.install_url())?;
    out.line("Install it on the repositories piqueld may read at that address.")
});

report!(GithubStatus, self, out, {
    let Some(app) = &self.app else {
        return out.line(
            "No GitHub App is connected; connect one with `piquelctl github connect`, or on the dashboard's Settings page.",
        );
    };
    if app.name == app.slug {
        out.label("GitHub App", format_args!("{}, ID {}", app.slug, app.id))?;
    } else {
        out.label(
            "GitHub App",
            format_args!("{} ({}), ID {}", app.name, app.slug, app.id),
        )?;
    }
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
    let configured = self.source == SettingSource::Configured;
    match (configured, self.overrides_stored) {
        (false, _) => out.label("Connected", Timestamp(app.connected_at_ms))?,
        (true, false) => out.label("Source", "configuration file")?,
        (true, true) => out.label("Source", "configuration file, over a saved app")?,
    }
    if configured {
        out.label(
            "Links",
            "Run `piquelctl github check` to verify the app and see its links.",
        )?;
    } else {
        out.label("Install", app.install_url())?;
        out.label("Settings", app.settings_url())?;
    }
    let Some(push) = self.push() else {
        return Ok(());
    };
    out.label("Pushes", push.summary())?;
    if let GithubPush::Receiving(at_ms) = push {
        out.label("Last delivery", Timestamp(at_ms))?;
    }
    if let Some(url) = &self.webhook_url {
        out.label("Webhook URL", url)?;
    }
    if let Some(readiness) = self.webhook_readiness() {
        out.label("Webhook delivery", readiness)?;
    }
    let next = match (push, &self.webhook_url) {
        (GithubPush::Off, _) if configured => {
            "Set a webhook hostname if needed, configure its URL and secret on GitHub, then set `github.app.webhook_secret_file` and restart piqueld."
        }
        (GithubPush::NoHostname, _) if configured => {
            "Set a webhook hostname with `piquelctl addresses set-webhook`, and point the app's webhook at it in its settings on GitHub."
        }
        (GithubPush::Off, None) => {
            "To deploy pushes within seconds, set a webhook hostname with `piquelctl addresses set-webhook`, then run `piquelctl github webhook enable`."
        }
        (GithubPush::Off, Some(_)) => {
            "To deploy pushes within seconds, run `piquelctl github webhook enable`."
        }
        (GithubPush::NoHostname, _) => {
            "Set a webhook hostname with `piquelctl addresses set-webhook`, then run `piquelctl github webhook enable`; or run `piquelctl github webhook disable`."
        }
        (GithubPush::Waiting, _) => "Run `piquelctl github check` to see what GitHub reports.",
        (GithubPush::Receiving(_), _) => return Ok(()),
    };
    out.label("Next", next)
});

/// The connected app as piqueld and GitHub see it.
#[derive(Serialize)]
struct CheckReport {
    /// The connected app, also in `status`.
    #[serde(skip)]
    app: GithubApp,
    /// piqueld's side.
    status: GithubStatus,
    /// GitHub's side.
    check: GithubCheck,
}
report!(CheckReport, self, out, {
    let app = &self.app;
    let check = &self.check;
    let configured = self.status.source == SettingSource::Configured;
    if configured {
        out.label("Install", app.install_url())?;
        out.label("Settings", app.settings_url())?;
    }
    if configured && check.installations.is_empty() {
        out.label("Repository access", "not installed on any account")?;
    } else if check.installations.is_empty() {
        out.label(
            "Repository access",
            format_args!(
                "not installed on any account; install it at {}",
                app.install_url()
            ),
        )?;
    }
    for installation in &check.installations {
        out.label(
            "Repository access",
            format_args!(
                "{}: {}{}",
                installation.account,
                if installation.all_repositories {
                    "all repositories"
                } else {
                    "selected repositories"
                },
                if installation.suspended {
                    ", suspended"
                } else {
                    ""
                },
            ),
        )?;
    }
    let enable = match (configured, &self.status.webhook_url) {
        (true, Some(_)) => "update the webhook URL in the app's settings on GitHub",
        (true, None) => "set a webhook hostname and update the webhook URL on GitHub",
        (false, Some(_)) => "run `piquelctl github webhook enable`",
        (false, None) => {
            "set a webhook hostname with `piquelctl addresses set-webhook`, then run `piquelctl github webhook enable`"
        }
    };
    let webhook = match (&check.webhook_url, &self.status.webhook_url) {
        (current, expected) if configured && !app.webhook => {
            let url = current.as_deref().unwrap_or("no URL set on GitHub");
            let action = match expected {
                Some(_) if check.webhook_matches(&self.status) => String::new(),
                Some(url) => format!("set the webhook URL to {url} on GitHub, "),
                None => format!("{enable}, "),
            };
            format!(
                "{url}. Push delivery is off. To enable it, {action}set `github.app.webhook_secret_file` to the matching secret file and restart piqueld"
            )
        }
        (None, _) if !app.webhook => format!("off in piqueld: to turn push delivery on, {enable}"),
        (Some(url), _) if !app.webhook => format!(
            "{url}, but off in piqueld, which refuses its deliveries: if it is Active, clear it in the app's settings, or to turn push delivery on, {enable}"
        ),
        (None, Some(expected)) if configured => {
            format!("no URL set on GitHub. Set it to {expected} in the app's settings")
        }
        (None, _) => format!("no URL set on GitHub: {enable}"),
        (Some(url), _) if check.webhook_matches(&self.status) => {
            format!("{url}, which is piqueld's")
        }
        (Some(url), Some(expected)) => {
            format!("{url}, but piqueld receives at {expected}: {enable}")
        }
        (Some(url), None) => format!("{url}, but piqueld has no webhook hostname: {enable}"),
    };
    out.label("Webhook", webhook)?;
    if app.webhook {
        let unsubscribed: Vec<_> = check
            .installations
            .iter()
            .filter(|installation| !installation.push)
            .map(|installation| installation.account.as_str())
            .collect();
        if !unsubscribed.is_empty() {
            out.label(
                "Push events",
                format_args!(
                    "not sent to {}: select Push under Subscribe to events, and Active under Webhook, at {}",
                    unsubscribed.join(", "),
                    app.settings_url()
                ),
            )?;
        }
    }
    match &check.latest_delivery {
        Some(delivery) => out.label(
            "Latest delivery",
            format_args!(
                "{} at {}: {} {}{}{}",
                delivery.event,
                delivery.delivered_at,
                delivery.status_code,
                delivery.status,
                if delivery.succeeded() { "" } else { ". " },
                delivery.hint(self.status.source).unwrap_or_default()
            ),
        ),
        None => out.label("Latest delivery", "none listed by GitHub"),
    }
});

report!(GithubWebhookChange, self, out, {
    out.line(format_args!(
        "Pointed GitHub App {}'s webhook at piqueld's webhook URL, with a new secret.",
        self.app.slug
    ))?;
    if self.activate {
        out.line("Unless the webhook is already Active and subscribed to Push, turn both on in the app's settings, which GitHub's API can't: select Active under Webhook and Push under Subscribe to events, then Save changes.")?;
    }
    out.label("Settings", self.app.settings_url())?;
    out.line("Then run `piquelctl github check` to see GitHub's deliveries.")
});

/// The app whose push delivery was turned off.
#[derive(Serialize)]
#[serde(transparent)]
struct DisableReport(GithubApp);
report!(DisableReport, self, out, {
    out.line(format_args!(
        "Turned off push delivery of GitHub App {}: piqueld refuses its deliveries.",
        self.0.slug
    ))?;
    out.line(
        "Clear Active under Webhook in the app's settings on GitHub, so it stops sending them:",
    )?;
    out.label("Settings", self.0.settings_url())
});

/// The disconnected app.
#[derive(Serialize)]
#[serde(transparent)]
struct DisconnectReport(GithubApp);
report!(DisconnectReport, self, out, {
    out.line(format_args!(
        "Deleted the saved credentials for {}. App settings: {}",
        self.0.slug,
        self.0.settings_url()
    ))
});
