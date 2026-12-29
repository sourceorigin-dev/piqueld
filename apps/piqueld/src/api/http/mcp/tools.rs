//! The tools agents may call, each one API operation, resolved against the
//! `OpenAPI` document when the router is built.
use super::super::{
    access::{Access, history},
    extract::IDEMPOTENCY_KEY,
};
use http::Method;
use piqueld_core::ErrorChain as _;
use piqueld_core::access::{AppPermission, GlobalPermission, Grants, Permission};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Declares [`McpTool`] from its table: each tool's variant, its name, the
/// `operationId` of the API operation it calls, and what it does, written
/// for agents.
macro_rules! mcp_tools {
    ($($variant:ident = $name:literal => $operation:literal: $description:literal;)+) => {
        /// A tool agents may call over MCP: one API operation, called as the
        /// agent.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(in crate::api::http) enum McpTool {
            $(#[doc = $description] $variant,)+
        }

        impl McpTool {
            /// Every tool, in the order `tools/list` lists them.
            const ALL: &[Self] = &[$(Self::$variant),+];

            /// The tool's name, e.g. `deploy_environment`.
            pub(in crate::api::http) const fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }

            /// The `operationId` of the API operation it calls.
            const fn operation(self) -> &'static str {
                match self { $(Self::$variant => $operation),+ }
            }

            /// What it does, written for agents.
            const fn description(self) -> &'static str {
                match self { $(Self::$variant => $description),+ }
            }
        }
    };
}

mcp_tools! {
    GetOverview = "get_overview" => "getOverview":
        "Counts visible applications, environments, previews and healthy versus desired replicas. This is a snapshot. For ongoing alerts, suggest piqueld Notifications (Slack, Discord or JSON webhooks). Check missing and stale observations before interpreting totals. Healthy tasks can exceed the desired count during a rollout. Check `problems` for failed deployments even if runtime health recovered. A long-running change is still pending. Follow its `operation_id` with `get_operation_timeline`.";
    GetSystemStatus = "get_system_status" => "systemStatus":
        "Gets daemon and API versions and system status. Any agent can see the public MCP URL and the dashboard's tailnet address when configured. Agents never receive the tailnet login link.";
    GetEffectiveGrants = "get_effective_grants" => "authMe":
        "Gets your identity and effective grants by application. previews:deploy allows creating and redeploying previews and reading their logs. previews:delete allows removing them. Deploying or promoting to regular environments requires apps:deploy, as does reconciling, starting or stopping any environment, even if you can plan a promotion.";
    ListApplications = "list_applications" => "listApplications":
        "Lists applications you can read and their environments. Follow `next_cursor` with `cursor` and use `list_previews` for previews. For an empty result, check the name filter and cursor, then call `get_effective_grants` to check `apps:read`. Report only what is visible. Check installation readiness separately with `get_system_checks` if you have `system:read`. With `apps:create`, offer `plan_application` for a new application without saving or deploying it.";
    GetApplication = "get_application" => "getApplication":
        "Gets the saved manifest, generation, environments and previews. Omits `drift` when the environments match the manifest's declarations.";
    ListPreviews = "list_previews" => "listPreviews":
        "Pass the application ID as `id`. Read each `preview.id` and report branch sync, runtime health and latest operation separately.";
    GetPreview = "get_preview" => "getPreview":
        "Gets one preview by ID, with its branch and latest operation.";
    GetEnvironment = "get_environment" => "getEnvironment":
        "Gets an environment's source, sync setting and last synced branch head. Check `get_environment_detail` for deployment progress.";
    GetEnvironmentStatus = "get_environment_status" => "environmentStatus":
        "Gets aggregate runtime health and when it was observed. A healthy release can still have a refresh pending.";
    GetEnvironmentDetail = "get_environment_detail" => "getEnvironmentDetail":
        "Gets observed replica counts by service, route URLs and readiness, the target release and the latest operation. Check deployment state separately from runtime health and branch sync.";
    ListDeployments = "list_deployments" => "listDeployments":
        "Lists an environment's deployments, newest first.";
    GetDeployment = "get_deployment" => "getDeployment":
        "Gets a deployment's release and outcome by environment ID and deployment operation ID. Verify `current_target` and `release`, then check fresh health with `get_environment_detail`. An older release can be healthy.";
    ListDeploymentAttempts = "list_deployment_attempts" => "listDeploymentAttempts":
        "Lists retained attempt outcomes newest first. Pass the environment id as id and the deployment ID as deployment. Follow `next_cursor` with cursor. For the current attempt's steps use `get_operation_timeline`.";
    ListBuilds = "list_builds" => "listBuilds":
        "Lists source builds and job runs newest first. Filter by `application_id` or `environment_id` and pass `next_cursor` as cursor for older records. For a specific attempt prefer the timeline step's `build_id` over matching by service or job.";
    GetBuildLogs = "get_build_logs" => "buildLogs":
        "Gets the newest page of captured source build or job output by build id. Filter stream by stdout or stderr. Pass `previous_offset` as before for older output. Check expired and truncated before interpreting missing output. For running services use `get_environment_logs`.";
    ListReleases = "list_releases" => "listReleases":
        "Lists an application's releases: what each deployment ran, down to the images, which promotion reuses.";
    GetOperation = "get_operation" => "getOperation":
        "Poll each operation by ID until `succeeded`, `failed`, `cancelled` or `superseded`. For superseded deployments, verify the live release with `get_environment_detail`. Cleanup removes delete operations. On `not_found` for a deletion, confirm the `environment_id` is absent from the parent's `environments` or `previews` in `get_application`.";
    GetOperationTimeline = "get_operation_timeline" => "getOperationTimeline":
        "Gets the current attempt's timeline. Check running steps for `wait_reason`, `last_progress_at_ms`, `deadline_at_ms` and `retry_at_ms` (Unix milliseconds). The operation's retry time is on the timeline. A forecast has not started. `slow` compares elapsed time with the historical median `expected_ms`. It does not imply a timeout. Pass a build or job step's `build_id` as id to `get_build_logs` for that exact run.";
    ListEvents = "list_events" => "listEvents":
        "Lists structured events, such as deployment steps and errors, filtered by application, environment, operation or kind.";
    GetDiagnostic = "get_diagnostic" => "getDiagnostic":
        "Gets a recorded diagnostic by the ID a server error reported in `details.diagnostic_id`.";
    GetEnvironmentLogs = "get_environment_logs" => "environmentLogs":
        "Gets the recent container output of an environment or preview: at most `tail` lines (1000 at most) from the last `since_seconds`.";
    PlanApplication = "plan_application" => "planApplication":
        r#"Validates without saving. A new application requires apps:create. For an existing application, check apps:write on that application. For a new name, try `{"body":{"expected_generation":0,"manifest":{"api_version":"piqueld.dev/v1alpha1","kind":"Application","metadata":{"name":"hello"},"spec":{"services":[{"name":"web","source":{"type":"image","image":"nginx:alpine"}}]}}}}`. For updates, include the inspected `expected_application_id` and `expected_generation` in `body`."#;
    ApplyApplication = "apply_application" => "applyApplication":
        "Saves the same `body` as `plan_application`. With `apps:delete`, confirming removals can delete environments even without a deployment. Set `deploy` to true to deploy as well. A save can start zero or more operations. Follow every `operation_ids[]` and `deletions[].operation_id` with `get_operation`. The top-level `operation_id` covers only the first deployment. On a generation conflict, inspect and plan again. Never force automatically.";
    DeployEnvironment = "deploy_environment" => "deployEnvironment":
        "Rolls out a tracking environment again, resolving sources and replacing running services as needed. Confirm the target and `apps:deploy`, then pass the inspected `expected_generation` alongside `id`. Use a fresh key for new work.";
    PlanPromotion = "plan_promotion" => "planPromotion":
        "Only promoted environments can accept a promotion. For an earlier release, set `body.release` to its ID. Review image availability, changes, new volumes, secrets and blockers. Without `apps:deploy` on the target application, recommend only.";
    PromoteEnvironment = "promote_environment" => "promoteEnvironment":
        "Replaces a promoted environment's release and can run deployment jobs. Confirm the target and `apps:deploy`. Repeat the planned `body.release` or `body.deployment` with `body.expected_generation`. Omitting both selects the current source deployment. Compare `release_id` with the plan and verify the requested release is live.";
    ReconcileEnvironment = "reconcile_environment" => "reconcileEnvironment":
        "Retries the latest operation with saved inputs. Returns work in progress unchanged unless a deletion has a recorded error, which it retries. Can start a stopped environment. Confirm the intended action and `apps:deploy` first.";
    StopEnvironment = "stop_environment" => "stopEnvironment":
        "Takes an environment offline by scaling services to zero. Keeps configuration, volumes and secrets.";
    StartEnvironment = "start_environment" => "startEnvironment":
        "Runs a stopped environment's services again. Public routes can start serving traffic.";
    CreatePreview = "create_preview" => "createPreview":
        "Creates a preview and runs code from a branch of the application's manifest repository, or returns the existing preview of that branch.";
    DeployPreview = "deploy_preview" => "deployPreview":
        "Replaces running preview services with code from the latest commit of the branch.";
    DeletePreview = "delete_preview" => "deletePreview":
        "Deletes a preview with its services, secrets and volumes. Data in those volumes is lost.";
    GetSystemChecks = "get_system_checks" => "systemChecks":
        "Checks installation readiness. Can contact the public URL and GitHub. Reports each host check and optional feature, such as ingress, the tailnet node or backups, with what was found and the next step. You can't change settings: tell the person which step to take, in the dashboard's Settings or with `piquelctl`.";
    GetTailscale = "get_tailscale" => "tailscale":
        "Gets how ready each Tailscale capability is: the dashboard node, the apps node for private routes, Tailscale Services and tailnet-bound tokens, with the next step. Login URLs are left out: the person approves devices themselves.";
    GetAddresses = "get_addresses" => "addresses":
        "Gets the addresses piqueld serves itself at: the dashboard's and the public MCP hostname, each with whether the configuration file sets it.";
    GetGithub = "get_github" => "github":
        "Gets the connected GitHub App: its owner, whether piqueld accepts its pushes, the webhook URL GitHub must deliver to, and when piqueld last accepted a signed delivery. You can't change it: tell the person which step to take, in the dashboard's Settings or with `piquelctl github`.";
    CheckGithubApp = "check_github_app" => "checkGithubApp":
        "Asks GitHub, as the connected app, which accounts it is installed on and whether they receive push events, the URL its webhook delivers to, and its latest delivery with the status it was answered with.";
}

/// Where a tool argument goes in the API request, read from an `OpenAPI`
/// parameter's `in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Location {
    /// Into the path template's `{name}`.
    Path,
    /// Into the query string.
    Query,
    /// Into the request's `Idempotency-Key` header.
    Header,
}

/// One parameter of an operation.
#[derive(Debug)]
struct Parameter {
    /// The parameter's name, which is the tool argument's.
    name: String,
    /// Where it goes.
    location: Location,
}

/// A tool resolved against the `OpenAPI` document: the request it makes and
/// the definition `tools/list` shows.
#[derive(Debug)]
pub(super) struct Resolved {
    /// The tool.
    pub(super) tool: McpTool,
    /// The operation's method.
    pub(super) method: Method,
    /// The operation's path template, e.g. `/api/v1/environments/{id}/deploy`.
    path: String,
    /// Its supported request parameters.
    parameters: Vec<Parameter>,
    /// Whether it takes a JSON request body, the `body` argument.
    body: bool,
    /// Who may call the operation, from its `x-piqueld-access`.
    access: Access,
    /// The definition agents see.
    pub(super) definition: Tool,
}

/// Why a tool call's arguments make no request.
#[derive(Debug, thiserror::Error)]
pub(super) enum ArgumentError {
    /// A required path parameter is missing.
    #[error("missing argument `{0}`")]
    Missing(String),
    /// An argument names no parameter of the tool.
    #[error("unknown argument `{0}`")]
    Unknown(String),
    /// A path or query argument is an object, or a path argument a list.
    #[error("argument `{0}` must be a string, number or boolean")]
    NotScalar(String),
    /// The request key does not match the API's request ID format.
    #[error(
        "`idempotency_key` must contain 1–128 ASCII letters, digits, hyphens, underscores, dots or colons"
    )]
    KeyFormat,
}

/// The API request a tool call makes.
pub(super) struct Call {
    /// Path and query string, percent-encoded.
    pub(super) uri: String,
    /// The JSON body, when the call passed one.
    pub(super) body: Option<Value>,
    /// The caller's key for replaying an accepted mutation.
    pub(super) idempotency_key: Option<String>,
}

impl Resolved {
    /// Whether a caller with `grants` could ever be allowed to call it:
    /// `tools/list` shows only those.
    pub(super) fn offered_to(&self, grants: &Grants) -> bool {
        match (self.access, self.tool) {
            (
                Access::Authenticated,
                McpTool::GetAddresses
                | McpTool::GetTailscale
                | McpTool::GetGithub
                | McpTool::CheckGithubApp,
            ) => grants
                .require_global_or_read(GlobalPermission::SettingsManage)
                .is_ok(),
            (Access::Authenticated, McpTool::ListEvents | McpTool::GetDiagnostic) => {
                history(grants).is_ok()
            }
            (Access::Authenticated, McpTool::PlanApplication | McpTool::ApplyApplication) => {
                grants.has_global(GlobalPermission::AppsCreate)
                    || !grants.app_scope(AppPermission::Write).is_empty()
            }
            (Access::Public | Access::Authenticated, _) => true,
            (Access::Setup, _) => false,
            (Access::Granted(Permission::App(permission)), _) => {
                !grants.app_scope(permission).is_empty()
                    || permission
                        .on_previews()
                        .is_some_and(|preview| !grants.app_scope(preview).is_empty())
            }
            (Access::Granted(permission), _) => grants.require(permission).is_ok(),
        }
    }

    /// Maps `arguments` to the operation's path, query, optional
    /// idempotency key and JSON body.
    ///
    /// # Errors
    /// Returns an [`ArgumentError`] for missing, unknown or malformed
    /// arguments.
    pub(super) fn call(&self, mut arguments: JsonObject) -> Result<Call, ArgumentError> {
        let body = self.body.then(|| arguments.remove("body")).flatten();
        let mut uri = String::new();
        for segment in self.path.trim_start_matches('/').split('/') {
            let text = match segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                Some(name) => {
                    let value = arguments
                        .remove(name)
                        .ok_or_else(|| ArgumentError::Missing(name.to_owned()))?;
                    Self::scalar(name, value)?
                }
                None => segment.to_owned(),
            };
            let encoded: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
            uri.push('/');
            uri.push_str(&encoded.replace('+', "%20"));
        }
        let mut idempotency_key = None;
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for Parameter { name, location } in &self.parameters {
            let values = match (location, arguments.remove(name)) {
                (_, None | Some(Value::Null)) => continue,
                (Location::Header, Some(Value::String(key)))
                    if piqueld_core::is_request_id(&key) =>
                {
                    idempotency_key = Some(key);
                    continue;
                }
                (Location::Header, _) => return Err(ArgumentError::KeyFormat),
                (_, Some(Value::Array(values))) => values,
                (_, Some(value)) => vec![value],
            };
            for value in values {
                query.append_pair(name, &Self::scalar(name, value)?);
            }
        }
        if let Some(name) = arguments.keys().next() {
            return Err(ArgumentError::Unknown(name.clone()));
        }
        let query = query.finish();
        if !query.is_empty() {
            uri.push('?');
            uri.push_str(&query);
        }
        Ok(Call {
            uri,
            body,
            idempotency_key,
        })
    }

    /// `value` of argument `name` as request text.
    fn scalar(name: &str, value: Value) -> Result<String, ArgumentError> {
        match value {
            Value::String(text) => Ok(text),
            Value::Number(number) => Ok(number.to_string()),
            Value::Bool(flag) => Ok(flag.to_string()),
            Value::Null | Value::Array(_) | Value::Object(_) => {
                Err(ArgumentError::NotScalar(name.to_owned()))
            }
        }
    }
}

/// Why an [`McpTool`] does not resolve against the `OpenAPI` document.
#[derive(Debug, thiserror::Error)]
enum CatalogError {
    /// No operation has the tool's `operationId`.
    #[error("MCP tool {} calls missing operation {}", .0.name(), .0.operation())]
    MissingOperation(McpTool),
    /// The tool's operation declares no `x-piqueld-access`.
    #[error("{method} {path} declares no access")]
    NoAccess { method: Method, path: String },
    /// The tool's operation needs a permission agents never hold.
    #[error("MCP tool {} needs {permission}, which agents never hold", .tool.name())]
    NotForAgents {
        tool: McpTool,
        permission: Permission,
    },
}

/// Every tool, resolved against the `OpenAPI` document.
#[derive(Debug)]
pub(super) struct Catalog(Vec<Resolved>);

impl Catalog {
    /// Resolves every [`McpTool`] against `document`, leaving out, with an
    /// error logged, any that does not resolve.
    pub(super) fn build(document: &utoipa::openapi::OpenApi) -> Self {
        let tools = Self::resolve(document)
            .into_iter()
            .filter_map(|resolved| {
                resolved
                    .inspect_err(
                        |error| tracing::error!(error = %error.chain_line(), "MCP tool left out"),
                    )
                    .ok()
            })
            .collect();
        Self(tools)
    }

    /// Every [`McpTool`] resolved against `document`, in [`McpTool::ALL`]
    /// order.
    fn resolve(document: &utoipa::openapi::OpenApi) -> Vec<Result<Resolved, CatalogError>> {
        let document = serde_json::to_value(document).unwrap_or_default();
        let components = document["components"]["schemas"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        McpTool::ALL
            .iter()
            .map(|&tool| {
                let (path, method, operation) = Self::find(&document, tool.operation())
                    .ok_or(CatalogError::MissingOperation(tool))?;
                let access = operation["x-piqueld-access"]
                    .as_str()
                    .and_then(Access::parse)
                    .ok_or_else(|| CatalogError::NoAccess {
                        method: method.clone(),
                        path: path.clone(),
                    })?;
                if let Access::Granted(permission) = access
                    && !permission.for_agents()
                {
                    return Err(CatalogError::NotForAgents { tool, permission });
                }
                Ok(Resolved::new(
                    tool,
                    (path, method),
                    operation,
                    access,
                    &components,
                ))
            })
            .collect()
    }

    /// The path, method and operation whose `operationId` is `id`.
    fn find<'a>(document: &'a Value, id: &str) -> Option<(String, Method, &'a Value)> {
        document["paths"]
            .as_object()?
            .iter()
            .find_map(|(path, item)| {
                item.as_object()?.iter().find_map(|(method, operation)| {
                    if operation["operationId"] != id {
                        return None;
                    }
                    Some((path.clone(), method.to_uppercase().parse().ok()?, operation))
                })
            })
    }

    /// The tools a caller with `grants` could ever call.
    pub(super) fn offered_to<'a>(
        &'a self,
        grants: &'a Grants,
    ) -> impl Iterator<Item = &'a Resolved> {
        self.0.iter().filter(|resolved| resolved.offered_to(grants))
    }

    /// The tool named `name`.
    pub(super) fn get(&self, name: &str) -> Option<&Resolved> {
        self.0.iter().find(|resolved| resolved.tool.name() == name)
    }
}

impl Resolved {
    /// Resolves `tool` to `operation`, at `path` and `method`, which `access`
    /// guards. Its input schema reads `components` for the schemas it
    /// references.
    fn new(
        tool: McpTool,
        (path, method): (String, Method),
        operation: &Value,
        access: Access,
        components: &Map<String, Value>,
    ) -> Self {
        let mut schema = InputSchema::default();
        let mut parameters = Vec::new();
        for parameter in operation["parameters"].as_array().into_iter().flatten() {
            let Ok(location) = Location::deserialize(&parameter["in"]) else {
                continue;
            };
            let mut name = parameter["name"].as_str().unwrap_or_default();
            let mut property = parameter["schema"].clone();
            if let (Some(property), Some(description)) =
                (property.as_object_mut(), parameter.get("description"))
            {
                property.insert("description".into(), description.clone());
            }
            if location == Location::Header {
                if !name.eq_ignore_ascii_case(IDEMPOTENCY_KEY) {
                    continue;
                }
                name = "idempotency_key";
                property["description"] = "Choose a unique key such as a UUID (1–128 ASCII letters, digits, hyphens, underscores, dots or colons). Retry identical input with the same key. Receipts last up to 24 hours. Deletion can remove them sooner, so check before recreating a resource. Use a new key for new work.".into();
            }
            let required = location == Location::Path || parameter["required"] == true;
            schema.property(name, property, required);
            parameters.push(Parameter {
                name: name.to_owned(),
                location,
            });
        }
        let body = &operation["requestBody"];
        let json = &body["content"]["application/json"]["schema"];
        let takes_body = !json.is_null();
        if takes_body {
            schema.property("body", json.clone(), body["required"] == true);
        }
        let read_only = method == Method::GET
            || matches!(tool, McpTool::PlanApplication | McpTool::PlanPromotion);
        let annotations = if read_only {
            ToolAnnotations::new()
                .read_only(true)
                .destructive(false)
                .open_world(tool == McpTool::GetSystemChecks)
        } else {
            ToolAnnotations::new()
                .read_only(false)
                .destructive(true)
                .open_world(true)
                .idempotent(false)
        };
        let description = match operation["description"].as_str() {
            Some(detail) => format!("{}\n\n{detail}", tool.description()),
            None => tool.description().to_owned(),
        };
        let mut definition = Tool::new(tool.name(), description, schema.finish(components));
        definition.annotations = Some(annotations);
        Self {
            tool,
            method,
            path,
            parameters,
            body: takes_body,
            access,
            definition,
        }
    }
}

/// A `$ref` to a named schema, parsed from its JSON pointer and printed
/// back as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemaRef<'a> {
    /// `#/components/schemas/<name>`: a component of the `OpenAPI` document.
    Component(&'a str),
    /// `#/$defs/<name>`: a definition inside a tool's input schema.
    Definition(&'a str),
}

impl SchemaRef<'_> {
    /// Pointer prefix of a component.
    const COMPONENT: &str = "#/components/schemas/";
    /// Pointer prefix of a definition.
    const DEFINITION: &str = "#/$defs/";
}

impl<'a> TryFrom<&'a str> for SchemaRef<'a> {
    type Error = &'a str;

    /// Parses `reference`, or returns it when it names neither a component
    /// nor a definition.
    fn try_from(reference: &'a str) -> Result<Self, Self::Error> {
        reference
            .strip_prefix(Self::COMPONENT)
            .map(Self::Component)
            .or_else(|| {
                reference
                    .strip_prefix(Self::DEFINITION)
                    .map(Self::Definition)
            })
            .ok_or(reference)
    }
}

impl std::fmt::Display for SchemaRef<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Component(name) => write!(formatter, "{}{name}", Self::COMPONENT),
            Self::Definition(name) => write!(formatter, "{}{name}", Self::DEFINITION),
        }
    }
}

/// A tool's input schema as it is built: a JSON Schema object whose
/// properties are the operation's parameters and body.
#[derive(Default)]
struct InputSchema {
    /// Its properties, by name.
    properties: Map<String, Value>,
    /// The names of required properties.
    required: Vec<Value>,
    /// Component schemas referenced so far, which `$defs` must hold.
    referenced: BTreeSet<String>,
}

impl InputSchema {
    /// Adds property `name` with `schema`, `required` or not.
    fn property(&mut self, name: &str, mut schema: Value, required: bool) {
        self.localize(&mut schema);
        self.properties.insert(name.to_owned(), schema);
        if required {
            self.required.push(Value::String(name.to_owned()));
        }
    }

    /// Rewrites component references in `schema` to `$defs` ones, noting
    /// each component it references.
    fn localize(&mut self, schema: &mut Value) {
        match schema {
            Value::Object(object) => {
                if let Some(Value::String(reference)) = object.get_mut("$ref")
                    && let Ok(SchemaRef::Component(name)) = SchemaRef::try_from(reference.as_str())
                {
                    self.referenced.insert(name.to_owned());
                    *reference = SchemaRef::Definition(name).to_string();
                }
                object.values_mut().for_each(|value| self.localize(value));
            }
            Value::Array(values) => values.iter_mut().for_each(|value| self.localize(value)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    /// The finished schema, with every component it references, directly
    /// or through another, under `$defs`. A component `components` lacks is
    /// left out, so its references dangle.
    fn finish(mut self, components: &Map<String, Value>) -> JsonObject {
        let mut definitions = Map::new();
        while let Some(name) = self.referenced.pop_first() {
            if definitions.contains_key(&name) {
                continue;
            }
            let Some(mut component) = components.get(&name).cloned() else {
                continue;
            };
            self.localize(&mut component);
            definitions.insert(name, component);
            self.referenced
                .retain(|referenced| !definitions.contains_key(referenced));
        }
        let mut schema = Map::new();
        schema.insert("type".into(), "object".into());
        schema.insert("properties".into(), Value::Object(self.properties));
        schema.insert("additionalProperties".into(), false.into());
        if !self.required.is_empty() {
            schema.insert("required".into(), Value::Array(self.required));
        }
        if !definitions.is_empty() {
            schema.insert("$defs".into(), Value::Object(definitions));
        }
        schema
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `$ref` under `value`.
    fn references(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(Value::String(reference)) = object.get("$ref") {
                    found.push(reference.clone());
                }
                object.values().for_each(|value| references(value, found));
            }
            Value::Array(values) => values.iter().for_each(|value| references(value, found)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    /// Every tool resolves against the API, and its input schema is
    /// self-contained: each reference names one of its own `$defs`.
    #[test]
    fn every_tool_resolves_to_a_self_contained_schema() {
        let (_, document) = crate::api::http::documented_router().split_for_parts();
        for resolved in Catalog::resolve(&document) {
            let resolved = resolved.unwrap_or_else(|error| panic!("{error}"));
            let schema = Value::Object((*resolved.definition.input_schema).clone());
            let mut found = Vec::new();
            references(&schema, &mut found);
            for reference in found {
                assert!(
                    matches!(
                        SchemaRef::try_from(reference.as_str()),
                        Ok(SchemaRef::Definition(name)) if !schema["$defs"][name].is_null()
                    ),
                    "{} references {reference}, which it does not define",
                    resolved.tool.name()
                );
            }
        }
    }
}
