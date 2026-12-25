//! Transactional hostname ownership and the gateway's durable routing projection.
use super::{
    Actor, Store, StoreError, auth::access::scope_json, decode_json, decode_optional_json,
};
use piqueld_core::{
    EnvironmentId,
    access::{AppPermission, Scope},
    api::{AppsHostname, AppsNodeNameConflict, RouteStatus},
    manifest::{Hostname, RouteHostname, TailnetService, ValidatedRoute},
};
use sqlx::SqliteConnection;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// A granted TCP listener and the deployed service receiving its traffic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GatewayPort {
    /// Environment that owns the port.
    pub environment: EnvironmentId,
    /// Service declaring the listener.
    pub service: piqueld_core::ServiceName,
    /// Host port.
    pub published: std::num::NonZeroU16,
    /// Container port.
    pub target: std::num::NonZeroU16,
    /// Whether the backend expects the client address in a PROXY v2 header.
    pub proxy_protocol: bool,
}

type PortTargets = Vec<(
    piqueld_core::ServiceName,
    piqueld_core::manifest::ValidatedPublishedPort,
)>;

impl Store {
    /// Stores the TCP destinations of `target` when `ready`. Otherwise keeps
    /// the destinations in `previous` for ports still declared by `target`.
    /// Returns whether the stored destinations changed.
    ///
    /// # Errors
    /// Returns a storage or JSON encoding or decoding error.
    pub(super) async fn stage_ports_on(
        tx: &mut SqliteConnection,
        id: &str,
        target: &piqueld_core::ResolvedApplication,
        previous: &str,
        ready: bool,
    ) -> Result<bool, StoreError> {
        let ports: PortTargets = if ready {
            target
                .declared_ports()
                .map(|(service, port)| (service.clone(), port))
                .collect()
        } else {
            let mut ports: PortTargets = decode_json(previous)?;
            ports.retain(|(_, old)| {
                target
                    .declared_ports()
                    .any(|(_, new)| old.published == new.published)
            });
            ports
        };
        let json = serde_json::to_string(&ports).map_err(StoreError::corrupt)?;
        if previous != json {
            sqlx::query!(
                "UPDATE environments SET ready_ports_json=?1 WHERE id=?2",
                json,
                id
            )
            .execute(tx)
            .await
            .map_err(StoreError::database)?;
        }
        Ok(previous != json)
    }

    /// Returns the services whose ingress attachments a TCP cutover must retain.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn ready_tcp_services(
        &self,
        id: &EnvironmentId,
    ) -> Result<Vec<piqueld_core::ServiceName>, StoreError> {
        let id = id.as_str();
        let json = sqlx::query_scalar!("SELECT ready_ports_json FROM environments WHERE id=?1", id)
            .fetch_one(&self.pool)
            .await
            .map_err(StoreError::database)?;
        let ports: PortTargets = decode_json(&json)?;
        Ok(ports.into_iter().map(|(service, _)| service).collect())
    }

    /// Returns public TCP listeners from deployed targets and their current grants.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn gateway_ports(&self) -> Result<Vec<GatewayPort>, StoreError> {
        let rows = sqlx::query!(
            r#"SELECT e.id AS "id!", e.ready_ports_json AS "target!: String", json_group_array(p.port) AS "ports!: String"
               FROM published_ports p JOIN environments e ON e.id=p.environment_id
               JOIN applications a ON a.id=e.application_id
               WHERE e.kind<>'preview' AND e.stopped=0 AND e.delete_intent=0 AND a.delete_intent=0
               AND e.resolved_json IS NOT NULL GROUP BY e.id ORDER BY e.id"#
        ).fetch_all(&self.pool).await.map_err(StoreError::database)?;
        let mut listeners = Vec::new();
        for row in rows {
            let target: PortTargets = decode_json(&row.target)?;
            let granted: BTreeSet<u16> = decode_json(&row.ports)?;
            let environment = EnvironmentId::parse(row.id).map_err(StoreError::corrupt)?;
            for (service, port) in target {
                if granted.contains(&port.published.get())
                    && !piqueld_core::api::RESERVED_PORTS.contains(&port.published.get())
                {
                    listeners.push(GatewayPort {
                        environment: environment.clone(),
                        service,
                        published: port.published,
                        target: port.target,
                        proxy_protocol: port.proxy_protocol,
                    });
                }
            }
        }
        Ok(listeners)
    }
}

/// Why a public hostname could not be reserved.
#[derive(Debug, thiserror::Error)]
pub enum HostnameConflict {
    /// A public hostname belongs to another environment, another
    /// application's wildcard, or the installation.
    #[error(
        "hostname {hostname} is reserved by another environment, another application's wildcard, or this installation"
    )]
    Reserved {
        /// Conflicting canonical public hostname.
        hostname: String,
    },
    /// Another environment of the same application renders the same hostname.
    #[error(
        "hostname {hostname} is reserved by environment {environment} of this application; give each environment its own hostname, e.g. `hostname = \"${{{{ vars.domain }}}}\"` with a different `domain` per environment"
    )]
    Sibling {
        /// Conflicting canonical public hostname.
        hostname: String,
        /// Sibling environment holding the reservation.
        environment: piqueld_core::EnvironmentName,
    },
    /// Another environment of the same application, which its manifest
    /// declares environments without declaring, still reserves the hostname,
    /// such as the old environment of a renamed block.
    #[error(
        "hostname {hostname} is reserved by environment {environment} of this application, which the manifest no longer declares; save the manifest again confirming the deletion of {environment}, or, once the manifest is saved, delete it with `piquelctl env delete` and deploy again"
    )]
    UndeclaredSibling {
        /// Conflicting canonical public hostname.
        hostname: String,
        /// Sibling environment holding the reservation.
        environment: piqueld_core::EnvironmentName,
    },
    /// The hostname's Tailscale Service would take the apps node's name.
    #[error(
        "hostname {hostname} would give its Tailscale Service the name reserved for the apps node; choose another hostname, or rename the apps node: its name is the daemon setting ingress.apps_hostname, which the configuration file may pin"
    )]
    AppsNode {
        /// The route hostname refused.
        hostname: RouteHostname,
    },
    /// An installation hostname that an application route
    /// [overlaps](RouteHostname::overlaps).
    #[error("hostname {hostname} is in use by {route}")]
    Routed {
        /// The installation hostname refused.
        hostname: Hostname,
        /// The route it would take over.
        route: Box<RouteHolder>,
    },
}

/// The application route an installation hostname would take over, named
/// only to a caller who can read its application.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteHolder {
    /// A route of an application the caller can read.
    Visible {
        /// The route's hostname.
        route: RouteHostname,
        /// Its application.
        application: piqueld_core::ApplicationName,
        /// Its environment.
        environment: piqueld_core::EnvironmentName,
    },
    /// A route of an application the caller cannot read.
    Hidden,
}

impl std::fmt::Display for RouteHolder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Visible {
                route,
                application,
                environment,
            } => write!(
                formatter,
                "route {route} of application {application}, environment {environment}; remove or rename that route and deploy before using this hostname, or choose another"
            ),
            Self::Hidden => formatter.write_str(
                "a route of an application you cannot read; choose another hostname, or ask someone who can read every application to move that route",
            ),
        }
    }
}

/// Routes the gateway serves, keyed by owning environment in a stable order.
pub type RoutingTable = BTreeMap<EnvironmentId, Vec<ValidatedRoute>>;

/// What the routing tables say about one route hostname, which its DNS
/// records follow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HostnameRoutes {
    /// The route the gateway last acknowledged for this name.
    pub applied: Option<ValidatedRoute>,
    /// Whether a route in the [`Store::routing_table`] names it.
    pub desired: bool,
    /// Whether piqueld manages its DNS records ([`Store::dns_records`]).
    pub tracked: bool,
}

/// The hostnames reserved for the installation itself, which no route
/// claims.
struct InstallationHostnames(Vec<Hostname>);

impl InstallationHostnames {
    /// Whether `hostname` is one of them or a subdomain of one.
    fn reserves(&self, hostname: &RouteHostname) -> bool {
        self.0.iter().any(|domain| hostname.is_within(domain))
    }
}

/// A DNS-01 challenge TXT record piqueld creates, saved before it exists and
/// kept until it is deleted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AcmeChallenge {
    /// Record name, `_acme-challenge.<domain>`.
    pub name: String,
    /// Name of the zone holding it.
    pub zone: Hostname,
    /// TXT value, which finds the record when its ID is unknown.
    pub value: String,
    /// The provider's ID for the record, once it is created.
    pub record_id: Option<String>,
}

impl AcmeChallenge {
    /// A stored `acme_challenges` row.
    fn read(
        name: String,
        zone: &str,
        value: String,
        record_id: Option<String>,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            name,
            zone: Hostname::parse(zone).map_err(StoreError::corrupt)?,
            value,
            record_id,
        })
    }
}

impl Store {
    /// Finalizes writes to application intent, deployment inputs/targets, or
    /// gateway state, given the environments whose hostnames they may change.
    /// Refresh ownership from the final transaction state before committing, so a
    /// hostname conflict rolls back the mutation, events, and replay receipt together.
    /// Write helpers must leave this to their transaction owner rather than checking
    /// intermediate state (a save can also replace the pending deployment).
    pub(super) async fn commit_environment_changes<'a>(
        &self,
        mut tx: crate::WriteTransaction<'_>,
        environments: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), StoreError> {
        for id in environments {
            self.reserve_hostnames_on(&mut tx, id).await?;
        }
        tx.commit().await.map_err(StoreError::database)
    }

    /// Replaces the hostnames the installation serves itself. Routes may not
    /// claim them or their subdomains. Returns route hostnames saved before the
    /// reservation that now conflict; the gateway never publishes them.
    /// Existing reservations are reported rather than rejected, so a newly
    /// configured website hostname never fails daemon startup.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn reserve_installation_hostnames(
        &self,
        hostnames: &[Hostname],
    ) -> Result<Vec<RouteHostname>, StoreError> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query!("DELETE FROM installation_hostnames")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        for hostname in hostnames {
            let hostname = hostname.as_str();
            sqlx::query!(
                "INSERT INTO installation_hostnames(hostname) VALUES(?1)",
                hostname
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        let routed = sqlx::query_scalar!("SELECT hostname FROM hostname_reservations")
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        let installation = InstallationHostnames(hostnames.to_vec());
        let mut conflicts = Vec::new();
        for hostname in routed {
            let hostname = RouteHostname::parse(hostname).map_err(StoreError::corrupt)?;
            if installation.reserves(&hostname) {
                conflicts.push(hostname);
            }
        }
        Ok(conflicts)
    }

    /// Reserves `hostnames` for the installation until the next start
    /// replaces them with [`Self::reserve_installation_hostnames`]. Returns at
    /// the first one not yet reserved that an application route
    /// [overlaps](RouteHostname::overlaps), naming the route when `actor` can
    /// read its application, which a setup session never can; the caller rolls back the hostnames inserted
    /// before it.
    ///
    /// # Errors
    /// Returns [`HostnameConflict::Routed`] or a storage error.
    pub(crate) async fn claim_installation_hostnames_on(
        connection: &mut SqliteConnection,
        actor: Actor<'_>,
        hostnames: impl IntoIterator<Item = Hostname>,
    ) -> Result<(), StoreError> {
        let installation = Self::installation_hostnames(&mut *connection).await?;
        let routes = sqlx::query!(
            r#"SELECT r.hostname, r.environment_id, e.name AS "environment!", a.name AS "application!" FROM hostname_reservations r JOIN environments e ON e.id=r.environment_id JOIN applications a ON a.id=e.application_id ORDER BY r.hostname"#
        )
        .fetch_all(&mut *connection)
        .await
        .map_err(StoreError::database)?;
        for hostname in hostnames {
            let reserved = installation.0.contains(&hostname);
            for row in &routes {
                let route =
                    RouteHostname::parse(row.hostname.as_str()).map_err(StoreError::corrupt)?;
                if reserved || !route.overlaps(&hostname) {
                    continue;
                }
                let environment = EnvironmentId::parse(row.environment_id.as_str())
                    .map_err(StoreError::corrupt)?;
                let visible = match actor {
                    Actor::Setup => false,
                    actor => match actor
                        .require_on_environment(&mut *connection, AppPermission::Read, &environment)
                        .await
                    {
                        Ok(()) => true,
                        Err(StoreError::Denied(_)) => false,
                        Err(error) => return Err(error),
                    },
                };
                let route = if visible {
                    RouteHolder::Visible {
                        route,
                        application: piqueld_core::ApplicationName::parse(row.application.as_str())
                            .map_err(StoreError::corrupt)?,
                        environment: piqueld_core::EnvironmentName::parse(row.environment.as_str())
                            .map_err(StoreError::corrupt)?,
                    }
                } else {
                    RouteHolder::Hidden
                };
                return Err(HostnameConflict::Routed {
                    hostname,
                    route: Box::new(route),
                }
                .into());
            }
            let name = hostname.as_str();
            sqlx::query!(
                "INSERT OR IGNORE INTO installation_hostnames(hostname) VALUES(?1)",
                name
            )
            .execute(&mut *connection)
            .await
            .map_err(StoreError::database)?;
        }
        Ok(())
    }

    /// Whether `hostname` is exact and another application than the
    /// environment's reserves the wildcard matching it. Names that wildcard
    /// serves stay its own, so an exact route never takes them over.
    async fn under_foreign_wildcard(
        connection: &mut SqliteConnection,
        hostname: &RouteHostname,
        environment_id: &str,
    ) -> Result<bool, StoreError> {
        let Some(parent) = hostname
            .wildcard()
            .is_none()
            .then(|| hostname.domain().parent())
            .flatten()
        else {
            return Ok(false);
        };
        let wildcard = format!("*.{parent}");
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "covered!: bool" FROM hostname_reservations r JOIN environments owner ON owner.id=r.environment_id JOIN environments contender ON contender.id=?2 WHERE r.hostname=?1 AND owner.application_id<>contender.application_id"#,
            wildcard,
            environment_id
        )
        .fetch_optional(connection)
        .await
        .map_err(StoreError::database)?
        .is_some())
    }

    /// The hostnames reserved for the installation itself, which wildcard
    /// routes leave alone.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn reserved_hostnames(&self) -> Result<Vec<Hostname>, StoreError> {
        let mut db = self.pool.acquire().await.map_err(StoreError::database)?;
        Ok(Self::installation_hostnames(&mut db).await?.0)
    }

    /// Rejects `name` for the apps node while the Tailscale Service of a
    /// route has it, whether that route is saved, deploying or served.
    ///
    /// # Errors
    /// Returns [`AppsNodeNameConflict::Service`] or a storage error.
    pub async fn check_apps_routes(&self, name: &AppsHostname) -> Result<(), StoreError> {
        let mut db = self.pool.acquire().await.map_err(StoreError::database)?;
        Self::check_apps_routes_on(&mut db, name).await
    }

    /// [`Self::check_apps_routes`] on the caller's connection.
    pub(crate) async fn check_apps_routes_on(
        connection: &mut SqliteConnection,
        name: &AppsHostname,
    ) -> Result<(), StoreError> {
        let routed = sqlx::query_scalar!("SELECT hostname FROM hostname_reservations")
            .fetch_all(connection)
            .await
            .map_err(StoreError::database)?;
        for hostname in routed {
            let hostname = RouteHostname::parse(hostname).map_err(StoreError::corrupt)?;
            if hostname.takes_apps_name(name) {
                return Err(AppsNodeNameConflict::Service(name.clone()).into());
            }
        }
        Ok(())
    }

    /// Whether the Tailscale Service of `hostname` has the apps node's name,
    /// or the one it takes once the configuration file no longer pins it.
    fn takes_apps_name(&self, hostname: &RouteHostname) -> bool {
        [self.settings(), self.unpinned_settings()]
            .iter()
            .any(|settings| hostname.takes_apps_name(&settings.ingress.apps_hostname))
    }

    /// Loads the hostnames reserved for the installation itself, and the one
    /// a rollback of the pending dashboard move restores.
    async fn installation_hostnames(
        db: &mut SqliteConnection,
    ) -> Result<InstallationHostnames, StoreError> {
        let previous = Self::load_dashboard_move(&mut *db)
            .await?
            .and_then(|moved| moved.previous.website());
        sqlx::query_scalar!("SELECT hostname FROM installation_hostnames")
            .fetch_all(&mut *db)
            .await
            .map_err(StoreError::database)?
            .into_iter()
            .map(|hostname| Hostname::parse(hostname).map_err(StoreError::corrupt))
            .chain(previous.map(Ok))
            .collect::<Result<_, _>>()
            .map(InstallationHostnames)
    }

    /// Routes the gateway last accepted for an application; empty when none were
    /// ever acknowledged.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn applied_routes(
        &self,
        id: &EnvironmentId,
    ) -> Result<Vec<ValidatedRoute>, StoreError> {
        let id = id.as_str();
        let json = sqlx::query_scalar!(
            "SELECT applied_json FROM environment_routes WHERE environment_id=?1",
            id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?;
        decode_optional_json(json.as_deref()).map(Option::unwrap_or_default)
    }

    /// Whether the gateway may hold routes or TCP grants for this environment,
    /// including grants pending withdrawal during deletion.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn has_routes(&self, id: &EnvironmentId) -> Result<bool, StoreError> {
        let id = id.as_str();
        Ok(sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM environment_routes WHERE environment_id=?1
                AND (json_array_length(desired_json)>0 OR json_array_length(applied_json)>0)
                UNION ALL SELECT 1 FROM published_ports WHERE environment_id=?1)",
            id
        )
        .fetch_one(&self.pool)
        .await
        .map_err(StoreError::database)?
            != 0)
    }

    /// Recomputes reservations inside the transaction changing their source.
    /// Captured deployments also reserve names while a newer save is pending.
    /// Collects every hostname the environment could still serve, rejects any
    /// newly within an installation hostname, exactly below another
    /// application's wildcard or taking the apps node's name, then replaces the
    /// environment's `hostname_reservations` rows. Names reserved before the
    /// installation claimed them stay reserved, though never routed. A unique
    /// violation means another environment owns the name; sibling conflicts
    /// identify that environment of the same application, unless
    /// [`Self::hand_over_hostnames_on`] settles it.
    async fn reserve_hostnames_on(
        &self,
        connection: &mut SqliteConnection,
        environment_id: &str,
    ) -> Result<(), StoreError> {
        let mut names = sqlx::query_scalar!(r#"
            SELECT DISTINCT json_extract(r.value, '$.hostname') AS "hostname!: String" FROM (
                SELECT json_extract(resolved_json,'$.routes') AS routes FROM environments WHERE id=?1
                UNION ALL SELECT json_extract(target_json,'$.routes') FROM operations WHERE id=(SELECT id FROM operations WHERE environment_id=?1 ORDER BY created_at_ms DESC,id DESC LIMIT 1)
                UNION ALL SELECT json_extract(manifest_json,'$.spec.routes') FROM deployments WHERE id=(SELECT id FROM operations WHERE environment_id=?1 ORDER BY created_at_ms DESC,id DESC LIMIT 1)
                UNION ALL SELECT desired_json FROM environment_routes WHERE environment_id=?1
                UNION ALL SELECT applied_json FROM environment_routes WHERE environment_id=?1
            ) AS sources, json_each(sources.routes) AS r
        "#, environment_id).fetch_all(&mut *connection).await.map_err(StoreError::database)?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let environment = Self::environment_on(&mut *connection, environment_id).await?;
        if let Some(environment) = &environment
            && let Some(manifest) = environment.manifest()
        {
            names.extend(
                manifest
                    .hostnames(&environment.environment.target())
                    .into_iter()
                    .map(String::from),
            );
        }
        Self::hand_over_hostnames_on(&mut *connection, environment_id, &mut names).await?;
        let installation = Self::installation_hostnames(&mut *connection).await?;
        let reserved: BTreeSet<String> = sqlx::query_scalar!(
            "SELECT hostname FROM hostname_reservations WHERE environment_id=?1",
            environment_id
        )
        .fetch_all(&mut *connection)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .collect();
        for hostname in names.difference(&reserved) {
            let parsed = RouteHostname::parse(hostname.as_str()).map_err(StoreError::corrupt)?;
            if installation.reserves(&parsed)
                || Self::under_foreign_wildcard(&mut *connection, &parsed, environment_id).await?
            {
                return Err(StoreError::Hostname(HostnameConflict::Reserved {
                    hostname: hostname.clone(),
                }));
            }
            if self.takes_apps_name(&parsed) {
                return Err(HostnameConflict::AppsNode { hostname: parsed }.into());
            }
        }
        sqlx::query!(
            "DELETE FROM hostname_reservations WHERE environment_id=?1",
            environment_id
        )
        .execute(&mut *connection)
        .await
        .map_err(StoreError::database)?;
        for hostname in names {
            let result = sqlx::query!(
                "INSERT INTO hostname_reservations(hostname,environment_id) VALUES(?1,?2)",
                hostname,
                environment_id
            )
            .execute(&mut *connection)
            .await;
            if let Err(error) = result {
                if !error
                    .as_database_error()
                    .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
                {
                    return Err(StoreError::database(error));
                }
                let sibling = sqlx::query_scalar!(
                    r#"SELECT owner.name AS "name!" FROM hostname_reservations r JOIN environments owner ON owner.id=r.environment_id JOIN environments contender ON contender.id=?2 WHERE r.hostname=?1 AND owner.application_id=contender.application_id"#,
                    hostname,
                    environment_id
                ).fetch_optional(&mut *connection).await.map_err(StoreError::database)?;
                let Some(name) = sibling else {
                    return Err(StoreError::Hostname(HostnameConflict::Reserved {
                        hostname,
                    }));
                };
                let declared = environment
                    .as_ref()
                    .map(|environment| &environment.application.application.spec().environments);
                let environment =
                    piqueld_core::EnvironmentName::parse(name).map_err(StoreError::corrupt)?;
                return Err(StoreError::Hostname(
                    if declared.is_some_and(|declared| {
                        !declared.is_empty() && !declared.contains_key(environment.as_str())
                    }) {
                        HostnameConflict::UndeclaredSibling {
                            hostname,
                            environment,
                        }
                    } else {
                        HostnameConflict::Sibling {
                            hostname,
                            environment,
                        }
                    },
                ));
            }
        }
        Ok(())
    }

    /// Settles which of two environments of one application, at least one of
    /// them being deleted, reserves a name in `names`, the ones the
    /// environment `environment_id` could serve. An environment being deleted
    /// drops from `names` the ones any sibling reserves. A live one takes the
    /// names a sibling being deleted reserves: the sibling loses the
    /// reservation and its desired routes for them, so the gateway stops
    /// serving them as the reservation moves.
    async fn hand_over_hostnames_on(
        connection: &mut SqliteConnection,
        environment_id: &str,
        names: &mut BTreeSet<String>,
    ) -> Result<(), StoreError> {
        let siblings = sqlx::query!(
            r#"SELECT r.hostname AS "hostname!", owner.id AS "owner!", me.delete_intent=1 AS "yielding!: bool" FROM hostname_reservations r JOIN environments owner ON owner.id=r.environment_id JOIN environments me ON me.id=?1 WHERE owner.application_id=me.application_id AND owner.id<>me.id AND (owner.delete_intent=1 OR me.delete_intent=1)"#,
            environment_id
        )
        .fetch_all(&mut *connection)
        .await
        .map_err(StoreError::database)?;
        for sibling in siblings {
            if !names.contains(&sibling.hostname) {
                continue;
            }
            if sibling.yielding {
                names.remove(&sibling.hostname);
                continue;
            }
            sqlx::query!(
                "DELETE FROM hostname_reservations WHERE hostname=?1",
                sibling.hostname
            )
            .execute(&mut *connection)
            .await
            .map_err(StoreError::database)?;
            sqlx::query!(
                "UPDATE environment_routes SET desired_json=(SELECT json_group_array(json(r.value)) FROM json_each(desired_json) r WHERE json_extract(r.value,'$.hostname')<>?1) WHERE environment_id=?2",
                sibling.hostname,
                sibling.owner
            )
            .execute(&mut *connection)
            .await
            .map_err(StoreError::database)?;
        }
        Ok(())
    }

    /// Saves and returns the routes to serve. Until `ready`, keeps only listeners
    /// still declared with the same visibility and preserves their previous
    /// backends.
    /// When `operation_id` is given, fails with `StoreError::IllegalTransition`
    /// unless it is the application's latest operation and still running, so a
    /// superseded deployment cannot publish stale routes.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn stage_routes(
        &self,
        environment_id: &EnvironmentId,
        routes: &[ValidatedRoute],
        ready: bool,
        operation_id: Option<&str>,
    ) -> Result<Vec<ValidatedRoute>, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let id = environment_id.as_str();
        if let Some(operation_id) = operation_id {
            let current = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM operations WHERE id=?1 AND environment_id=?2 AND state='running' AND id=(SELECT id FROM operations WHERE environment_id=?2 ORDER BY created_at_ms DESC,id DESC LIMIT 1))",operation_id,id)
                .fetch_one(&mut *tx).await.map_err(StoreError::database)?;
            if current == 0 {
                return Err(StoreError::IllegalTransition);
            }
        }
        let previous = sqlx::query_scalar!(
            "SELECT desired_json FROM environment_routes WHERE environment_id=?1",
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let mut desired: Vec<ValidatedRoute> =
            decode_optional_json(previous.as_deref())?.unwrap_or_default();
        if ready {
            desired = routes.to_vec();
        } else {
            desired = desired
                .into_iter()
                .filter_map(|old| old.retained_listeners(routes, true))
                .collect();
        }
        let json = serde_json::to_string(&desired).map_err(StoreError::corrupt)?;
        sqlx::query!("INSERT INTO environment_routes(environment_id,desired_json) VALUES(?1,?2) ON CONFLICT(environment_id) DO UPDATE SET desired_json=excluded.desired_json",id,json)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        self.commit_environment_changes(tx, [id]).await?;
        Ok(desired)
    }

    /// Every environment's desired routes, stopped ones' included, so their
    /// certificates and DNS records stay in place until they start again.
    /// Hostnames reserved by the installation are withheld even if they were
    /// saved before the reservation.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn routing_table(&self) -> Result<RoutingTable, StoreError> {
        self.table(false).await
    }

    /// Routes the gateway should serve: [`Self::routing_table`], with no
    /// route of a stopped environment.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn served_table(&self) -> Result<RoutingTable, StoreError> {
        self.table(true).await
    }

    /// [`Self::served_table`] when `served`, else [`Self::routing_table`].
    async fn table(&self, served: bool) -> Result<RoutingTable, StoreError> {
        let mut db = self.pool.acquire().await.map_err(StoreError::database)?;
        let installation = Self::installation_hostnames(&mut db).await?;
        sqlx::query!(
            r#"SELECT r.environment_id,CASE WHEN e.kind='preview' THEN e.name END AS "preview?: String",CASE WHEN ?1 AND e.stopped=1 THEN '[]' ELSE r.desired_json END AS "desired_json!: String" FROM environment_routes r LEFT JOIN environments e ON e.id=r.environment_id ORDER BY r.environment_id"#,
            served
        )
        .fetch_all(&mut *db)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| {
            let mut routes: Vec<ValidatedRoute> =
                decode_json(&row.desired_json)?;
            routes.retain(|route| !installation.reserves(&route.hostname));
            if let Some(slug) = row.preview {
                let limits = self.preview_limits();
                routes.retain_mut(|route| limits.restrict_route(route,&slug));
            }
            Ok((
                EnvironmentId::parse(row.environment_id).map_err(StoreError::corrupt)?,
                routes,
            ))
        })
        .collect()
    }

    /// The `routes` whose environment belongs to a `readable` application.
    /// Route statuses name hostnames and backends, so other applications'
    /// routes stay hidden like the applications themselves.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn readable_routes(
        &self,
        readable: &Scope,
        mut routes: Vec<RouteStatus>,
    ) -> Result<Vec<RouteStatus>, StoreError> {
        if let Some(environments) = self.readable_environments(readable).await? {
            routes.retain(|route| environments.contains(route.environment_id.as_str()));
        }
        Ok(routes)
    }

    /// The IDs of the environments of `readable` applications; `None` when
    /// every application is readable.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn readable_environments(
        &self,
        readable: &Scope,
    ) -> Result<Option<HashSet<String>>, StoreError> {
        let Some(applications) = scope_json(readable) else {
            return Ok(None);
        };
        let environments = sqlx::query_scalar!(
            r#"SELECT id AS "id!" FROM environments WHERE application_id IN (SELECT value FROM json_each(?1))"#,
            applications
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        Ok(Some(environments.into_iter().collect()))
    }

    /// Records `table` as each application's applied routes and recomputes the
    /// hostname reservations of the environments whose routes changed. Returns
    /// whether any did; when none did, nothing is written.
    /// Called only after this exact table is accepted (or the gateway is stopped).
    ///
    /// Acknowledgements are serialized by the store's own lock, from reading
    /// the applied routes to writing them, so the comparison needs no writer
    /// lock and a steady pass takes none.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn acknowledge_routes(&self, table: &RoutingTable) -> Result<bool, StoreError> {
        let _acknowledging = self.acknowledgements.lock().await;
        let applied = self.applied_table().await?;
        let changed: Vec<_> = table
            .iter()
            .filter(|(id, routes)| applied.get(*id) != Some(*routes))
            .collect();
        if changed.is_empty() {
            return Ok(false);
        }
        let mut tx = self.begin_immediate().await?;
        for (environment_id, routes) in &changed {
            let id = environment_id.as_str();
            let json = serde_json::to_string(routes).map_err(StoreError::corrupt)?;
            sqlx::query!(
                "UPDATE environment_routes SET applied_json=?1 WHERE environment_id=?2",
                json,
                id
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        let changed: Vec<&str> = changed.iter().map(|(id, _)| id.as_str()).collect();
        self.commit_environment_changes(tx, changed).await?;
        Ok(true)
    }

    /// The routes the gateway last acknowledged, for every environment. DNS
    /// records follow this table, so they change only after the gateway has
    /// applied or withdrawn a route.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn applied_table(&self) -> Result<RoutingTable, StoreError> {
        sqlx::query!(
            "SELECT environment_id,applied_json FROM environment_routes ORDER BY environment_id"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| {
            Ok((
                EnvironmentId::parse(row.environment_id).map_err(StoreError::corrupt)?,
                decode_json(&row.applied_json)?,
            ))
        })
        .collect()
    }

    /// What the routing tables say about `hostname`, read without loading
    /// every route: the same as [`Self::applied_table`],
    /// [`Self::routing_table`] and [`Self::dns_records`] say of it.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn hostname_routes(
        &self,
        hostname: &RouteHostname,
    ) -> Result<HostnameRoutes, StoreError> {
        let name = hostname.as_str();
        let applied = sqlx::query_scalar!(
            r#"SELECT json(r.value) AS "route!: String" FROM environment_routes e JOIN json_each(e.applied_json) r WHERE json_extract(r.value,'$.hostname')=?1 ORDER BY e.environment_id LIMIT 1"#,
            name
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        .as_deref()
        .map(decode_json::<ValidatedRoute>)
        .transpose()?;
        let desired = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM environment_routes e JOIN json_each(e.desired_json) r WHERE json_extract(r.value,'$.hostname')=?1"#,
            name
        )
        .fetch_one(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let tracked = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM dns_records WHERE hostname=?1) AS "tracked!: bool""#,
            name
        )
        .fetch_one(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let mut db = self.pool.acquire().await.map_err(StoreError::database)?;
        let desired = desired > 0
            && !Self::installation_hostnames(&mut db)
                .await?
                .reserves(hostname);
        Ok(HostnameRoutes {
            applied,
            desired,
            tracked,
        })
    }

    /// Hostnames whose DNS records piqueld manages, including those of
    /// removed routes until their records are deleted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn dns_records(&self) -> Result<BTreeSet<RouteHostname>, StoreError> {
        sqlx::query_scalar!("SELECT hostname FROM dns_records")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?
            .into_iter()
            .map(|hostname| RouteHostname::parse(hostname).map_err(StoreError::corrupt))
            .collect()
    }

    /// Records that piqueld manages `hostname`'s DNS records, before it writes
    /// the first one, and whether changes it staged are `unpublished`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn track_dns_records(
        &self,
        hostname: &RouteHostname,
        unpublished: bool,
    ) -> Result<(), StoreError> {
        let hostname = hostname.as_str();
        self.write(sqlx::query!(
            "INSERT INTO dns_records(hostname,unpublished) VALUES(?1,?2) ON CONFLICT(hostname) DO UPDATE SET unpublished=excluded.unpublished",
            hostname,
            unpublished
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Whether changes staged for `hostname` may not be published yet.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn dns_records_unpublished(
        &self,
        hostname: &RouteHostname,
    ) -> Result<bool, StoreError> {
        let hostname = hostname.as_str();
        Ok(sqlx::query_scalar!(
            "SELECT unpublished FROM dns_records WHERE hostname=?1",
            hostname
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
            == Some(1))
    }

    /// Every challenge record not deleted yet.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn acme_challenges(&self) -> Result<Vec<AcmeChallenge>, StoreError> {
        sqlx::query!("SELECT name,zone,value,record_id FROM acme_challenges ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?
            .into_iter()
            .map(|row| AcmeChallenge::read(row.name, &row.zone, row.value, row.record_id))
            .collect()
    }

    /// The challenge record named `name`, if it is not deleted yet.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn acme_challenge(&self, name: &str) -> Result<Option<AcmeChallenge>, StoreError> {
        sqlx::query!(
            "SELECT name,zone,value,record_id FROM acme_challenges WHERE name=?1",
            name
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        .map(|row| AcmeChallenge::read(row.name, &row.zone, row.value, row.record_id))
        .transpose()
    }

    /// Saves `challenge` before its record is created, or its record's ID
    /// once it is.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn save_acme_challenge(&self, challenge: &AcmeChallenge) -> Result<(), StoreError> {
        let zone = challenge.zone.as_str();
        self.write(sqlx::query!(
            "INSERT INTO acme_challenges(name,zone,value,record_id) VALUES(?1,?2,?3,?4) ON CONFLICT(name) DO UPDATE SET zone=excluded.zone,value=excluded.value,record_id=excluded.record_id",
            challenge.name,
            zone,
            challenge.value,
            challenge.record_id
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Forgets the challenge record named `name` once it is deleted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn forget_acme_challenge(&self, name: &str) -> Result<(), StoreError> {
        self.write(sqlx::query!(
            "DELETE FROM acme_challenges WHERE name=?1",
            name
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Forgets `hostname` once its DNS records are deleted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn release_dns_records(&self, hostname: &RouteHostname) -> Result<(), StoreError> {
        let hostname = hostname.as_str();
        self.write(sqlx::query!(
            "DELETE FROM dns_records WHERE hostname=?1",
            hostname
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Tailscale Services piqueld created through the Tailscale API,
    /// including those of removed routes until they are deleted.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn tailnet_services(&self) -> Result<BTreeSet<TailnetService>, StoreError> {
        sqlx::query_scalar!("SELECT hostname FROM tailnet_services")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?
            .into_iter()
            .map(|hostname| {
                let parsed = RouteHostname::parse(hostname).map_err(StoreError::corrupt)?;
                parsed.tailnet_service().ok_or_else(|| {
                    StoreError::corrupt(crate::CorruptCause::Described(format!(
                        "stored tailnet service `{parsed}` is not in ts.net"
                    )))
                })
            })
            .collect()
    }

    /// Records that piqueld owns the Tailscale Service `service`, before
    /// creating it through the Tailscale API.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn track_tailnet_service(&self, service: &TailnetService) -> Result<(), StoreError> {
        let hostname = format!("{}.{}", service.name(), service.tailnet());
        self.write(sqlx::query!(
            "INSERT INTO tailnet_services(hostname) VALUES(?1) ON CONFLICT(hostname) DO NOTHING",
            hostname
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Forgets the Tailscale Service `service` once it is deleted or no longer
    /// owned by this installation.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn release_tailnet_service(
        &self,
        service: &TailnetService,
    ) -> Result<(), StoreError> {
        let hostname = format!("{}.{}", service.name(), service.tailnet());
        self.write(sqlx::query!(
            "DELETE FROM tailnet_services WHERE hostname=?1",
            hostname
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
