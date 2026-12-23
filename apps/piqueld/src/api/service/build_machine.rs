//! The build machine through the API: its `BuildKit` daemon and image
//! repository, connected as a pair, stored in the database, and handed to
//! the Docker boundary for the builds that start next.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_core::api::BuildMachine;
use piqueld_core::build_machine::RemoteBuild;
use piqueld_core::settings::Requirement;
use piqueld_docker::RemoteBuilder;
use std::sync::Arc;

impl ApplicationService {
    /// The build machine images build on, where it is set, and its latest
    /// check.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn build_machine(&self) -> Result<BuildMachine, ApplicationError> {
        let stored = self.store.build_machine().await?.is_some();
        Ok(BuildMachine {
            source: self.builds.source(stored),
            stored,
            status: self
                .build_machine
                .registered()
                .map(|builder| builder.status()),
        })
    }

    /// Checks the build machine now, as before each build, and returns that
    /// check or the registration failure. Returns `None` without a build machine.
    pub async fn check_builder(&self) -> Option<piqueld_core::api::BuilderCheck> {
        self.build_machine.check().await
    }

    /// Connects `remote`, or replaces the build machine connected: checks
    /// its Buildx registration and the registry API, stores the pair
    /// and hands it to the builds that start next. A
    /// refusal keeps the build machine in use. A caller that may be dropped,
    /// such as a request handler, runs it in its own task.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while `[build] builder` and
    /// `repository` pin it, [`ApplicationError::BuildMachineCheck`] when it
    /// can't be registered or doesn't answer, or the store's refusal.
    pub async fn connect_build_machine(
        &self,
        author: impl Into<Author<'_>>,
        remote: RemoteBuild,
    ) -> Result<BuildMachine, ApplicationError> {
        self.builds.require_unpinned()?;
        let data_dir = &self.configuration()?.daemon.server.data_dir;
        let checked = RemoteBuilder::register_checked(&remote, data_dir)
            .await
            .map_err(ApplicationError::BuildMachineCheck)?;
        self.store.put_build_machine(author, &remote).await?;
        self.apply_build_machine(Some(checked)).await?;
        self.build_machine().await
    }

    /// Disconnects the build machine connected through the API, so the
    /// builds that start next run on this host's Docker Engine. Works while
    /// the configuration file pins the build machine, to remove the one
    /// stored, leaving the file's in use. A caller that may be dropped runs
    /// it in its own task, as [`Self::connect_build_machine`] says.
    ///
    /// # Errors
    /// The store's refusal, or absence when none is connected.
    pub async fn disconnect_build_machine(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<BuildMachine, ApplicationError> {
        self.store.delete_build_machine(author).await?;
        self.apply_build_machine(None).await?;
        self.build_machine().await
    }

    /// Updates the build machine requirement and applies the stored pair
    /// unless the file pins one. Uses the checked candidate when it matches,
    /// otherwise keeps a matching registration or registers the stored pair.
    /// A registration failure keeps the active machine or, without one,
    /// makes builds follow `build.unavailable`.
    ///
    /// # Errors
    /// Returns storage errors reading the saved machine.
    pub(crate) async fn apply_build_machine(
        &self,
        checked: Option<RemoteBuilder>,
    ) -> Result<(), piqueld_store::StoreError> {
        let data_dir = (self.configuration.as_ref()).map(|config| &config.daemon.server.data_dir);
        let read = self.store.build_machine();
        (self.builds)
            .try_apply(read, async |stored| {
                self.store.meet(Requirement::BuildMachine, stored.is_some());
                let builder = match (stored, checked, data_dir) {
                    (None, ..) => None,
                    (Some(stored), Some(checked), _) if *checked.remote() == stored => {
                        Some(checked)
                    }
                    (Some(stored), _, _)
                        if self
                            .build_machine
                            .registered()
                            .is_some_and(|builder| *builder.remote() == stored) =>
                    {
                        return;
                    }
                    (Some(stored), _, Some(data_dir)) => {
                        match RemoteBuilder::register(&stored, data_dir).await {
                            Ok(builder) => Some(builder),
                            Err(error) => {
                                log_error!(
                                    ERROR,
                                    error,
                                    "could not register the stored build machine"
                                );
                                if self.build_machine.registered().is_none() {
                                    self.build_machine.registration_failed(error);
                                }
                                return;
                            }
                        }
                    }
                    (Some(_), _, None) => return,
                };
                self.build_machine.replace(builder.map(Arc::new));
            })
            .await
    }
}
