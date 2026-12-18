//! Host TCP ports granted to environments, whose services then publish them.
use super::{Store, StoreError, acceptance::Accepted};
use piqueld_core::api::{DiagnosticView, RESERVED_PORTS};
use piqueld_core::{EnvironmentId, EventKind, PlanDiagnostic, ResolvedApplication};
use sqlx::SqliteConnection;
use std::collections::BTreeSet;
use std::num::NonZeroU16;

/// A host port no environment may be granted now.
#[derive(Debug, thiserror::Error)]
pub enum PortConflict {
    /// piqueld, its gateway or Docker Swarm needs the port.
    #[error("host port {port} is reserved for piqueld's gateway or Docker Swarm")]
    Reserved {
        /// The reserved port.
        port: u16,
    },
    /// Another environment holds the port.
    #[error("host port {port} is granted to environment {environment}; revoke it there first")]
    Taken {
        /// The port asked for.
        port: u16,
        /// The environment holding it.
        environment: EnvironmentId,
    },
}

impl Store {
    /// The host ports environment `id` is granted, and not being deleted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn granted_ports(&self, id: &EnvironmentId) -> Result<BTreeSet<u16>, StoreError> {
        let id = id.as_str();
        sqlx::query_scalar!(
            r#"SELECT p.port AS "port!: i64" FROM published_ports p JOIN environments e ON e.id=p.environment_id JOIN applications a ON a.id=e.application_id WHERE p.environment_id=?1 AND e.delete_intent=0 AND a.delete_intent=0 ORDER BY p.port"#,
            id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|port| u16::try_from(port).map_err(StoreError::corrupt))
        .collect()
    }

    /// Grants environment `id` exactly `ports` and responds with it,
    /// recording `environment_ports_changed` when that changes them.
    /// Previews are never granted ports: they are `NotFound`. Nothing it
    /// deploys changes, so the application revision stays.
    ///
    /// # Errors
    /// Refuses a reserved port, or one another environment holds, with
    /// [`PortConflict`], and an environment being deleted as `Busy`.
    pub(super) async fn set_ports_on(
        tx: &mut SqliteConnection,
        id: EnvironmentId,
        ports: BTreeSet<NonZeroU16>,
        now: i64,
    ) -> Result<Accepted, StoreError> {
        let environment = Self::checked_environment_on(tx, &id, None).await?;
        if environment.delete_intent() {
            return Err(StoreError::Busy);
        }
        let ports = ports
            .into_iter()
            .map(NonZeroU16::get)
            .collect::<BTreeSet<_>>();
        if let Some(&port) = ports.iter().find(|port| RESERVED_PORTS.contains(port)) {
            return Err(PortConflict::Reserved { port }.into());
        }
        let row = id.as_str();
        let current = sqlx::query_scalar!(
            r#"SELECT port AS "port!: i64" FROM published_ports WHERE environment_id=?1"#,
            row
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|port| u16::try_from(port).map_err(StoreError::corrupt))
        .collect::<Result<BTreeSet<_>, _>>()?;
        let changed = current != ports;
        if changed {
            for &port in &ports {
                let value = i64::from(port);
                let holder = sqlx::query_scalar!(
                    r#"SELECT environment_id AS "environment_id!" FROM published_ports WHERE port=?1 AND environment_id<>?2"#,
                    value,
                    row
                )
                .fetch_optional(&mut *tx)
                .await
                .map_err(StoreError::database)?;
                if let Some(holder) = holder {
                    return Err(PortConflict::Taken {
                        port,
                        environment: EnvironmentId::parse(holder).map_err(StoreError::corrupt)?,
                    }
                    .into());
                }
            }
            sqlx::query!("DELETE FROM published_ports WHERE environment_id=?1", row)
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
            for &port in &ports {
                let value = i64::from(port);
                sqlx::query!(
                    "INSERT INTO published_ports(port,environment_id) VALUES(?1,?2)",
                    value,
                    row
                )
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
            }
            sqlx::query!(
                "UPDATE environments SET updated_at_ms=?1 WHERE id=?2",
                now,
                row
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            let name = &environment.environment.name;
            let message = if ports.is_empty() {
                format!("environment {name} is granted no host ports")
            } else {
                let list = ports
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("environment {name} is granted host ports {list}")
            };
            Self::environment_event_on(tx, row, EventKind::EnvironmentPortsChanged, &message, now)
                .await?;
        }
        Ok(Self::environment_accepted(tx, id).await?.changing(changed))
    }

    /// Warns deployment `operation_id` with `port_not_granted`, once per
    /// port, for each host port `target` declares that its environment isn't
    /// granted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn warn_ungranted_ports(
        &self,
        operation_id: &str,
        target: &ResolvedApplication,
    ) -> Result<(), StoreError> {
        let granted = self.granted_ports(&target.id).await?;
        for (service, port) in target.declared_ports() {
            let published = port.published.get();
            if granted.contains(&published) {
                continue;
            }
            let warning = DiagnosticView::from(PlanDiagnostic::port_not_granted(
                service.as_str(),
                published,
            ));
            let json = serde_json::to_string(&warning).map_err(StoreError::corrupt)?;
            let (code, message) = (warning.code.as_str(), warning.message.as_str());
            self.write(sqlx::query!(
                "UPDATE deployments SET warnings_json=json_insert(warnings_json,'$[#]',json(?1)) WHERE id=?2 AND NOT EXISTS (SELECT 1 FROM json_each(warnings_json) WHERE json_extract(value,'$.code')=?3 AND json_extract(value,'$.message')=?4)",
                json,
                operation_id,
                code,
                message
            ))
            .await
            .map_err(StoreError::database)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::template;
    use crate::{Actor, Mutation, PortConflict, Store, StoreError};
    use piqueld_core::EnvironmentId;
    use std::num::NonZeroU16;

    /// Grants environment `id` exactly `ports`.
    async fn grant(store: &Store, id: &EnvironmentId, ports: &[u16]) -> Result<(), StoreError> {
        let mutation = Mutation::SetPorts {
            id: id.clone(),
            ports: ports.iter().copied().filter_map(NonZeroU16::new).collect(),
        };
        store
            .accept(Actor::Daemon, mutation, None, false, None)
            .await
            .map(drop)
    }

    #[tokio::test]
    async fn a_port_belongs_to_one_environment_and_reserved_ports_to_none() {
        let (_temp, store) = Store::temporary().await;
        let saved = store
            .save_template(
                template(
                    "mail",
                    "[spec.environments.production]\n[spec.environments.staging]\n[[spec.services]]\nname='smtp'\nports=[{published=25}]\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'\n",
                ),
                false,
            )
            .await;
        let environments = store
            .environments(&saved.application_id)
            .await
            .expect("environments succeeds");
        let (production, staging) = (&environments[0].id, &environments[1].id);

        grant(&store, production, &[25, 587])
            .await
            .expect("free ports are granted");
        assert_eq!(
            store
                .granted_ports(production)
                .await
                .expect("ports are read"),
            [25, 587].into()
        );
        assert!(matches!(
            grant(&store, staging, &[2525, 587]).await,
            Err(StoreError::Port(PortConflict::Taken { port: 587, ref environment })) if environment == production
        ));
        assert!(matches!(
            grant(&store, staging, &[443]).await,
            Err(StoreError::Port(PortConflict::Reserved { port: 443 }))
        ));
        assert!(
            store
                .granted_ports(staging)
                .await
                .expect("ports are read")
                .is_empty(),
            "a refused grant changes nothing"
        );

        grant(&store, production, &[])
            .await
            .expect("revoking succeeds");
        grant(&store, staging, &[587])
            .await
            .expect("a revoked port is free again");
    }
}
