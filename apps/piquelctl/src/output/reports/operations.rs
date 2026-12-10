//! Reports about what the daemon did: operations, deployments, builds, logs, events and deletions.

use crate::deployments::Deployed;
use piqueld_client::{
    AcceptedOperation, ApplicationLogs, BuildLogPage, BuildRecord, DeletedApplication, Event,
    LogRecord, Operation, OperationState, Page, Phase, SavedApplication, observability::Timestamp,
    system::BuiltOn,
};
use serde::Serialize;

report!(Deployed, self, out, {
    out.line(format_args!(
        "Deployment {} of {} is ready",
        self.deployment_id, self.slug
    ))?;
    out.urls(self.urls.iter().flatten())
});

/// A deploy accepted with `--no-wait`: the accepted operation's fields, and
/// the deployment's.
#[derive(Serialize)]
pub(crate) struct AcceptedDeploymentReport {
    /// The application generation the accepted operation carries.
    pub(crate) generation: u64,
    /// The deployment.
    #[serde(flatten)]
    pub(crate) deployed: Deployed,
}
report!(AcceptedDeploymentReport, self, out, {
    out.line(format_args!(
        "Accepted operation {} for environment {}",
        self.deployed.operation_id, self.deployed.environment_id
    ))
});

report!(ApplicationLogs, self, out, {
    for log in &self.items {
        log.render_human(out)?;
    }
    Ok(())
});

report!(LogRecord, self, out, {
    out.value(format_args!(
        "{} {} {} {} | ",
        self.timestamp, self.service, self.task_id, self.stream
    ))?;
    out.log_text(&self.message)?;
    out.blank()
});

report!(BuildLogPage, self, out, {
    let text = self
        .items
        .iter()
        .map(|chunk| chunk.text.as_str())
        .collect::<String>();
    out.log_text(&LogRecord::clean_message(&text))
});

report!(Page<BuildRecord>, self, out, {
    for build in &self.items {
        let subject = build.job.as_ref().map_or_else(
            || build.service.clone(),
            |job| format!("job {job} ({})", build.service),
        );
        let provenance = build.provenance.as_ref();
        let builder = provenance
            .and_then(|provenance| provenance.builder.as_ref())
            .map_or_else(String::new, |builder| format!(" {builder}"));
        let platform = provenance.map_or_else(String::new, |provenance| {
            format!(" ({})", provenance.platform)
        });
        let origin = match (build.reused_build, build.built_on) {
            (Some(earlier), _) => format!("  reused #{earlier}"),
            (None, Some(BuiltOn::BuildMachine)) => {
                format!("  on the build machine{builder}{platform}")
            }
            (None, Some(BuiltOn::Host)) => format!("  on the host{platform}"),
            (None, None) => String::new(),
        };
        out.line(format_args!(
            "{}  {}  {}  {}  {}{origin}",
            build.id,
            build.environment_id,
            subject,
            build.state,
            Timestamp(build.started_at_ms)
        ))?;
        for image in provenance
            .iter()
            .flat_map(|provenance| &provenance.base_images)
        {
            out.line(format_args!("    from {image}"))?;
        }
    }
    out.next_cursor(self.next_cursor.as_deref())
});

/// `attempts` result: one page of a deployment's attempts, newest first. Its
/// JSON is the page; every attempt's `id` is the deployment's.
pub(crate) struct AttemptsReport {
    /// The deployment's ID.
    pub(crate) deployment: String,
    /// One page of the deployment's attempts.
    pub(crate) page: Page<Operation>,
}
report!(AttemptsReport as Page<Operation> = page, self, out, {
    out.label("Deployment", &self.deployment)?;
    out.table(
        &self.page.items,
        "No attempts yet.",
        ["Attempt", "State", "Outcome", "Updated"],
        |attempt| {
            [
                attempt.attempt.to_string(),
                attempt.state.to_string(),
                attempt.failure(),
                Timestamp(attempt.updated_at_ms).to_string(),
            ]
        },
    )?;
    out.next_cursor(self.page.next_cursor.as_deref())
});

/// Name of a deleted secret, notification destination or DNS provider.
#[derive(Serialize)]
pub(crate) struct NameDeletionReport<'a> {
    /// The name that was deleted.
    pub(crate) deleted: &'a str,
}
report!(NameDeletionReport<'_>, self, out, {
    out.line(format_args!("Deleted {}.", self.deleted))
});

report!(Page<Event>, self, out, {
    for event in &self.items {
        out.line(format_args!(
            "{}  {}  {}  {}  attempt {}  {} {} {} {}{}",
            event.id,
            Timestamp(event.created_at_ms),
            event.kind,
            event.operation_id.as_deref().unwrap_or("-"),
            event.attempt.map_or_else(|| "-".into(), |v| v.to_string()),
            event.phase.map_or("", Phase::as_str),
            event.resource.as_deref().unwrap_or(""),
            event.error_code.as_deref().unwrap_or(""),
            event.message.as_deref().unwrap_or(""),
            event
                .actor
                .as_ref()
                .map_or_else(String::new, |actor| format!("  by {actor}"))
        ))?;
    }
    out.next_cursor(self.next_cursor.as_deref())
});

report!(Operation, self, out, {
    out.label("Operation", &self.id)?;
    out.label("  State", self.state)?;
    out.label("  Environment", &self.environment_id)?;
    if let Some(phase) = self.phase {
        out.label("  Phase", phase.as_str().replace('_', " "))?;
    }
    if let Some(resource) = &self.resource {
        out.label("  Resource", resource)?;
    }
    Ok(())
});

report!(SavedApplication, self, out, {
    if let Some(id) = &self.operation_id {
        out.line(format_args!(
            "Accepted deployment {id} for application {}",
            self.application_id
        ))?;
    } else {
        out.line(format_args!(
            "Saved application {} (configuration revision {}). Not deployed.",
            self.application_id, self.generation
        ))?;
    }
    out.deletions(&self.deletions)
});

report!(AcceptedOperation, self, out, {
    out.line(format_args!(
        "Accepted operation {} for environment {}",
        self.operation_id, self.environment_id
    ))
});

/// Save followed by an awaited deployment; renders like the finished operation.
#[derive(Serialize)]
pub(crate) struct SavedDeploymentReport<'a> {
    /// The saved application.
    pub(crate) saved: &'a SavedApplication,
    /// The first deployment's outcome and operation.
    pub(crate) outcome: OperationState,
    /// The first deployment's operation.
    pub(crate) operation: &'a Operation,
    /// Every deployment, one per environment that builds.
    pub(crate) operations: &'a [Operation],
}
report!(SavedDeploymentReport<'_>, self, out, {
    for (index, operation) in self.operations.iter().enumerate() {
        if index > 0 {
            out.blank()?;
        }
        operation.render_human(out)?;
    }
    out.deletions(&self.saved.deletions)
});

/// Accepted reconcile/deploy followed by its awaited outcome and the
/// deployment's fields; renders like the operation, with its URLs.
#[derive(Serialize)]
pub(crate) struct OperationOutcomeReport<'a> {
    /// The operation the daemon accepted.
    pub(crate) accepted: &'a AcceptedOperation,
    /// The operation once it ended.
    pub(crate) operation: Operation,
    /// The deployment.
    #[serde(flatten)]
    pub(crate) deployed: Deployed,
}
report!(OperationOutcomeReport<'_>, self, out, {
    self.operation.render_human(out)?;
    out.urls(self.deployed.urls.iter().flatten())
});

/// Environment or preview deletion result. `outcome` is present only after
/// waiting. Environments detach their volumes, keeping them; previews
/// remove theirs.
#[derive(Serialize)]
pub(crate) struct DeletionReport<'a> {
    /// The deletion operation the daemon accepted.
    accepted: &'a AcceptedOperation,
    /// `Some("deleted")` once the environment is gone; omitted with `--no-wait`.
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<&'static str>,
    /// Whether the volumes were kept; false once a preview's are removed.
    volumes_retained: bool,
}
impl<'a> DeletionReport<'a> {
    /// Deletion accepted but not awaited.
    pub(crate) fn accepted(accepted: &'a AcceptedOperation) -> Self {
        Self {
            accepted,
            outcome: None,
            volumes_retained: true,
        }
    }
    /// Deletion awaited until the environment disappeared.
    pub(crate) fn completed(accepted: &'a AcceptedOperation) -> Self {
        Self {
            outcome: Some("deleted"),
            ..Self::accepted(accepted)
        }
    }

    /// The deletion of a preview, which removes its volumes too.
    pub(crate) const fn removing_volumes(mut self) -> Self {
        self.volumes_retained = false;
        self
    }
}
report!(DeletionReport<'_>, self, out, {
    let (noun, volumes) = match (self.volumes_retained, self.outcome) {
        (true, _) => ("Environment", "its volumes detached and kept"),
        (false, Some(_)) => ("Preview", "its volumes removed"),
        (false, None) => ("Preview", "its volumes will be removed"),
    };
    if self.outcome.is_some() {
        out.line(format_args!(
            "{noun} {} deleted ({volumes})",
            self.accepted.environment_id
        ))
    } else {
        out.line(format_args!(
            "Accepted operation {} ({volumes})",
            self.accepted.operation_id
        ))
    }
});

/// Application deletion result. `outcome` is present only after waiting;
/// environments detach their volumes, keeping them; previews remove theirs.
#[derive(Serialize)]
pub(crate) struct ApplicationDeletionReport<'a> {
    /// The application that was deleted.
    deleted: &'a DeletedApplication,
    /// `Some("deleted")` once the application is gone; omitted with `--no-wait`.
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<&'static str>,
    /// Always true: environments' volumes are detached and kept. Previews'
    /// volumes are removed regardless.
    volumes_retained: bool,
}
impl<'a> ApplicationDeletionReport<'a> {
    /// Deletion accepted but not awaited.
    pub(crate) fn accepted(deleted: &'a DeletedApplication) -> Self {
        Self {
            deleted,
            outcome: None,
            volumes_retained: true,
        }
    }
    /// Deletion awaited until the application disappeared.
    pub(crate) fn completed(deleted: &'a DeletedApplication) -> Self {
        Self {
            outcome: Some("deleted"),
            ..Self::accepted(deleted)
        }
    }
}
report!(ApplicationDeletionReport<'_>, self, out, {
    if self.outcome.is_some() {
        return out.line(format_args!(
            "Application {} deleted (environments' volumes detached and kept)",
            self.deleted.application_id
        ));
    }
    for operation in &self.deleted.operations {
        out.line(format_args!(
            "Accepted operation {} for {} (environments' volumes detached and kept)",
            operation.operation_id, operation.environment_id
        ))?;
    }
    Ok(())
});
