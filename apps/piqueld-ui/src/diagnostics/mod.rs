//! Transport-independent logic of how the dashboard explains a failure:
//! where an operation's attempt stopped, and what its diagnostic says to do.

use piqueld_client::observability::{Diagnostic, EventFilter};
use piqueld_client::timeline::StepKey;
use piqueld_client::{Client, ClientError, EventKind, Operation, OperationState, Phase};

/// Why an operation's latest attempt failed, as its deployment's page and
/// its environment's overview say it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    /// The operation that failed.
    pub operation: String,
    /// The attempt that failed.
    pub attempt: u64,
    /// The step it stopped at, or the phase it stopped in before any step.
    place: Option<StepKey>,
    /// The stable code of the error.
    pub code: Option<String>,
    /// What went wrong.
    pub message: Option<String>,
}

impl Failure {
    /// The failure of `operation`'s latest attempt; `None` unless it failed.
    #[must_use]
    pub fn of(operation: &Operation) -> Option<Self> {
        (operation.state == OperationState::Failed).then(|| Self {
            operation: operation.id.clone(),
            attempt: operation.attempt,
            place: operation.phase.map(|phase| StepKey {
                phase,
                resource: operation.resource.clone(),
            }),
            code: operation.error_code.clone(),
            message: operation.error_message.clone(),
        })
    }

    /// Where the attempt stopped, such as "while planning" or "at Wait for
    /// service web"; `None` when it never reached a phase. What blocks a
    /// plan is in the message, so planning names no resource.
    #[must_use]
    pub fn place(&self) -> Option<String> {
        let place = self.place.as_ref()?;
        Some(match place.phase {
            Phase::Preparing => "while preparing".to_owned(),
            Phase::Planning => "while planning".to_owned(),
            Phase::FetchManifest
            | Phase::BuildGit
            | Phase::ResolveImage
            | Phase::RunJob
            | Phase::RemoveJobs
            | Phase::EnsureNetwork
            | Phase::EnsureVolume
            | Phase::EnsureService
            | Phase::WaitForService
            | Phase::WaitForServiceRemoval
            | Phase::RemoveService
            | Phase::RemoveNetwork
            | Phase::RetainVolume
            | Phase::DetachNetwork
            | Phase::WithdrawPorts
            | Phase::RemoveVolumes
            | Phase::RemoveSecrets
            | Phase::Routing
            | Phase::Observation
            | Phase::EnsureSwarm
            | Phase::RemoveImage
            | Phase::DeleteRegistryImage
            | Phase::IngressCreateNetwork
            | Phase::IngressRemoveNetwork
            | Phase::IngressStartGateway
            | Phase::IngressStopGateway
            | Phase::IngressRemoveContainer
            | Phase::IngressPullImage
            | Phase::IngressReplaceGateway
            | Phase::IngressStartTunnel
            | Phase::IngressStartTailnet
            | Phase::IngressRecoverGateway
            | Phase::IngressConfigureRoutes
            | Phase::IngressDnsCreate
            | Phase::IngressDnsUpdate
            | Phase::IngressDnsDelete
            | Phase::IngressTailnetServiceCreate
            | Phase::IngressTailnetServiceUpdate
            | Phase::IngressTailnetServiceDelete
            | Phase::IngressCertificateIssue
            | Phase::IngressCertificateRenew
            | Phase::IngressCertificateDelete
            | Phase::IngressCertificateChallengeDelete => format!("at {place}"),
        })
    }

    /// The failure in a line, such as "Attempt 3 failed while planning".
    #[must_use]
    pub fn title(&self) -> String {
        let place = self.place().map(|place| format!(" {place}"));
        format!(
            "Attempt {} failed{}",
            self.attempt,
            place.unwrap_or_default()
        )
    }

    /// The diagnostic the attempt's `operation_failed` event recorded, read
    /// with `client`; `None` once history no longer holds the event.
    ///
    /// # Errors
    /// Returns transport, decoding or API errors, such as lacking
    /// `events:read`.
    pub async fn diagnostic(&self, client: &Client) -> Result<Option<Diagnostic>, ClientError> {
        let filter = EventFilter {
            operation_id: Some(self.operation.clone()),
            attempt: Some(self.attempt),
            kind: Some(EventKind::OperationFailed.as_str().to_owned()),
            descending: true,
            ..EventFilter::default()
        };
        let page = client.filtered_events(&filter, None, 1).await?;
        Ok(page.items.into_iter().find_map(|event| event.diagnostic))
    }
}

/// What a diagnostic tells its reader to do.
pub trait Advice {
    /// Its next action, then whether piqueld recovers from it on its own.
    fn advice(&self) -> String;
}

impl Advice for Diagnostic {
    fn advice(&self) -> String {
        let outlook = if self.retryable {
            "piqueld retries this on its own."
        } else {
            "It will not recover on its own."
        };
        format!("{} {outlook}", self.next_action)
    }
}

#[cfg(test)]
mod tests;
