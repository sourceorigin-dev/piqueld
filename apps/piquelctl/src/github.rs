//! `github`: the GitHub App piqueld reads repositories and receives pushes
//! through. GitHub creates the app in a browser, which `connect` sends to
//! GitHub through a page on a loopback port, where GitHub sends it back.
use crate::error::{CliError, ErrorKind, Result};
use crate::output::{Console, reports::report};
use axum::{
    Router,
    extract::{Query, State},
    response::Html,
    routing::get,
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    github::{GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubLogin, GithubStatus},
    observability::Timestamp,
};
use serde::{Deserialize, Serialize};
use std::{net::Ipv4Addr, num::NonZeroU16, sync::Arc};
use tokio::sync::{Notify, oneshot};

/// `piquelctl github` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum GithubCommand {
    /// Show the connected GitHub App, and where to install it on
    /// repositories.
    ///
    /// Needs `system:read`.
    Show,
    /// Create a GitHub App for piqueld on GitHub, and connect it.
    ///
    /// GitHub creates the app in a browser on this machine: piquelctl opens a
    /// page on a `127.0.0.1` port that continues to GitHub, and GitHub sends
    /// the browser back there once the app exists. Then install the app on
    /// repositories at the address it prints. Run it where a browser can
    /// open `127.0.0.1`; elsewhere, connect on the dashboard's Settings page.
    /// Needs `settings:manage`.
    Connect {
        /// The organization to create the app in, such as `example`. By
        /// default, the account signed in to GitHub in the browser owns it.
        #[arg(long, value_parser = |value: &str| GithubLogin::parse(value))]
        organization: Option<GithubLogin>,
        /// Print the page's address without opening a browser.
        #[arg(long)]
        no_open: bool,
    },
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
            Self::Connect {
                organization,
                no_open,
            } => {
                let code = Loopback::open()
                    .await?
                    .code(client, console, organization.clone(), !*no_open)
                    .await?;
                console.emit(&ConnectReport(client.connect_github_app(&code).await?))
            }
            Self::Disconnect { yes } => {
                console
                    .confirm(
                        *yes,
                        "Disconnect the GitHub App? piqueld stops reading private repositories through it and receiving its pushes.",
                    )
                    .await?;
                console.emit(&DisconnectReport(client.disconnect_github_app().await?))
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

    /// Starts creating the app `organization` owns, serves the page that
    /// continues to GitHub, opening it in a browser when `open`, and returns
    /// the code GitHub sends the browser back with.
    async fn code(
        self,
        client: &Client,
        console: &mut Console,
        organization: Option<GithubLogin>,
        open: bool,
    ) -> Result<GithubAppCode> {
        let start = GithubAppStart {
            organization,
            loopback_port: Some(self.port),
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

/// The disconnected app.
#[derive(Serialize)]
#[serde(transparent)]
struct DisconnectReport(GithubApp);
report!(DisconnectReport, self, out, {
    out.line(format_args!(
        "Disconnected GitHub App {}. Delete it on GitHub: {}",
        self.0.slug,
        self.0.settings_url()
    ))
});
