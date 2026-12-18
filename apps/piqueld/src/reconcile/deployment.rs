//! Fetch a candidate manifest without changing accepted intent or runtime state.
use super::{Controller, DockerApi, Operation, OperationError};
use crate::git::DeploymentSources;
use piqueld_core::Phase;
use piqueld_core::{
    ApiErrorCode, NormalizedApplication,
    api::{DeploymentOrigin, DiagnosticView},
    manifest::{
        ApplicationManifest, ApplicationTemplate, FileCaptureError, GitRevision, RenderContext,
        RepositoryManifest, ServiceFile,
    },
};
use piqueld_store::StoreError;
use piqueld_store::{DeploymentInput, Tracking};

impl<D: DockerApi> Controller<D> {
    /// Resolves the rendered manifest an operation should deploy, with `"self"`
    /// sources pinned to the fetched commit, and the repository inputs its
    /// builds share, including any local snapshot.
    ///
    /// A captured rendering is reused on retry, so variables, a moving branch
    /// and mounted files are never re-read. Otherwise the repository is cloned
    /// and its manifest (at most 2 MiB) validated, kept to the application
    /// name, rendered for `environment` at the fetched commit, bounded by
    /// `previews` for a preview, and persisted. The manifest's own
    /// `spec.manifest` is replaced by the repository's, with a
    /// `manifest_connection_ignored` warning when they differ.
    pub(super) async fn deployment_manifest(
        &self,
        operation: &Operation,
        environment: Tracking<'_>,
    ) -> Result<(NormalizedApplication, DeploymentSources), OperationError> {
        let snapshot = self.store.deployment_snapshot(&operation.id).await?;
        let Some(input) = self.store.deployment_input(operation).await? else {
            return Ok((
                snapshot.rendering.ok_or(StoreError::Corrupt)?.application,
                DeploymentSources::default(),
            ));
        };
        let backing = input.template.spec().manifest.as_ref();
        let synced =
            input.tracked_branch.is_some() && self.store.requested_by_sync(operation).await?;
        let sources = self.deployment_sources(&input, synced)?;
        if input.fetched {
            let application = snapshot.rendering.ok_or(StoreError::Corrupt)?.application;
            return Ok((
                match &input.commit {
                    Some(commit) => application.pin_manifest_sources(commit),
                    None => application,
                },
                sources,
            ));
        }
        let Some(backing) = backing else {
            let rendering = snapshot.rendering.ok_or(StoreError::Corrupt)?;
            self.store
                .save_deployment_input(
                    operation,
                    (&input.template, None),
                    &rendering,
                    (None, None),
                    &[],
                )
                .await?;
            return Ok((rendering.application, sources));
        };
        let repository = sources
            .snapshot
            .as_ref()
            .map_or(&backing.repository, |source| &source.repository);
        let checkout = self.fetch_manifest(operation, &sources, repository).await?;
        let (template, fetched, mut warnings) = Box::pin(self.fetched_template(
            operation,
            &environment.environment().kind,
            (&checkout, backing),
            &input,
        ))
        .await?;
        let mut rendering = template
            .render(&RenderContext {
                target: environment.environment().target(),
                git: Some(GitRevision {
                    branch: backing.repository.branch.clone(),
                    sha: checkout.revision.to_string(),
                }),
                deployment: Some(operation.id.clone()),
            })
            .map_err(Self::invalid_manifest)?;
        warnings.extend(
            environment
                .environment()
                .kind
                .bound(&mut rendering.application, &self.store.preview_limits())
                .into_iter()
                .map(DiagnosticView::from),
        );
        self.check_current(operation).await?;
        let branch_head = self
            .branch_head(
                input.tracked_branch.as_deref().filter(|_| !synced),
                backing,
                (&checkout, sources.snapshot.is_some()),
            )
            .await?;
        self.store
            .save_deployment_input(
                operation,
                (&template, Some(&fetched)),
                &rendering,
                (Some(checkout.revision.as_str()), branch_head.as_ref()),
                &warnings,
            )
            .await?;
        Ok((
            rendering
                .application
                .pin_manifest_sources(checkout.revision.as_str()),
            sources,
        ))
    }

    /// Checks out `repository` for its manifest, as a journaled step of
    /// `operation`.
    async fn fetch_manifest(
        &self,
        operation: &Operation,
        sources: &DeploymentSources,
        repository: &piqueld_core::manifest::GitRepository,
    ) -> Result<crate::git::Checkout, OperationError> {
        let fetch = async {
            sources
                .checkout(self.sources.checkouts(), repository, None)
                .await
                .map_err(|error| {
                    log_error!(ERROR, error, "manifest repository fetch failed");
                    OperationError::ManifestFetchFailed(error)
                })
        };
        self.journaled(&operation.id, Phase::FetchManifest, None, Box::pin(fetch))
            .await
    }

    /// Reads the manifest at `backing`'s path in `checkout` and validates
    /// it as `input`'s application, with its connection and name. A
    /// deployment of `kind` reading the application's connection deploys
    /// the saved manifest it captured instead while the one read is the one
    /// the application last read: only a push changing the manifest replaces
    /// edits made since. Returns the manifest to deploy, with the repository
    /// files it mounts, the one read, and a
    /// `manifest_connection_ignored` warning when the file names another
    /// connection.
    async fn fetched_template(
        &self,
        operation: &Operation,
        kind: &piqueld_core::EnvironmentKind,
        (checkout, backing): (&crate::git::Checkout, &RepositoryManifest),
        input: &DeploymentInput,
    ) -> Result<
        (
            ApplicationTemplate,
            ApplicationTemplate,
            Vec<DiagnosticView>,
        ),
        OperationError,
    > {
        let mut manifest = Self::read_manifest(checkout, &backing.path).await?;
        let declared = manifest.spec.manifest.replace(backing.clone());
        let warnings = Self::ignored_connection(declared.as_ref(), backing)
            .into_iter()
            .collect();
        let template = manifest
            .validate_template()
            .map_err(Self::invalid_manifest)?
            .normalize(input.template.id().clone());
        if template.metadata().name != input.template.metadata().name {
            return Err(OperationError::ManifestInvalid);
        }
        let deployed = if input.unchanged(&template)
            && self
                .store
                .reads_connection(operation, kind, &template)
                .await?
        {
            input.template.clone()
        } else {
            template.clone()
        };
        let deployed = Self::capture_files(checkout, deployed).await?;
        Ok((deployed, template, warnings))
    }

    /// Returns the local snapshot or recorded manifest branch head, if available.
    /// Fails if a local snapshot lacks a repository or a recorded commit is invalid.
    fn deployment_sources(
        &self,
        input: &DeploymentInput,
        synced: bool,
    ) -> Result<DeploymentSources, OperationError> {
        let mut sources = DeploymentSources::default();
        let backing = input.template.spec().manifest.as_ref();
        if let DeploymentOrigin::Local(local) = &input.origin {
            let backing = backing.ok_or(StoreError::Corrupt)?;
            sources.snapshot = Some(
                self.sources
                    .snapshots()
                    .source(&backing.repository.url, &local.commit),
            );
        } else if let Some(RepositoryManifest { repository, .. }) = backing
            && (synced || repository.commit.is_none())
            && let Some(commit) = input.commit.as_ref().or(repository.commit.as_ref())
        {
            let commit = piqueld_core::GitCommit::parse(commit)
                .map_err(crate::git::GitError::InvalidCommit)
                .map_err(OperationError::ManifestFetchFailed)?;
            sources
                .revisions
                .record(&repository.url, &repository.branch, commit);
        }
        Ok(sources)
    }

    /// The head of `tracked`, the branch the environment tracked unpinned
    /// when this deployment was requested, as this deployment finds it: what sync follows from, so pushes deploy once the
    /// branch moves past it. A deployment of that head fetched it. A one-off
    /// deployment of another revision, or of a `local` snapshot, lists the
    /// branch, so it stays until the branch moves; when the branch cannot be
    /// listed, the fetch fails, as a failed clone does. When it is gone, a
    /// one-off records nothing, while a snapshot records its absence, so
    /// pushing the branch is a move. Sync's own deployments recorded their
    /// head when requested.
    async fn branch_head(
        &self,
        tracked: Option<&str>,
        backing: &RepositoryManifest,
        (checkout, local): (&crate::git::Checkout, bool),
    ) -> Result<Option<piqueld_store::BranchHead>, OperationError> {
        let Some(tracked) = tracked else {
            return Ok(None);
        };
        let url = backing.repository.url.clone();
        let commit = if !local
            && backing.repository.commit.is_none()
            && backing.repository.branch == tracked
        {
            Some(checkout.revision.to_string())
        } else {
            self.sources
                .checkouts()
                .heads(&url)
                .await
                .map_err(|error| {
                    log_error!(ERROR, error, "listing the tracked branch failed");
                    OperationError::ManifestFetchFailed(error)
                })?
                .head(tracked)
                .map(str::to_owned)
        };
        Ok(
            (commit.is_some() || local).then(|| piqueld_store::BranchHead {
                url,
                branch: tracked.to_owned(),
                commit,
            }),
        )
    }

    /// Captures every repository file `template`'s services mount, as
    /// `checkout` holds it, with the template.
    async fn capture_files(
        checkout: &crate::git::Checkout,
        template: ApplicationTemplate,
    ) -> Result<ApplicationTemplate, OperationError> {
        let mut files = Vec::new();
        let mut total = template.spec().inline_file_bytes();
        for relative in template.spec().repository_file_paths() {
            let content = Self::read_file(checkout, relative).await?;
            total += content.len();
            if total > ServiceFile::MAX_TOTAL_BYTES {
                return Err(FileCaptureError::TotalTooLarge.into());
            }
            files.push((relative.to_owned(), content));
        }
        Ok(template.with_files(files.into_iter().collect())?)
    }

    /// Reads the regular file at `relative` in `checkout` as UTF-8 text of at
    /// most [`ServiceFile::MAX_BYTES`].
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            map_err_ignore,
            reason = "the error owns the file's bytes, which can be a secret"
        )
    )]
    async fn read_file(
        checkout: &crate::git::Checkout,
        relative: &str,
    ) -> Result<String, OperationError> {
        let path = checkout.path(relative).await.map_err(|error| {
            if error.not_found() {
                FileCaptureError::Missing(relative.into())
            } else {
                FileCaptureError::NotAFile(relative.into())
            }
        })?;
        let unreadable = |error: std::io::Error| {
            log_error!(ERROR, error, "repository file read failed");
            OperationError::manifest_invalid_input(error)
        };
        let metadata = tokio::fs::metadata(&path).await.map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(FileCaptureError::NotAFile(relative.into()).into());
        }
        if metadata.len() > ServiceFile::MAX_BYTES as u64 {
            return Err(FileCaptureError::TooLarge(relative.into()).into());
        }
        let bytes = tokio::fs::read(&path).await.map_err(unreadable)?;
        String::from_utf8(bytes).map_err(|_| FileCaptureError::NotText(relative.into()).into())
    }

    /// Reads and decodes, without validating, the manifest file at `relative`
    /// in `checkout`: at most 2 MiB, `.json` parsed as JSON and anything else
    /// as TOML.
    async fn read_manifest(
        checkout: &crate::git::Checkout,
        relative: &str,
    ) -> Result<ApplicationManifest, OperationError> {
        let path = checkout.path(relative).await.map_err(|error| {
            log_error!(ERROR, error, "manifest file lookup failed");
            OperationError::manifest_input(error)
        })?;
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(OperationError::manifest_input)?;
        if !metadata.is_file() {
            return Err(OperationError::ManifestNotFound);
        }
        if metadata.len() > piqueld_core::api::MAX_REQUEST_BODY_BYTES as u64 {
            return Err(OperationError::ManifestInvalid);
        }
        let contents = tokio::fs::read_to_string(&path).await.map_err(|error| {
            log_error!(ERROR, error, "manifest read failed");
            OperationError::manifest_input(error)
        })?;
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            ApplicationManifest::decode_json(&contents)
        } else {
            ApplicationManifest::decode_toml(&contents)
        }
        .map_err(Self::invalid_manifest)
    }

    /// Warns that a fetched file's `spec.manifest` is ignored when it names
    /// another repository URL or manifest path than `fetched` from. Branches
    /// and commits differ between environments, so they are not compared.
    fn ignored_connection(
        declared: Option<&RepositoryManifest>,
        fetched: &RepositoryManifest,
    ) -> Option<DiagnosticView> {
        let declared = declared?;
        if declared.repository.url == fetched.repository.url && declared.path == fetched.path {
            return None;
        }
        tracing::warn!("fetched manifest names another repository connection");
        Some(DiagnosticView::new(
            ApiErrorCode::ManifestConnectionIgnored,
            format!(
                "The fetched manifest's spec.manifest names {} in {}, which is ignored: this application reads {} from {}. Change the connection with `piquelctl app repository`.",
                declared.path, declared.repository.url, fetched.path, fetched.repository.url
            ),
        ))
    }

    /// Reports an invalid repository manifest.
    fn invalid_manifest(error: piqueld_core::ValidationErrors) -> OperationError {
        log_error!(ERROR, error, "repository manifest validation failed");
        OperationError::manifest_invalid_input(error)
    }
}
