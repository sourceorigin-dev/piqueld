//! Keeps link networks and host ports to what is granted now, whatever
//! state the environments they serve are in.

use super::{Controller, DockerApi, DockerError, OperationError, StoreError};
use piqueld_core::Phase;
use piqueld_core::{EnvironmentId, ObservedApplication, resource::APPLICATION_LABEL};

impl<D: DockerApi> Controller<D> {
    /// Keeps `id`'s link networks ([`Self::enforce_links`]), host ports
    /// ([`Self::enforce_ports`]) and telemetry sockets
    /// ([`Self::enforce_telemetry`]) to what it is granted now. Each runs
    /// even when an earlier one fails. Resolves to whether a host port was
    /// withdrawn, whatever failed, and the first failure.
    pub(super) async fn enforce_grants(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        observed: &ObservedApplication,
    ) -> (bool, Result<(), OperationError>) {
        let links = Box::pin(self.enforce_links(id, operation_id, observed)).await;
        let (withdrew, ports) = Box::pin(self.enforce_ports(id, operation_id)).await;
        let telemetry = Box::pin(self.enforce_telemetry(id)).await;
        (withdrew, links.and(ports).and(telemetry))
    }

    /// Stops `id`'s services publishing the host ports it is no longer
    /// granted, without waiting for a rollout: a failed deployment never
    /// keeps a revoked port open. Holds the mutation lock throughout, and
    /// reads the grants and observes the services under it, so no publish
    /// falls between them and the withdrawal. Each service
    /// is tried even when an earlier one fails; the first failure is
    /// returned. Runs on full scans and as an environment's deletion ends.
    /// Each change is journaled under `operation_id`. Resolves to whether
    /// Docker withdrew a port, even when another withdrawal or its journal
    /// entry failed, and the first failure.
    async fn enforce_ports(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
    ) -> (bool, Result<(), OperationError>) {
        let ownership = self.ownership_labels(id);
        let _guard = self.mutations.lock().await;
        let mut withdrew = false;
        let result = async {
            let granted = self.store.granted_ports(id).await?;
            let observed = self.docker.observe(id).await?;
            let mut withdrawn = Ok(());
            for service in observed.revoked_ports(self.store.instance_id(), id, &granted) {
                let result = self
                    .journaled(operation_id, Phase::WithdrawPorts, Some(service), async {
                        self.docker
                            .withdraw_ports(service, &granted, &ownership)
                            .await?;
                        withdrew = true;
                        Ok(())
                    })
                    .await;
                withdrawn = withdrawn.and(result);
            }
            withdrawn
        }
        .await;
        (withdrew, result)
    }

    /// Detaches `id`'s services from the link networks its links no longer
    /// grant them, then removes the unused link networks of importers since
    /// deleted, as `observed` shows them. Neither waits for a rollout: an
    /// unrelated failing service or a running deployment never keeps a
    /// revoked link open, nor does an exporter hold up an importer's deletion.
    /// Runs on full scans and as an environment's deletion ends. Each change
    /// is journaled under `operation_id`.
    async fn enforce_links(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        observed: &ObservedApplication,
    ) -> Result<(), OperationError> {
        let environment = match self.store.get(id).await {
            Err(StoreError::NotFound) => return Ok(()),
            environment => environment?,
        };
        let mut granted = Vec::new();
        if !environment.delete_intent() {
            let stopped = self.store.is_stopped(id).await?;
            let prepared = self
                .rolling_out(
                    &self.store.operation(operation_id).await?,
                    observed,
                    stopped,
                )
                .await?;
            for target in environment.resolved.into_iter().chain(prepared) {
                granted.push(self.store.with_links(target, observed).await?);
            }
        }
        let instance = self.store.instance_id();
        let ownership = self.ownership_labels(id);
        for (service, network) in observed.revoked_links(instance, id, &granted) {
            self.journaled_grant_change(operation_id, Phase::DetachNetwork, service, || {
                self.docker.detach_network(service, network, &ownership)
            })
            .await?;
        }
        for network in observed
            .linked_networks
            .iter()
            .filter(|network| !network.in_use)
        {
            let Some(importer) = network
                .labels
                .get(APPLICATION_LABEL)
                .and_then(|importer| EnvironmentId::parse(importer.clone()).ok())
                .filter(|importer| network.is_owned_by(instance, importer))
            else {
                continue;
            };
            if !matches!(self.store.get(&importer).await, Err(StoreError::NotFound)) {
                continue;
            }
            let ownership = self.ownership_labels(&importer);
            self.journaled_grant_change(operation_id, Phase::RemoveNetwork, &network.name, || {
                self.docker.remove_network(&network.name, &ownership)
            })
            .await?;
        }
        Ok(())
    }

    /// Removes environment `id`'s telemetry socket directories no service
    /// mounts but its receiving service while granted: a revoked or deleted
    /// environment's, once the next repair unmounts them, and a renamed
    /// receiver's, once its old service is removed. Export to them stopped
    /// as soon as they stopped being the receiver. Holds the mutation lock
    /// and observes afresh, so no mount lands between the observation and
    /// the removal. Runs on full scans and as an environment's deletion ends.
    async fn enforce_telemetry(&self, id: &EnvironmentId) -> Result<(), OperationError> {
        let Some(sockets) = self.sockets.as_ref().filter(|sockets| sockets.exists(id)) else {
            return Ok(());
        };
        let receiver = self.store.telemetry_receiver(id).await?;
        if !sockets.stale(id, receiver.as_ref()) {
            return Ok(());
        }
        let _mutations = self.mutations.lock().await;
        let observed = self.docker.observe(id).await?;
        let mounts: Vec<_> = observed
            .services
            .into_iter()
            .filter_map(|service| service.telemetry)
            .collect();
        sockets.remove_unmounted(id, &mounts);
        Ok(())
    }

    /// Runs `change` under the mutation lock as a journaled `action` on
    /// `resource`.
    async fn journaled_grant_change<F: Future<Output = Result<(), DockerError>>>(
        &self,
        operation_id: &str,
        action: Phase,
        resource: &str,
        change: impl FnOnce() -> F,
    ) -> Result<(), OperationError> {
        let _guard = self.mutations.lock().await;
        self.journaled(operation_id, action, Some(resource), async {
            Ok(change().await?)
        })
        .await
    }
}
