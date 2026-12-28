//! Public application manifests and their validated, canonical domain model.

/// Sorts every order-insensitive collection of a specification (services and
/// their members, job secrets, volumes, routes, generated secrets, exports and
/// imports) so equivalent manifests serialize and hash identically. Ordered
/// lists such as process arguments are untouched.
macro_rules! sort_unordered {
    ($spec:expr) => {{
        let spec = &mut $spec;
        spec.services
            .sort_by(|left, right| left.name.cmp(&right.name));
        for service in &mut spec.services {
            service.mounts.sort();
            service.secrets.sort();
            service.files.sort();
            service.depends_on.sort();
            service.ports.sort();
        }
        for job in &mut spec.jobs {
            job.secrets.sort();
        }
        spec.volumes.sort();
        spec.routes.sort();
        spec.secrets.sort();
        spec.exports.sort();
        spec.imports.sort();
    }};
}

mod declaration;
pub(crate) mod dependencies;
pub(crate) mod domain;
pub(crate) mod files;
mod input;
mod limits;
pub(crate) mod links;
mod ports;
mod rollout;
mod routes;
mod security;
mod template;
/// Shared tests for manifest variables and templates.
#[cfg(test)]
mod template_tests;
pub(crate) mod validation;
mod variables;

pub use declaration::{Declaration, DeclaredSource, EnvironmentChange};
pub use domain::{
    HealthExecution, HealthTiming, SecretSource, ValidatedBuild, ValidatedHealthCheck,
    ValidatedJob, ValidatedMetadata, ValidatedMount, ValidatedResourceLimits, ValidatedSecretMount,
    ValidatedService, ValidatedSource, ValidatedSpec, ValidatedVolume,
};
pub use files::{
    FileCaptureError, FileMode, FileModeError, FileSource, RepositoryFiles, ServiceFile,
};
pub use input::{
    ApplicationManifest, ApplicationSpec, Build, EnvironmentConfig, GitRepository, HealthCheck,
    Job, JobRun, JobVolumeAccess, ManifestRepository, ManifestRevision, Metadata, Mount,
    PreviewConfig, Redirect, RepositoryManifest, ResourceLimits, Route, SecretDeclaration,
    SecretEncoding, SecretGenerator, SecretMount, Service, Source, SourceRepository, Variable,
    Volume,
};
pub use limits::PreviewLimits;
pub use links::{Export, Import, ValidatedExport, ValidatedImport};
pub use ports::{PublishedPort, TcpEndpoint, ValidatedPublishedPort};
pub use rollout::{
    Rollback, Rollout, RolloutOrder, RolloutOrderSource, RolloutPolicy, ValidatedRollout,
};
pub use routes::{
    Hostname, HostnameError, RedirectStatus, RedirectStatusError, RedirectUrl, RedirectUrlError,
    RouteHostname, RouteHostnameError, RouteTarget, TailnetService, ValidatedRedirect,
    ValidatedRoute, Visibility, VisibilityError,
};
pub use security::{ContainerUser, ServiceSecurity};
pub use template::{ApplicationTemplate, Rendering, ValidatedTemplate};
pub(crate) use validation::ImageParts;
pub(crate) use validation::valid_git_branch;
pub use validation::{
    GitTransport, GitTransportError, REPLICAS, ValidationError, ValidationErrors, parse_json,
    parse_template_toml, parse_toml, safe_decode_path, valid_git_commit, valid_repository_path,
};
pub use variables::{
    GitRevision, PREVIEW_DEPLOYMENT_ID, Reference, RenderContext, RenderTarget, Segment,
    SystemVariable, Template, TemplateError, Typed, VariableValue,
};

use crate::{ApplicationId, ApplicationName, Sha256Digest};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The supported application API version.
pub const APPLICATION_API_VERSION: &str = "piqueld.dev/v1alpha1";
/// The supported manifest resource kind.
pub const APPLICATION_KIND: &str = "Application";

/// Declares a field type that always holds `$value`: it takes no space and
/// serializes as that string, so validated applications don't store it.
macro_rules! constant_string {
    ($(#[$meta:meta])* $name:ident = $value:expr) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
        pub(crate) struct $name;

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str($value)
            }
        }
    };
}
constant_string!(
    /// [`APPLICATION_API_VERSION`], the `api_version` of every validated application.
    ApiVersion = APPLICATION_API_VERSION
);
constant_string!(
    /// [`APPLICATION_KIND`], the `kind` of every validated application.
    Kind = APPLICATION_KIND
);
/// Envelope version for the specification hash. Version 2 hashes only the
/// canonical spec, so cosmetic metadata changes no longer redeploy services.
const SPEC_HASH_VERSION: &str = "piqueld-spec-hash/v2";

/// Validated domain application before canonical collection ordering.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidatedApplication {
    /// Application name, labels and other metadata.
    metadata: ValidatedMetadata,
    /// Services, routes, jobs and the rest of the validated specification.
    spec: ValidatedSpec,
}

/// Canonical desired application plus persistence-assigned identity.
///
/// Configuration is immutable and stays in canonical order, so hashing and
/// serializing need no sort. Export input with [`Self::to_manifest`] and
/// validate edits before constructing a replacement.
///
/// ```compile_fail
/// fn bypass_validation(app: &mut piqueld_core::NormalizedApplication) {
///     app.spec.services.clear();
/// }
/// ```
#[derive(Clone, Debug, Eq, PartialEq, Serialize, ToSchema)]
pub struct NormalizedApplication {
    /// Stable application identity.
    id: ApplicationId,
    /// API version string.
    #[schema(value_type = String)]
    api_version: ApiVersion,
    /// Resource kind string.
    #[schema(value_type = String)]
    kind: Kind,
    /// Canonical metadata.
    metadata: ValidatedMetadata,
    /// Canonical resource specification.
    spec: ValidatedSpec,
    /// Contents of the repository files services mount, as captured.
    #[serde(skip_serializing_if = "RepositoryFiles::is_empty")]
    files: RepositoryFiles,
}

impl ValidatedApplication {
    /// Returns the editable application name.
    #[must_use]
    pub fn name(&self) -> &ApplicationName {
        &self.metadata.name
    }

    /// Returns the validated specification before canonical ordering.
    #[must_use]
    pub fn spec(&self) -> &ValidatedSpec {
        &self.spec
    }

    /// Canonicalizes unordered collections and attaches a stable ID.
    #[must_use]
    pub fn normalize(self, id: ApplicationId) -> NormalizedApplication {
        let mut spec = self.spec;
        sort_unordered!(spec);
        NormalizedApplication {
            id,
            api_version: ApiVersion,
            kind: Kind,
            metadata: self.metadata,
            spec,
            files: RepositoryFiles::default(),
        }
    }
}

impl NormalizedApplication {
    /// Returns the storage-assigned application identity.
    #[must_use]
    pub fn id(&self) -> &ApplicationId {
        &self.id
    }

    /// Returns validated application metadata.
    #[must_use]
    pub fn metadata(&self) -> &ValidatedMetadata {
        &self.metadata
    }

    /// Returns the canonical, validated configuration.
    #[must_use]
    pub fn spec(&self) -> &ValidatedSpec {
        &self.spec
    }

    /// Returns the captured contents of the repository files services mount.
    #[must_use]
    pub const fn files(&self) -> &RepositoryFiles {
        &self.files
    }

    /// Attaches the repository files captured with the manifest this
    /// application was rendered from.
    #[must_use]
    pub(crate) fn with_files(mut self, files: RepositoryFiles) -> Self {
        self.files = files;
        self
    }

    /// Rebinds storage identity without changing validated configuration.
    #[must_use]
    pub fn with_id(mut self, id: ApplicationId) -> Self {
        self.id = id;
        self
    }

    /// Changes display identity without changing the runtime specification.
    #[must_use]
    pub fn with_name(mut self, name: ApplicationName) -> Self {
        self.metadata.name = name;
        self
    }

    /// Pins `"self"` Git sources to `commit`, the revision this manifest was read
    /// from. Deployments prepare the pinned application; saved configuration
    /// keeps `"self"`.
    #[must_use]
    pub fn pin_manifest_sources(mut self, commit: &str) -> Self {
        if let Some(manifest) = &self.spec.manifest {
            let repository = manifest
                .repository
                .at(&ManifestRevision::Commit(commit.into()));
            for service in &mut self.spec.services {
                service.source.resolve_manifest_repository(&repository);
            }
        }
        self
    }

    /// Versioned SHA-256 over canonical JSON after defaults and normalization.
    ///
    /// The envelope covers only the canonical spec and the captured contents
    /// of repository files, so cosmetic metadata edits do not change the hash
    /// or redeploy services.
    ///
    /// # Panics
    ///
    /// Panics only if the internal normalized manifest cannot be serialized,
    /// which indicates a bug in the domain types.
    #[must_use]
    pub fn spec_hash(&self) -> String {
        let mut spec = self.spec.clone();
        spec.manifest = None;
        hash_spec(&spec, &self.files)
    }

    /// Canonical JSON representation used for durable desired state.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if the normalized manifest cannot be
    /// represented as JSON.
    pub fn canonical_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Portable desired TOML representation.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if the normalized manifest cannot be
    /// represented as TOML.
    pub fn export_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(&self.to_manifest())
    }

    /// Exports editable input; call `validate` after changing configuration.
    #[must_use]
    pub fn to_manifest(&self) -> ApplicationManifest {
        ApplicationManifest {
            api_version: APPLICATION_API_VERSION.into(),
            kind: APPLICATION_KIND.into(),
            metadata: Metadata {
                name: self.metadata.name.to_string(),
            },
            spec: self.spec.to_input(),
        }
    }
}

/// Versioned SHA-256 over a specification's canonical JSON and the captured
/// repository files it mounts. Without files, the envelope is unchanged from
/// before files existed, so existing hashes stay stable.
///
/// # Panics
///
/// Panics only if the specification cannot be serialized, which indicates a
/// bug in the manifest types.
#[expect(
    clippy::expect_used,
    reason = "Validated specs with string-keyed maps always serialize to JSON."
)]
fn hash_spec(spec: &impl Serialize, files: &RepositoryFiles) -> String {
    #[derive(Serialize)]
    struct HashEnvelope<'a, S> {
        hash_version: &'static str,
        spec: &'a S,
        #[serde(skip_serializing_if = "RepositoryFiles::is_empty")]
        files: &'a RepositoryFiles,
    }
    let bytes = serde_json::to_vec(&HashEnvelope {
        hash_version: SPEC_HASH_VERSION,
        spec,
        files,
    })
    .expect("manifest fields and string-keyed maps are JSON-compatible");
    Sha256Digest::of(bytes).into()
}

/// Deserialization re-runs full manifest validation and normalization, so
/// stored or received JSON can never produce an unvalidated application.
impl<'de> Deserialize<'de> for NormalizedApplication {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// Escapes `${{` in every string: rendered values are literal text,
        /// never references.
        fn escape(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::String(text) if Template::mentions_reference(text) => {
                    *text = Template::literal(text).as_str().into();
                }
                serde_json::Value::Array(values) => values.iter_mut().for_each(escape),
                serde_json::Value::Object(values) => values.values_mut().for_each(escape),
                _ => {}
            }
        }

        /// Mutable entries of a service or route list in a stored specification.
        fn objects<'a>(
            spec: &'a mut serde_json::Value,
            field: &str,
        ) -> impl Iterator<Item = &'a mut serde_json::Map<String, serde_json::Value>> {
            spec.get_mut(field)
                .and_then(serde_json::Value::as_array_mut)
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_object_mut)
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            id: ApplicationId,
            api_version: String,
            kind: String,
            metadata: Metadata,
            spec: serde_json::Value,
            #[serde(default)]
            files: RepositoryFiles,
        }
        let mut wire = Wire::deserialize(deserializer)?;
        for route in objects(&mut wire.spec, "routes") {
            if !route.contains_key("service")
                && !route.contains_key("port")
                && let Some(service) = route.remove("tcp_service")
            {
                route.insert("service".into(), service);
            }
        }
        let files = objects(&mut wire.spec, "services")
            .map(|service| service.remove("files"))
            .collect::<Vec<_>>();
        escape(&mut wire.spec);
        for (service, files) in objects(&mut wire.spec, "services").zip(files) {
            if let Some(files) = files {
                service.insert("files".into(), files);
            }
        }
        ApplicationManifest {
            api_version: wire.api_version,
            kind: wire.kind,
            metadata: wire.metadata,
            spec: ApplicationSpec::deserialize(wire.spec).map_err(serde::de::Error::custom)?,
        }
        .validate_from(validation::ValidationSource::Snapshot)
        .and_then(ValidatedTemplate::into_literal)
        .map(|validated| validated.normalize(wire.id).with_files(wire.files))
        .map_err(serde::de::Error::custom)
    }
}
