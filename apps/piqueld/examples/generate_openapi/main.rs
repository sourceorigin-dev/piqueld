//! Generates or checks the `OpenAPI` specification, its Rust client bindings
//! and operation paths, the TypeScript client's API types and route table,
//! the standalone application manifest and daemon configuration JSON
//! Schemas, the documentation's settings references rendered from those
//! schemas, and the daemon's manual page. `piquelctl`'s
//! `cli_reference` example renders the command reference and its manual page;
//! it depends on the client this generates, so it runs as a separate step.
#![expect(
    clippy::print_stdout,
    reason = "an example is a command-line program that reports on stdout"
)]

mod manual;
mod settings_reference;

use anyhow::{Context, Result, anyhow, bail, ensure};
use heck::{ToLowerCamelCase, ToSnakeCase, ToUpperCamelCase};
use manual::Manual;
use piqueld::api::http::openapi_document;
use piqueld_config::DaemonConfig;
use piqueld_core::manifest::ApplicationManifest;
use piqueld_generated::Artifacts;
use serde_json::{Map, Value};
use settings_reference::SettingsPage;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::Write,
    process::{Command, Stdio},
};

/// What each name stands for.
struct Names(BTreeMap<String, String>);

impl Names {
    /// Collects pairs of a name and what it stands for, refusing a second pair
    /// for a name.
    fn collect(pairs: impl IntoIterator<Item = (String, String)>) -> Result<Self> {
        let mut names = BTreeMap::new();
        for (name, meaning) in pairs {
            if let Some(earlier) = names.insert(name.clone(), meaning.clone()) {
                bail!("{name} stands for both {earlier} and {meaning}");
            }
        }
        Ok(Self(names))
    }
}

/// The `piqueld-core` module of each wire type outside `piqueld_core::api`.
struct TypeModules(Names);

impl TypeModules {
    /// Parses `config`, `tools/client-codegen/config.json`, which lists type
    /// names by module, refusing a name listed twice.
    fn parse(config: &[u8]) -> Result<Self> {
        let modules: BTreeMap<String, Vec<String>> = serde_json::from_slice(config)?;
        Names::collect(
            modules.into_iter().flat_map(|(module, names)| {
                names.into_iter().map(move |name| (name, module.clone()))
            }),
        )
        .map(Self)
    }

    /// The path of the type `name`: `bool` and `Vec` as they are, and any other
    /// in its listed module, else in `piqueld_core::api`.
    fn path(&self, name: &str) -> String {
        if matches!(name, "bool" | "Vec") {
            return name.to_owned();
        }
        let module = self
            .0
            .0
            .get(name)
            .map_or("piqueld_core::api", |module| module);
        format!("{module}::{name}")
    }

    /// The type that `schema`, a component schema's name, describes. Utoipa
    /// joins a generic type's name to its argument's with an underscore, so
    /// `Envelope_Page_Event` is `Envelope<Page<Event>>`.
    fn rust_type(&self, schema: &str) -> String {
        match schema.split_once('_') {
            Some((generic, argument)) => {
                format!("{}<{}>", self.path(generic), self.rust_type(argument))
            }
            None => self.path(schema),
        }
    }

    /// Checks that `schemas`, component schemas' names, use every listed type.
    fn ensure_used(&self, schemas: &BTreeSet<String>) -> Result<()> {
        let used: BTreeSet<_> = schemas.iter().flat_map(|name| name.split('_')).collect();
        for name in self.0.0.keys() {
            ensure!(
                used.contains(name.as_str()),
                "tools/client-codegen/config.json lists {name}, which no operation uses"
            );
        }
        Ok(())
    }
}

/// Renders every artifact before writing or checking any of them.
struct Generator {
    /// Where the artifacts go, and whether to check them instead.
    artifacts: Artifacts,
}

impl Generator {
    /// Renders all the artifacts, then writes them, or in check mode compares
    /// them against the checked-in files and fails listing any that are stale
    /// or missing.
    ///
    /// Every `OpenAPI` path must live under `/api/`.
    fn run(&self) -> Result<()> {
        let document = openapi_document();
        let paths = document
            .get("paths")
            .and_then(Value::as_object)
            .context("OpenAPI document has no paths object")?;
        for path in paths.keys() {
            ensure!(
                path.starts_with("/api/"),
                "OpenAPI path is outside the API namespace: {path}"
            );
        }

        let modules = TypeModules::parse(
            &fs::read(
                self.artifacts
                    .root()
                    .join("tools/client-codegen/config.json"),
            )
            .context("read the wire types' modules")?,
        )
        .context("parse the wire types' modules")?;
        let operations = Operation::all(paths)?;
        let client = self.generate_client(document.clone(), &modules)?;
        let document = format!("{}\n", serde_json::to_string_pretty(&document)?);
        let typescript_types = self.openapi_typescript(&document)?;
        let manifest_schema = ApplicationManifest::json_schema();
        let manifest_settings = SettingsPage::MANIFEST.render(&manifest_schema)?;
        let manifest_schema = format!("{}\n", serde_json::to_string_pretty(&manifest_schema)?);
        let config_schema = DaemonConfig::json_schema();
        let config_settings = SettingsPage::CONFIG.render(&config_schema)?;
        let config_schema = format!("{}\n", serde_json::to_string_pretty(&config_schema)?);
        let daemon_settings =
            SettingsPage::DAEMON.render(&piqueld_core::json_schema::standalone::<
                piqueld_core::settings::Settings,
            >("piqueld daemon settings"))?;

        let report = self.artifacts.sync([
            ("docs/openapi-v1.json", document),
            ("docs/application-manifest.schema.json", manifest_schema),
            ("docs/piqueld-config.schema.json", config_schema),
            ("crates/piqueld-client/src/generated.rs", client),
            (
                "packages/piqueld-client/src/generated/openapi.ts",
                typescript_types,
            ),
            (
                "crates/piqueld-client/src/paths.rs",
                self.rustfmt(&Self::rust_paths(&operations)?)?,
            ),
            (
                "packages/piqueld-client/src/generated/routes.ts",
                Self::typescript_routes(&operations)?,
            ),
            (SettingsPage::MANIFEST.path, manifest_settings),
            (SettingsPage::CONFIG.path, config_settings),
            (SettingsPage::DAEMON.path, daemon_settings),
            (Manual::PATH, Manual::render()),
        ])?;
        println!("{report}");
        Ok(())
    }

    /// Generates the Progenitor client source for `crates/piqueld-client`.
    ///
    /// The client wraps `crate::client::ClientState`, takes its request and
    /// response types from `piqueld-core`, routes response decoding through `crate::client::decode_response`,
    /// and is formatted with the repository's `rustfmt` configuration.
    fn generate_client(&self, mut document: Value, modules: &TypeModules) -> Result<String> {
        let schemas = Self::prepare_client_document(&mut document)?;
        modules.ensure_used(&schemas)?;
        let spec = serde_json::from_value(document).context("parse OpenAPI 3.0 document")?;

        let mut settings = progenitor::GenerationSettings::default();
        let inner = "crate::client::ClientState"
            .parse()
            .map_err(|error| anyhow!("parse generated client state type: {error}"))?;
        settings
            .with_inner_type(inner)
            .with_hooks(progenitor::HooksMode::Expected);
        let replaced = schemas
            .iter()
            .map(|schema| (schema.to_upper_camel_case(), schema.clone()));
        for (name, schema) in Names::collect(replaced)
            .context("name the client's types")?
            .0
        {
            settings.with_replacement(name, modules.rust_type(&schema), std::iter::empty());
        }

        let tokens = progenitor::Generator::build(&settings, &spec)
            .context("process OpenAPI document with Progenitor")?
            .generate_sdk()
            .into_stream();
        let syntax = syn::parse2(tokens).context("parse generated Rust")?;
        let source = prettyplease::unparse(&syntax).replace("/**", "/*");
        let decoder = "ResponseValue::from_response(response).await";
        ensure!(
            source.contains(decoder),
            "Progenitor response decoder shape changed"
        );
        let source = source.replace(decoder, "crate::client::decode_response(response).await");
        let source = self.rustfmt(&format!(
            r#"// Generated by Progenitor. Run `just generate`; do not edit.

#![expect(
    clippy::match_same_arms,
    clippy::struct_field_names,
    clippy::unnecessary_trailing_comma,
    reason = "Progenitor emits repeated status arms, mechanical field names, and trailing commas"
)]
#![expect(
    dead_code,
    reason = "the client supplies its own HTTP client, snapshot upload and event stream"
)]
#![expect(
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    reason = "Progenitor marks its own exceptions with plain `#[allow]`"
)]

{source}"#
        ))?;
        self.rustfmt(&Self::use_segment_encoder(&source)?)
    }

    /// `source`, Progenitor's formatted client, with each
    /// `encode_path(&<name>.to_string())` call replaced by
    /// `crate::segment::encode_path(&<name>.to_string())?`.
    ///
    /// # Errors
    /// If the expected `encode_path` import is missing or a call starting
    /// with `encode_path(&` does not match `encode_path(&<name>.to_string())`.
    fn use_segment_encoder(source: &str) -> Result<String> {
        let import = ", encode_path};";
        ensure!(source.contains(import), "Progenitor's imports changed");
        let source = source.replace(import, "};");
        let mut calls = source.split("encode_path(&");
        let mut rewritten = calls.next().unwrap_or_default().to_owned();
        for call in calls {
            let (parameter, rest) = call
                .split_once(".to_string())")
                .filter(|(parameter, _)| {
                    parameter
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
                .with_context(|| {
                    let call: String = call.chars().take(60).collect();
                    format!("Progenitor escapes a path parameter as `encode_path(&{call}`")
                })?;
            write!(
                rewritten,
                "crate::segment::encode_path(&{parameter}.to_string())?{rest}"
            )?;
        }
        Ok(rewritten)
    }

    /// Generates the source of `piqueld_client::paths` from `operations`:
    /// one function per operation, named as the generated client's methods
    /// are, that builds the operation's path with its path parameters
    /// percent-encoded as the client encodes them. A function with a string
    /// path parameter returns `Result<String, PathError>`, an error when one
    /// is empty, `.` or `..`.
    ///
    /// # Errors
    /// If an operation's path parameter is undeclared or has an unsupported
    /// type.
    fn rust_paths(operations: &[Operation]) -> Result<String> {
        let mut functions = String::new();
        for operation in operations {
            let mut template = String::new();
            let mut parameters = Vec::new();
            let mut arguments = String::new();
            for (index, part) in operation.path.split(['{', '}']).enumerate() {
                if index % 2 == 0 {
                    template.push_str(part);
                    continue;
                }
                let kind = match operation.parameter(part)? {
                    PathParameter::String => {
                        write!(arguments, ", {part} = encode_path({part})?")?;
                        "&str"
                    }
                    PathParameter::Integer => "i64",
                };
                write!(template, "{{{part}}}")?;
                parameters.push(format!("{part}: {kind}"));
            }
            let (attributes, output, body) = if parameters.is_empty() {
                (
                    "#[must_use]",
                    "String",
                    format!("String::from({template:?})"),
                )
            } else if arguments.is_empty() {
                ("#[must_use]", "String", format!("format!({template:?})"))
            } else {
                (
                    "///\n/// # Errors\n/// `PathError` if a parameter is empty, `.` or `..`.",
                    "Result<String, PathError>",
                    format!("Ok(format!({template:?}{arguments}))"),
                )
            };
            write!(
                functions,
                "/// `{} {}`\n{attributes}\npub fn {}({}) -> {output} {{ {body} }}\n\n",
                operation.method.to_uppercase(),
                operation.path,
                operation.name,
                parameters.join(", ")
            )?;
        }
        Ok(format!(
            "// Generated from the OpenAPI document. Run `just generate`; do not edit.\n\n\
             use crate::segment::{{PathError, encode_path}};\n\n{functions}"
        ))
    }

    /// Generates `@piqueld/client`'s route table from `operations`: each
    /// operation's method and path template under its name in lower camel
    /// case, which `operationPath` fills in.
    fn typescript_routes(operations: &[Operation]) -> Result<String> {
        let mut entries = String::new();
        for operation in operations {
            write!(
                entries,
                "  /** `{} {}` */\n  {}: {{ method: \"{}\", path: \"{}\" }},\n",
                operation.method.to_uppercase(),
                operation.path,
                operation.name.to_lower_camel_case(),
                operation.method,
                operation.path
            )?;
        }
        Ok(format!(
            "// Generated from the OpenAPI document. Run `just generate`; do not edit.\n\n\
             /** Each API operation's HTTP method and path template, by operation name. */\n\
             export const routes = {{\n{entries}}} as const;\n"
        ))
    }

    /// Formats Rust source through `rustfmt` over stdin and stdout.
    fn rustfmt(&self, source: &str) -> Result<String> {
        Self::filter(
            Command::new("rustfmt")
                .args(["--edition", "2024", "--emit", "stdout", "--config-path"])
                .arg(self.artifacts.root()),
            source,
        )
        .context("format generated Rust with rustfmt")
    }

    /// `@piqueld/client`'s TypeScript types for the `OpenAPI` `document`,
    /// from the `openapi-typescript` the package pins, through pnpm.
    ///
    /// # Errors
    /// If the workspace's locked packages aren't installed as `pnpm-lock.yaml`
    /// says: pnpm refuses rather than installing them, so generating never
    /// rewrites the lockfile.
    fn openapi_typescript(&self, document: &str) -> Result<String> {
        Self::filter(
            Command::new("pnpm")
                .arg("--dir")
                .arg(self.artifacts.root().join("packages/piqueld-client"))
                .args([
                    "--silent",
                    "--config.verify-deps-before-run=error",
                    "exec",
                    "openapi-typescript",
                ]),
            document,
        )
        .context(
            "generate the TypeScript client's API types with openapi-typescript, which needs Node.js, pnpm and the \
             workspace's packages: run `pnpm install --frozen-lockfile --ignore-scripts`",
        )
    }

    /// Runs `command` with `input` on its stdin, returning its stdout.
    ///
    /// # Errors
    /// If it cannot start, fails, or writes non-UTF-8 output.
    fn filter(command: &mut Command, input: &str) -> Result<String> {
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("start {command:?}"))?;
        child
            .stdin
            .take()
            .with_context(|| format!("open {program}'s stdin"))?
            .write_all(input.as_bytes())
            .with_context(|| format!("write to {program}"))?;
        let output = child
            .wait_with_output()
            .with_context(|| format!("wait for {program}"))?;
        ensure!(
            output.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .with_context(|| format!("{program} wrote non-UTF-8 output"))
    }

    /// Simplifies the document into the subset Progenitor handles well.
    ///
    /// 1. Drops the exec and MCP endpoints, which clients reach through their
    ///    own protocols, and the readiness endpoint's 403 response, which
    ///    Progenitor cannot type alongside its readiness-body 503.
    /// 2. Keeps only the `application/json` request body when several are offered.
    /// 3. Strips parameter constraints Progenitor cannot express (`nullable`, string
    ///    length and pattern, numeric bounds), mapping non-negative `int32`/`int64`
    ///    parameters to `uint32`/`uint64`.
    /// 4. Drops every component schema except those the remaining operations
    ///    refer to directly, which must exist, and returns the kept names.
    fn prepare_client_document(document: &mut Value) -> Result<BTreeSet<String>> {
        let paths = document
            .get_mut("paths")
            .and_then(Value::as_object_mut)
            .context("OpenAPI document has no paths object")?;
        for path in ["/api/v1/environments/{id}/exec", "/api/v1/mcp"] {
            ensure!(paths.remove(path).is_some(), "missing operation {path}");
        }
        if let Some(responses) = paths
            .get_mut("/api/v1/system/readiness")
            .and_then(|path| path.get_mut("get"))
            .and_then(|operation| operation.get_mut("responses"))
            .and_then(Value::as_object_mut)
        {
            responses.remove("403");
        }
        for item in paths.values_mut().filter_map(Value::as_object_mut) {
            for operation in item.values_mut().filter_map(Value::as_object_mut) {
                if let Some(content) = operation
                    .get_mut("requestBody")
                    .and_then(|body| body.get_mut("content"))
                    .and_then(Value::as_object_mut)
                    && let Some(json) = content.remove("application/json")
                {
                    content.clear();
                    content.insert("application/json".into(), json);
                }
                if let Some(parameters) = operation
                    .get_mut("parameters")
                    .and_then(Value::as_array_mut)
                {
                    for parameter in parameters.iter_mut().filter_map(Value::as_object_mut) {
                        let Some(schema) =
                            parameter.get_mut("schema").and_then(Value::as_object_mut)
                        else {
                            continue;
                        };
                        schema.remove("nullable");
                        if schema.get("type").and_then(Value::as_str) == Some("string") {
                            schema.remove("minLength");
                            schema.remove("maxLength");
                            schema.remove("pattern");
                        }
                        if schema.get("type").and_then(Value::as_str) == Some("integer")
                            && schema
                                .get("minimum")
                                .and_then(Value::as_f64)
                                .is_some_and(|minimum| minimum >= 0.0)
                        {
                            let format = match schema.get("format").and_then(Value::as_str) {
                                Some("int32") => Some("uint32"),
                                Some("int64") => Some("uint64"),
                                _ => None,
                            };
                            if let Some(format) = format {
                                schema.insert("format".into(), Value::String(format.into()));
                            }
                        }
                        schema.remove("minimum");
                        schema.remove("maximum");
                    }
                }
            }
        }

        let mut used = BTreeSet::new();
        for path in paths.values() {
            Self::collect_schemas(path, &mut used);
        }
        let schemas = document
            .get_mut("components")
            .and_then(|components| components.get_mut("schemas"))
            .and_then(Value::as_object_mut)
            .context("OpenAPI document has no component schemas")?;
        for schema in &used {
            ensure!(schemas.contains_key(schema), "missing schema {schema}");
        }
        schemas.retain(|name, _| used.contains(name));
        Ok(used)
    }

    /// Adds to `names` the component schema that each `$ref` nested anywhere in
    /// `value` names, without following it into that schema.
    fn collect_schemas(value: &Value, names: &mut BTreeSet<String>) {
        match value {
            Value::Array(values) => {
                for value in values {
                    Self::collect_schemas(value, names);
                }
            }
            Value::Object(object) => {
                names.extend(
                    object
                        .get("$ref")
                        .and_then(Value::as_str)
                        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
                        .map(str::to_owned),
                );
                for value in object.values() {
                    Self::collect_schemas(value, names);
                }
            }
            _ => {}
        }
    }
}

/// One `OpenAPI` operation, as the path builders see it.
struct Operation<'a> {
    /// Its operation ID in snake case, as the Rust client names it.
    name: String,
    /// Its HTTP method, in lower case.
    method: &'a str,
    /// Its path template, with `{name}` for each path parameter.
    path: &'a str,
    /// The operation's `OpenAPI` object.
    object: &'a Map<String, Value>,
}

/// The type of a path parameter, which decides how it is written into a path.
enum PathParameter {
    /// A string, percent-encoded.
    String,
    /// A 64-bit integer, written in decimal.
    Integer,
}

impl<'a> Operation<'a> {
    /// Every operation in the document's `paths`, sorted by name.
    ///
    /// # Errors
    /// If a path item isn't an object, an operation has no operation ID, or
    /// two share a name.
    fn all(paths: &'a Map<String, Value>) -> Result<Vec<Self>> {
        let mut operations = BTreeMap::new();
        for (path, item) in paths {
            let methods = item
                .as_object()
                .with_context(|| format!("OpenAPI path {path} is not an object"))?;
            for (method, object) in methods {
                let Some(object) = object.as_object() else {
                    continue;
                };
                let id = object
                    .get("operationId")
                    .and_then(Value::as_str)
                    .with_context(|| format!("{method} {path} has no operation ID"))?;
                let name = id.to_snake_case();
                ensure!(
                    !operations.contains_key(&name),
                    "two operations are named {id}"
                );
                operations.insert(
                    name.clone(),
                    Self {
                        name,
                        method,
                        path,
                        object,
                    },
                );
            }
        }
        Ok(operations.into_values().collect())
    }

    /// The type of the path parameter `name`.
    ///
    /// # Errors
    /// If the operation doesn't declare it, or declares an unsupported type.
    fn parameter(&self, name: &str) -> Result<PathParameter> {
        let schema = self
            .object
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|parameter| {
                parameter.get("in").and_then(Value::as_str) == Some("path")
                    && parameter.get("name").and_then(Value::as_str) == Some(name)
            })
            .and_then(|parameter| parameter.get("schema"));
        let kind = schema
            .and_then(|schema| schema.get("type"))
            .and_then(Value::as_str);
        let format = schema
            .and_then(|schema| schema.get("format"))
            .and_then(Value::as_str);
        match (kind, format) {
            (Some("string"), _) => Ok(PathParameter::String),
            (Some("integer"), Some("int64")) => Ok(PathParameter::Integer),
            _ => bail!(
                "{}'s path parameter {name} has an unsupported type",
                self.name
            ),
        }
    }
}

fn main() -> Result<()> {
    Generator {
        artifacts: Artifacts::from_args()?,
    }
    .run()
}
