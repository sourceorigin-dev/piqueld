//! Read-only MCP views of the event stream and notification transitions.
use super::{ApiState, Identity, Server};
use crate::api::{
    ApplicationError,
    http::{access, events::EventQuery},
};
use axum::extract::Query;
use piqueld_core::{
    ApplicationId, EnvironmentId, Event,
    observability::{EventFilter, NotificationCategory},
};
use piqueld_store::{HistoryCursor, Incident, StoreError, Visibility};
use rmcp::{
    ErrorData, RoleServer,
    model::{Resource, ResourceTemplate},
    service::RequestContext,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// One discoverable history view and the variables in its URI template.
pub(super) struct Feed {
    /// Base URI, also the unfiltered resource.
    uri: &'static str,
    /// Programmatic name.
    name: &'static str,
    /// How to interpret an item.
    description: &'static str,
    /// Supported URI query expansion.
    parameters: &'static str,
}

impl Feed {
    /// Every read uses the caller's history visibility.
    const ALL: [Self; 2] = [
        Self {
            uri: "piqueld://events",
            name: "events",
            description: "Retained events, oldest first. Pass next_cursor as cursor to resume.",
            parameters: "{?application_id,environment_id,operation_id,attempt,action_id,kind,error_code,errors_only,scope,since_ms,until_ms,cursor,limit}",
        },
        Self {
            uri: "piqueld://incidents",
            name: "incidents",
            description: "Failure openings and recoveries in announcement order. Pass next_cursor as cursor to resume.",
            parameters: "{?application_id,environment_id,category,cursor,limit}",
        },
    ];

    /// Lists generic URIs only when the agent can read some history.
    pub(super) fn available(
        context: &RequestContext<RoleServer>,
    ) -> Result<&'static [Self], ErrorData> {
        let identity = Server::identity(Server::parts(context)?)?;
        Ok(if access::history(&identity.grants).is_ok() {
            &Self::ALL
        } else {
            &[]
        })
    }

    /// The unfiltered view.
    pub(super) fn resource(&self) -> Resource {
        Resource::new(self.uri, self.name)
            .with_description(self.description)
            .with_mime_type(super::JSON)
    }

    /// The same view with query parameters.
    pub(super) fn template(&self) -> ResourceTemplate {
        ResourceTemplate::new(format!("{}{}", self.uri, self.parameters), self.name)
            .with_description(self.description)
            .with_mime_type(super::JSON)
    }
}

/// Parameters accepted by the incident view.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IncidentQuery {
    /// Restrict to one application.
    application_id: Option<ApplicationId>,
    /// Restrict to one environment.
    environment_id: Option<EnvironmentId>,
    /// Opening category or recovery.
    category: Option<NotificationCategory>,
    /// Position in announcement order.
    cursor: Option<String>,
    /// Maximum transitions to return.
    limit: Option<usize>,
}

/// A validated selection in one of the two histories.
enum Selection {
    /// Raw events use the HTTP stream filters.
    Events(EventFilter),
    /// Incidents are filtered after deduplication.
    Incidents(IncidentQuery),
}

impl Selection {
    /// Each resource has an independent sequence.
    const fn prefix(&self) -> &'static str {
        match self {
            Self::Events(_) => "v1:",
            Self::Incidents(_) => "i1:",
        }
    }
}

/// One read position in a filtered resource.
pub(super) struct History {
    /// Which events match.
    selection: Selection,
    /// Last position already read.
    after: Option<HistoryCursor>,
    /// Maximum number of items in a page.
    limit: usize,
}

/// Items from exactly one history.
#[derive(Serialize)]
#[serde(untagged)]
enum Items {
    /// Original events.
    Events(Vec<Event>),
    /// One transition per source event.
    Incidents(Vec<Incident>),
}

/// A bounded snapshot with a resume position even when caught up.
#[derive(Serialize)]
pub(super) struct Snapshot {
    /// Visible matching records.
    items: Items,
    /// Exclusive cursor for the next read.
    next_cursor: String,
}

impl History {
    /// Unknown resources and resources without history access look the same.
    fn missing() -> ErrorData {
        ErrorData::resource_not_found("History resource not found", None)
    }

    /// Reports an invalid selection without echoing the URI.
    fn invalid() -> ErrorData {
        ErrorData::invalid_params("Invalid history filter, limit or cursor", None)
    }

    /// Keeps the cause of an invalid parameter in the daemon's debug logs.
    fn parse_error(error: impl std::error::Error + 'static) -> ErrorData {
        log_error!(DEBUG, error, "invalid MCP history parameter");
        Self::invalid()
    }

    /// Parses a resource URI and its exclusive resume position.
    pub(super) fn parse(uri: &str) -> Result<Self, ErrorData> {
        use NotificationCategory::{
            BuildFailures, DaemonFailures, DeploymentFailures, Recovery, ServiceDegradation,
        };
        let (base, params) = uri.split_once('?').unwrap_or((uri, ""));
        let query = format!("/?{params}").parse().map_err(Self::parse_error)?;
        let (selection, cursor, limit) = match base {
            "piqueld://events" => {
                let Query(q) =
                    Query::<EventQuery>::try_from_uri(&query).map_err(Self::parse_error)?;
                let filter = q.filter();
                if filter.descending {
                    return Err(Self::invalid());
                }
                piqueld_store::Store::validate_event_filter(&filter).map_err(Self::parse_error)?;
                (Selection::Events(filter), q.cursor, q.limit)
            }
            "piqueld://incidents" => {
                let Query(mut q) =
                    Query::<IncidentQuery>::try_from_uri(&query).map_err(Self::parse_error)?;
                if !matches!(
                    q.category,
                    None | Some(
                        BuildFailures
                            | DeploymentFailures
                            | ServiceDegradation
                            | DaemonFailures
                            | Recovery
                    )
                ) {
                    return Err(Self::invalid());
                }
                let cursor = q.cursor.take();
                let limit = q.limit;
                (Selection::Incidents(q), cursor, limit)
            }
            _ => return Err(Self::missing()),
        };
        let limit = limit.unwrap_or(piqueld_store::DEFAULT_PAGE_SIZE);
        if !(1..=piqueld_store::MAX_PAGE_SIZE).contains(&limit) {
            return Err(Self::invalid());
        }
        let after = cursor
            .as_deref()
            .map(|cursor| {
                cursor
                    .strip_prefix(selection.prefix())
                    .ok_or_else(Self::invalid)?
                    .parse()
                    .map_err(Self::parse_error)
            })
            .transpose()?;
        Ok(Self {
            selection,
            after,
            limit,
        })
    }

    /// Reads only the records the agent can see now.
    pub(super) async fn read(
        &self,
        state: &ApiState,
        identity: &Identity,
    ) -> Result<Snapshot, ErrorData> {
        let Ok(visible) = access::history(&identity.grants) else {
            return Err(Self::missing());
        };
        let (items, next) = self.page(state, &visible).await.map_err(Self::read_error)?;
        Ok(Snapshot {
            items,
            next_cursor: format!("{}{next}", self.selection.prefix()),
        })
    }

    /// The stable resynchronization error applies to both reads and listeners.
    fn read_error(error: ApplicationError) -> ErrorData {
        match error {
            ApplicationError::Store(StoreError::HistoryExpired) => ErrorData::invalid_params(
                "History expired. Read again without cursor and deduplicate by event ID.",
                Some(json!({"code":piqueld_core::ApiErrorCode::HistoryExpired})),
            ),
            ApplicationError::Store(
                StoreError::InvalidInput | StoreError::InvalidInputSource(_),
            ) => Self::invalid(),
            error => {
                log_error!(ERROR, error, "could not read MCP history");
                ErrorData::internal_error("History unavailable", None)
            }
        }
    }

    /// Rejects out-of-scope filters and future cursors before acknowledging a watch.
    pub(super) fn allowed(&self, access: &super::SubscriptionAccess) -> bool {
        use piqueld_core::observability::EventScope;
        let visible = &access.visible;
        match &self.selection {
            Selection::Events(filter) => {
                let allowed = match filter.scope {
                    Some(EventScope::Daemon) => visible.daemon,
                    Some(EventScope::Application) => !visible.applications.is_empty(),
                    None => true,
                };
                allowed
                    && self
                        .after
                        .is_none_or(|cursor| access.bounds.includes_event(cursor))
                    && filter.application_id.as_ref().is_none_or(|id| {
                        ApplicationId::parse(id).is_ok_and(|id| visible.applications.contains(&id))
                    })
            }
            Selection::Incidents(q) => {
                self.after
                    .is_none_or(|cursor| access.bounds.includes_incident(cursor))
                    && q.application_id
                        .as_ref()
                        .is_none_or(|id| visible.applications.contains(id))
            }
        }
    }

    /// Advances a listener's private position and reports whether a match arrived.
    pub(super) async fn advance(
        &mut self,
        state: &ApiState,
        visible: &Visibility,
    ) -> Result<bool, ErrorData> {
        let (items, next) = self.page(state, visible).await.map_err(Self::read_error)?;
        self.after = Some(next);
        Ok(match items {
            Items::Events(events) => !events.is_empty(),
            Items::Incidents(incidents) => !incidents.is_empty(),
        })
    }

    /// Both views apply visibility in SQL before the page limit.
    async fn page(
        &self,
        state: &ApiState,
        visible: &Visibility,
    ) -> Result<(Items, HistoryCursor), ApplicationError> {
        match &self.selection {
            Selection::Events(filter) => {
                let (events, next) = state
                    .resume_events(filter, visible, self.after, self.limit)
                    .await?;
                Ok((Items::Events(events), next))
            }
            Selection::Incidents(q) => {
                let (incidents, next) = state
                    .stream_incidents(
                        visible,
                        q.application_id.as_ref(),
                        q.environment_id.as_ref(),
                        q.category,
                        self.after,
                        self.limit,
                    )
                    .await?;
                Ok((Items::Incidents(incidents), next))
            }
        }
    }
}
