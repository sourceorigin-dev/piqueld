//! `piquelctl setup mcp`: first-run setup served to an AI agent over MCP on
//! stdin and stdout, through the daemon's Unix socket as the host operator.
//!
//! Its two tools read and advance the setup plan the daemon derives, so the
//! daemon enforces pins, restarts and the end of setup as it does for
//! `piquelctl setup resume`. Approval links and the setup link never reach
//! the agent: it hands those steps to the person at the host.
use super::{completed, operator_error, setup_command};
use crate::{
    cli::Cli,
    error::{CliError, ErrorKind, Result},
    support,
};
use piqueld_client::{
    Client,
    setup::{SetupAction, SetupGoal, SetupPlan, SetupStepId},
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt as _,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, JsonObject,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
        ToolAnnotations,
    },
    service::{MaybeSendFuture, RequestContext},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::Instant;

/// What agents read when they connect.
const INSTRUCTIONS: &str = "This server sets up a new piqueld installation from its host, before its first account exists. Call setup_plan to see the steps that remain to reach a dashboard address and what to do next, setup_advance to take a step piqueld takes itself, and follow `guidance` in each result. A person approves new tailnet devices and creates the first account's passkey: hand those steps to them, and never ask them for links or secrets. The server closes once the first account exists.";

/// The longest `wait_seconds` a `setup_plan` call may wait.
const MAX_WAIT: u64 = 300;

/// A tool of the setup MCP server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupTool {
    /// Reads the plan, optionally waiting for it to change.
    Plan,
    /// Takes the plan's next step when piqueld takes it itself.
    Advance,
}

impl SetupTool {
    /// Every tool, in the order `tools/list` lists them.
    const ALL: [Self; 2] = [Self::Plan, Self::Advance];

    /// The tool's name.
    const fn name(self) -> &'static str {
        match self {
            Self::Plan => "setup_plan",
            Self::Advance => "setup_advance",
        }
    }

    /// The tool named `name`.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// The definition agents see.
    fn definition(self) -> Tool {
        let goal = json!({
            "description": "The dashboard address to reach. Without one, piqueld keeps the dashboard where it is: name the address to move it, and name it again on every call.",
            "oneOf": [
                {
                    "type": "object",
                    "description": "piqueld's localhost listener.",
                    "properties": {"kind": {"const": "localhost"}},
                    "required": ["kind"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "description": "piqueld's own tailnet node's HTTPS address.",
                    "properties": {
                        "kind": {"const": "tailscale"},
                        "hostname": {"type": "string", "description": "The name a new node connects as, `piqueld` when none."}
                    },
                    "required": ["kind"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "description": "A hostname in a DNS provider's zone, served on the tailnet by the private gateway.",
                    "properties": {
                        "kind": {"const": "domain"},
                        "hostname": {"type": "string", "description": "The dashboard's hostname, such as `dashboard.example.com`."}
                    },
                    "required": ["kind", "hostname"],
                    "additionalProperties": false
                }
            ]
        });
        let mut properties = serde_json::Map::new();
        properties.insert("goal".into(), goal);
        let (description, annotations) = match self {
            Self::Plan => {
                properties.insert(
                    "wait_seconds".into(),
                    json!({
                        "type": "integer",
                        "minimum": 0,
                        "maximum": MAX_WAIT,
                        "description": "Wait up to this many seconds for the next step to change, such as while a person approves a device or piqueld restarts. 0, the default, answers at once."
                    }),
                );
                (
                    "Shows the steps that remain to reach a dashboard address, without taking any: each step's state and what to do next, the next action, and guidance for it.",
                    ToolAnnotations::new().read_only(true),
                )
            }
            Self::Advance => (
                "Takes the plan's next step when piqueld takes it itself: connecting a dedicated tailnet node, turning private routes on, or moving the dashboard, which restarts piqueld. Never turns public traffic on. Returns the step taken and the steps afterwards.",
                ToolAnnotations::new().read_only(false).destructive(false),
            ),
        };
        let mut schema = JsonObject::new();
        schema.insert("type".into(), "object".into());
        schema.insert("properties".into(), Value::Object(properties));
        schema.insert("additionalProperties".into(), false.into());
        let mut tool = Tool::new(self.name(), description, schema);
        tool.annotations = Some(annotations);
        tool
    }
}

/// A tool call's arguments.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    /// The address to reach.
    #[serde(default)]
    goal: Option<SetupGoal>,
    /// How long `setup_plan` waits for the plan to change.
    #[serde(default)]
    wait_seconds: Option<u64>,
}

/// What a tool call found.
#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Report {
    /// Setup is open: the plan and what to do next.
    Open {
        /// The step `setup_advance` took, if any.
        #[serde(skip_serializing_if = "Option::is_none")]
        applied: Option<SetupStepId>,
        /// What to do about the next step.
        action: SetupAction,
        /// What to do next, written for the agent.
        guidance: String,
        /// The steps, with approval links left out.
        plan: SetupPlan,
    },
    /// piqueld doesn't answer over its socket, as while it restarts.
    Unreachable {
        /// What to do next.
        guidance: String,
    },
    /// The first account exists, so setup is closed.
    Done {
        /// What to do next.
        guidance: &'static str,
    },
}

impl Report {
    /// What to tell an agent once setup is done.
    const DONE: &str = "Setup is done: the first account exists, and this local setup server is closed. To manage piqueld, the person creates an agent for you from their account, on the dashboard's Agents page or with `piquelctl agent create`.";

    /// The report of `plan` toward `goal`, after `applied`, with approval
    /// links left out.
    fn open(mut plan: SetupPlan, goal: Option<&SetupGoal>, applied: Option<SetupStepId>) -> Self {
        let action = plan.action();
        let approval = plan.next().is_some_and(|step| step.url.is_some());
        for step in &mut plan.steps {
            step.url = None;
        }
        let guidance = match action {
            SetupAction::Advance { step } => format!(
                "Call setup_advance with the same goal to take the {} step.",
                step.label()
            ),
            SetupAction::Wait { step } if approval => format!(
                "A person must approve the {} step on the tailnet. Ask them to run `sudo {}` on the daemon host, which prints the approval link, and to open it themselves; the link stays out of this conversation. Then call setup_plan with wait_seconds to follow it.",
                step.label(),
                setup_command("status", goal),
            ),
            SetupAction::Wait { step } => format!(
                "piqueld is working on the {} step. Call setup_plan with wait_seconds to follow it.",
                step.label()
            ),
            SetupAction::Restart => "piqueld is restarting to apply the new address. Call setup_plan with wait_seconds until it answers.".to_owned(),
            SetupAction::Blocked { step } => format!(
                "Only the person at the host can take the {} step: it changes what piqueld's configuration file or host sets, which outranks setup. Show them the step's next_step and let them decide; don't change it for them. Call setup_plan once they have.",
                step.label()
            ),
            SetupAction::Account => "Only the first account remains. Ask the person to run `sudo piquelctl setup` on the daemon host, open the link it prints in their browser, and register their passkey there. The link is a one-time secret: never ask them to share it here.".to_owned(),
        };
        Self::Open {
            applied,
            action,
            guidance,
            plan,
        }
    }

    /// The report for `error`: done once the first account exists,
    /// unreachable while piqueld doesn't answer, otherwise `None`.
    fn of_error(error: &CliError) -> Option<Self> {
        if completed(error) {
            return Some(Self::Done {
                guidance: Self::DONE,
            });
        }
        error.is_unavailable().then(|| Self::Unreachable {
            guidance: format!(
                "piqueld doesn't answer over its socket: {error}. If it is restarting, call setup_plan with wait_seconds until it answers; otherwise ask the person to check that piqueld runs."
            ),
        })
    }

    /// The tool result: structured, and an error for nothing it found.
    fn result(&self) -> CallToolResult {
        CallToolResult::structured(serde_json::to_value(self).unwrap_or_default())
    }
}

/// The setup MCP server: calls the daemon over its socket as the host
/// operator.
#[derive(Clone)]
struct Server {
    /// The daemon's client, over its Unix socket.
    client: Client,
}

impl Server {
    /// Runs `tool` with `arguments`: a report, or the daemon's refusal.
    async fn call(&self, tool: SetupTool, arguments: Arguments) -> CallToolResult {
        let goal = arguments.goal;
        let result = match tool {
            SetupTool::Plan => self.plan(goal.as_ref(), arguments.wait_seconds).await,
            SetupTool::Advance => self
                .client
                .setup_advance(goal.clone())
                .await
                .map_err(CliError::from)
                .map(|advance| Report::open(advance.plan, goal.as_ref(), advance.applied)),
        };
        match result {
            Ok(report) => report.result(),
            Err(error) => match Report::of_error(&error) {
                Some(report) => report.result(),
                None => CallToolResult::structured_error(
                    serde_json::to_value(error.body()).unwrap_or_default(),
                ),
            },
        }
    }

    /// The plan toward `goal`, after waiting up to `wait` seconds for its
    /// next step or restart to change.
    async fn plan(&self, goal: Option<&SetupGoal>, wait: Option<u64>) -> Result<Report> {
        let wait = Duration::from_secs(wait.unwrap_or_default().min(MAX_WAIT));
        let until = Instant::now()
            .checked_add(wait)
            .unwrap_or_else(Instant::now);
        let first = self.client.setup_plan(goal.cloned()).await;
        let plan = match first {
            Ok(plan) if wait.is_zero() => plan,
            Ok(plan) => Cli::changed(&self.client, goal, Some(&plan), Some(until))
                .await?
                .unwrap_or(plan),
            Err(error) => {
                let error = CliError::from(error);
                if wait.is_zero() || completed(&error) {
                    return Err(error);
                }
                match Cli::changed(&self.client, goal, None, Some(until)).await? {
                    Some(plan) => plan,
                    None => return Err(error),
                }
            }
        };
        Ok(Report::open(plan, goal, None))
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "piquelctl-setup",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = std::result::Result<ListToolsResult, ErrorData>> + MaybeSendFuture + '_
    {
        std::future::ready(Ok(ListToolsResult::with_all_items(
            SetupTool::ALL.map(SetupTool::definition).into(),
        )))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        SetupTool::named(name).map(SetupTool::definition)
    }

    /// Runs the tool. Arguments it can't read are a tool error, so the agent
    /// can correct them.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        let tool = SetupTool::named(&request.name).ok_or_else(|| {
            ErrorData::invalid_params(format!("unknown tool `{}`", request.name), None)
        })?;
        let arguments = request.arguments.unwrap_or_default();
        let result = match serde_json::from_value(Value::Object(arguments)) {
            Ok(arguments) => self.call(tool, arguments).await,
            Err(error) => CallToolResult::structured_error(json!({
                "code": "invalid_arguments",
                "message": error.to_string(),
            })),
        };
        Ok(result.into())
    }
}

impl Cli {
    /// Serves first-run setup over MCP on stdin and stdout until the client
    /// closes them, as operator time, which `--timeout` doesn't count.
    ///
    /// # Errors
    /// Refuses TCP connections, anyone but the host operator, and an
    /// installation whose first account exists.
    pub(super) async fn setup_mcp(&self, client: &Client) -> Result<()> {
        if let Err(error) = client.setup_plan(None).await.map_err(operator_error) {
            return Err(if completed(&error) {
                CliError::new(ErrorKind::Conflict, Report::DONE)
            } else {
                error
            });
        }
        let server = Server {
            client: client.clone(),
        };
        support::interactive(async {
            let running = Box::pin(server.serve((tokio::io::stdin(), tokio::io::stdout())))
                .await
                .map_err(|error| {
                    CliError::new(ErrorKind::General, format!("MCP setup failed: {error}"))
                })?;
            running.waiting().await.map(drop).map_err(|error| {
                CliError::new(ErrorKind::General, format!("MCP server stopped: {error}"))
            })
        })
        .await
    }
}
