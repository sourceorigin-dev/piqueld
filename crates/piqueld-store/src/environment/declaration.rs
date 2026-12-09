//! Environments the manifest manages (see `piqueld_core::manifest::declaration`):
//! converging an application's environments to the ones its manifest
//! declares, and refusing imperative changes to declared ones.
use crate::EnvironmentError;
use crate::{Store, StoreError, environment::SourceWrite};
use piqueld_core::manifest::{
    ApplicationSpec, ApplicationTemplate, Declaration, DeclaredSource, EnvironmentChange,
    EnvironmentConfig,
};
use piqueld_core::{
    ApplicationId, EnvironmentId, EnvironmentName, EnvironmentSource, PromotedFrom,
    api::{AcceptedOperation, EnvironmentView},
};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;

impl Store {
    /// Refuses to create or delete environment `name` while `application`'s
    /// saved manifest declares it: its `[spec.environments.<name>]` block
    /// decides whether it exists.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(super) fn check_undeclared(
        application: &ApplicationTemplate,
        name: &EnvironmentName,
    ) -> Result<(), StoreError> {
        Self::check_declared_by(application, name, |_| true)
    }

    /// Refuses to change the source or sync of environment `name` while its
    /// block in `application`'s saved manifest sets them (see
    /// `EnvironmentConfig::sets_source`).
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) fn check_source_undeclared(
        application: &ApplicationTemplate,
        name: &EnvironmentName,
    ) -> Result<(), StoreError> {
        Self::check_declared_by(application, name, EnvironmentConfig::sets_source)
    }

    /// `EnvironmentError::Declared` when `name`'s block in `application`'s saved
    /// manifest is `declares`.
    fn check_declared_by(
        application: &ApplicationTemplate,
        name: &EnvironmentName,
        declares: impl Fn(&EnvironmentConfig) -> bool,
    ) -> Result<(), StoreError> {
        if application
            .spec()
            .environments
            .get(name.as_str())
            .is_some_and(declares)
        {
            return Err(StoreError::Environment(EnvironmentError::Declared {
                environment: name.clone(),
            }));
        }
        Ok(())
    }

    /// Converges `application`'s environments to `declarations` (see
    /// [`EnvironmentChange::between`]): creates missing ones, not deployed, and
    /// changes the source and sync of the others, deploying nothing. Environments
    /// no longer declared are left alone; a change that can't apply yet waits for
    /// the next convergence. Never advances the application revision; returns
    /// whether it changed the source of an environment with a deployment in
    /// progress, for which the caller must (see `write_source_on`).
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn converge_environments_on(
        tx: &mut SqliteConnection,
        application: &ApplicationId,
        declarations: &[Declaration],
        accepting: Option<&EnvironmentId>,
        now: i64,
    ) -> Result<bool, StoreError> {
        let mut deploying = false;
        let environments = Self::environments_on(tx, application.as_str()).await?;
        let mut live = environments
            .iter()
            .filter(|environment| !environment.delete_intent)
            .map(|environment| (environment.name.clone(), environment.id.clone()))
            .collect::<BTreeMap<_, _>>();
        for change in EnvironmentChange::between(declarations, &environments) {
            match change {
                EnvironmentChange::Create {
                    environment,
                    source,
                    sync,
                } => {
                    let Some(source) = Self::declared_source(&live, &source) else {
                        continue;
                    };
                    if Self::named(&environments, &environment).is_some() {
                        continue;
                    }
                    let id =
                        EnvironmentId::parse(crate::new_id("env")).map_err(StoreError::corrupt)?;
                    Self::insert_environment_on(
                        tx,
                        application,
                        (&id, &environment),
                        &source,
                        sync,
                        now,
                    )
                    .await?;
                    live.insert(environment, id);
                }
                EnvironmentChange::Source {
                    environment, to, ..
                } => {
                    let Some(source) = Self::declared_source(&live, &to) else {
                        continue;
                    };
                    let current = Self::live_on(tx, &live, &environment).await?;
                    if let Some(from) = source.promoted_from() {
                        match Self::check_promotion_source_on(
                            tx,
                            application,
                            (current.id(), &environment),
                            from,
                        )
                        .await
                        {
                            Err(StoreError::Promotion(crate::PromotionError::Cycle { .. })) => {
                                continue;
                            }
                            checked => checked?,
                        }
                    }
                    let accepting = accepting == Some(current.id());
                    match Self::write_source_on(tx, &current, source, accepting, now).await {
                        Err(StoreError::Busy) => {}
                        written => {
                            deploying |= written? == SourceWrite::Changed { deploying: true };
                        }
                    }
                }
                EnvironmentChange::Sync { environment, sync } => {
                    let current = Self::live_on(tx, &live, &environment).await?;
                    Self::write_sync_on(tx, &current.environment, sync, now).await?;
                }
                EnvironmentChange::Undeclared { .. } | EnvironmentChange::Delete { .. } => {}
            }
        }
        Ok(deploying)
    }

    /// Requests the deletion of each environment in `confirmed`, whose block
    /// `saved` has and `application`, which replaces it, removes: a name
    /// `application` declares fails with `EnvironmentError::Declared`, one no
    /// live environment has with `EnvironmentError::Unknown`, and any other
    /// with `EnvironmentError::NotRemoved`. Refused while a remaining
    /// environment promotes from one. The caller advances the revision.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn delete_removed_on(
        tx: &mut SqliteConnection,
        saved: Option<&ApplicationTemplate>,
        application: &ApplicationTemplate,
        mut confirmed: Vec<EnvironmentName>,
    ) -> Result<Vec<AcceptedOperation>, StoreError> {
        if confirmed.is_empty() {
            return Ok(Vec::new());
        }
        confirmed.sort();
        confirmed.dedup();
        let environments = Self::environments_on(tx, application.id().as_str()).await?;
        let removed = saved.map_or_else(Vec::new, |saved| {
            application
                .spec()
                .removed_environments(saved.spec(), &environments)
        });
        let mut deleted = Vec::with_capacity(confirmed.len());
        for name in confirmed {
            Self::check_undeclared(application, &name)?;
            let environment = environments
                .iter()
                .find(|environment| {
                    environment.name == name
                        && !environment.delete_intent
                        && environment.preview().is_none()
                })
                .ok_or_else(|| {
                    StoreError::Environment(EnvironmentError::Unknown {
                        environment: name.to_string(),
                    })
                })?;
            if !removed.contains(&name) {
                return Err(StoreError::Environment(EnvironmentError::NotRemoved {
                    environment: name,
                }));
            }
            deleted.push(Self::request_delete_on(tx, &environment.id).await?);
        }
        for operation in &deleted {
            Self::check_promotion_dependents_on(tx, &operation.environment_id).await?;
        }
        Ok(deleted.iter().map(AcceptedOperation::from).collect())
    }

    /// The source `declared` names, with its promotion source among `live`,
    /// or `None` while that is missing.
    fn declared_source(
        live: &BTreeMap<EnvironmentName, EnvironmentId>,
        declared: &DeclaredSource,
    ) -> Option<EnvironmentSource> {
        Some(match declared {
            DeclaredSource::Saved => EnvironmentSource::Saved,
            DeclaredSource::Branch(branch) => EnvironmentSource::Branch(branch.clone()),
            DeclaredSource::Promoted { from } => EnvironmentSource::Promoted(PromotedFrom {
                environment: live.get(from)?.clone(),
            }),
        })
    }

    /// The environment named `name` among `environments`, if any.
    fn named<'a>(
        environments: &'a [EnvironmentView],
        name: &EnvironmentName,
    ) -> Option<&'a EnvironmentView> {
        environments
            .iter()
            .find(|environment| environment.name == *name)
    }

    /// Reads the live environment named `name`.
    async fn live_on(
        tx: &mut SqliteConnection,
        live: &BTreeMap<EnvironmentName, EnvironmentId>,
        name: &EnvironmentName,
    ) -> Result<crate::StoredEnvironment, StoreError> {
        let id = live.get(name).ok_or(StoreError::NotFound)?;
        Self::existing_environment_on(tx, id.as_str()).await
    }

    /// Declares the environments an edit through the CLI or dashboard configures,
    /// which must exist already: a block for a name no environment has, or a name
    /// in `named`, fails with `EnvironmentError::Unknown`. An edit declaring the
    /// application's first environment declares every existing one too, with a
    /// block that leaves its source as it is. `before` is the saved manifest,
    /// `after` the edited one.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn declare_edited_on(
        tx: &mut SqliteConnection,
        application: &ApplicationId,
        before: &ApplicationSpec,
        after: &mut ApplicationSpec,
        named: Option<&str>,
    ) -> Result<(), StoreError> {
        let live = Self::environments_on(tx, application.as_str())
            .await?
            .into_iter()
            .filter(|environment| !environment.delete_intent)
            .map(|environment| environment.name.to_string())
            .collect::<Vec<_>>();
        if let Some(environment) = after
            .environments
            .keys()
            .map(String::as_str)
            .chain(named)
            .find(|name| {
                !before.environments.contains_key(*name) && !live.iter().any(|live| live == name)
            })
        {
            return Err(StoreError::Environment(EnvironmentError::Unknown {
                environment: environment.to_owned(),
            }));
        }
        if before.environments.is_empty() && !after.environments.is_empty() {
            for name in live {
                after.environments.entry(name).or_default();
            }
        }
        Ok(())
    }
}
