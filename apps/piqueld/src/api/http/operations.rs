//! Operations: their state, and their timeline of steps, read once or
//! streamed live.
use super::{
    ApiError, ApiPath, ApiState,
    auth::TailnetSource,
    lease::Lease,
    live::{self, Follow, Pace},
    ok,
    openapi::ApiErrors,
};
use crate::{api::Expensive, auth::Identity};
use axum::{
    Extension,
    extract::State,
    response::{IntoResponse, sse::Event as ServerEvent},
};
use piqueld_core::Operation;
use piqueld_core::access::{AppPermission, Grants};
use piqueld_core::api::{Envelope, StreamMessage};
use piqueld_core::timeline::Timeline;

impl ApiState {
    /// Requires `grants` to read operation `id`'s environment, returning the
    /// operation.
    async fn authorize(&self, grants: &Grants, id: &str) -> Result<Operation, ApiError> {
        let operation = self.operation(id).await?;
        let owner = self.environment_owner(&operation.environment_id).await?;
        grants.require_change(
            &[AppPermission::Read],
            piqueld_store::EnvironmentOwner::target(owner.as_ref()),
        )?;
        Ok(operation)
    }
}

/// Returns one operation.
#[utoipa::path(
    get,
    path = "/api/v1/operations/{id}",
    operation_id = "getOperation",
    summary = "Get an operation",
    params(("id" = String, Path, min_length = 8, max_length = 128)),
    responses(
        (status = 200, description = "Success", body = Envelope<Operation>),
        ApiErrors<404, 500, 503>,
    )
)]
pub(super) async fn get(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiPath(id): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.authorize(&identity.grants, &id).await?))
}

/// Gets an operation's timeline.
///
/// Its steps: those it ran and is running, from its events, then those
/// left, from its latest plan or, before it planned that far, from its
/// environment's previous successful operation. Each step has how long it
/// usually takes, from the environment's recent successful operations.
#[utoipa::path(
    get,
    path = "/api/v1/operations/{id}/timeline",
    operation_id = "getOperationTimeline",
    params(("id" = String, Path, min_length = 8, max_length = 128)),
    responses(
        (status = 200, description = "Success", body = Envelope<Timeline>),
        ApiErrors<404, 410, 503>,
    )
)]
pub(super) async fn timeline(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiPath(id): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    state.authorize(&identity.grants, &id).await?;
    Ok(ok(state.timeline(&id).await?))
}

/// Streams an operation's timeline as server-sent events.
///
/// Sends the whole timeline at once and on changes, at most every 100 ms.
/// Stored build output, a step becoming slow or a newer operation cancelling
/// a retry can change the timeline without advancing its event cursor.
/// The stream ends with a `stream_error` message when history can no longer
/// be read, with an `access_ended` message whose data is the `ErrorBody` of
/// the request that would now be refused once the caller loses access, and
/// without a message when the daemon shuts down. Reconnecting sends the
/// whole timeline again.
#[utoipa::path(
    get,
    path = "/api/v1/operations/{id}/timeline/stream",
    operation_id = "streamOperationTimeline",
    params(("id" = String, Path, min_length = 8, max_length = 128)),
    responses(
        (status = 200, description = "SSE of `timeline` messages, each a whole `Timeline`", body = String, content_type = "text/event-stream"),
        ApiErrors<404, 410, 503>,
    )
)]
pub(super) async fn stream_timeline(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    source: Option<TailnetSource>,
    ApiPath(id): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    state.authorize(&identity.grants, &id).await?;
    let admitted = state.admit(Expensive::EventStream)?;
    let written = state.written();
    let timeline = state.timeline(&id).await?;
    let follow = FollowTimeline {
        _admitted: admitted,
        lease: Lease::new(state.clone(), identity, source),
        state,
        pace: Pace::new(written),
        timeline,
        sent: false,
        done: false,
    };
    Ok(follow.serve())
}

/// A live timeline stream: the timeline as last sent, and the caller's access.
struct FollowTimeline {
    /// The stream's share of the event stream budget, while it is open.
    _admitted: tokio::sync::OwnedSemaphorePermit,
    /// Application state the stream reads from.
    state: ApiState,
    /// Rechecks the caller's access while the stream is open.
    lease: Lease,
    /// Schedules when updates and keep-alives are sent.
    pace: Pace,
    /// The operation's progress, as last read.
    timeline: Timeline,
    /// Whether the timeline was sent since it last changed.
    sent: bool,
    /// Whether a final message was sent.
    done: bool,
}

impl Follow for FollowTimeline {
    /// Access is rechecked before every message once due.
    async fn next(&mut self) -> Option<ServerEvent> {
        if self.done {
            return None;
        }
        loop {
            if self.lease.due() {
                let id = self.timeline.operation.id.clone();
                let checked = self
                    .lease
                    .recheck(|state: ApiState, identity: Identity| async move {
                        let grants = state.grants(identity.actor()).await?;
                        state.authorize(&grants, &id).await.map(|_| ())
                    })
                    .await;
                if let Err(ended) = checked {
                    self.done = true;
                    return ended.message();
                }
            }
            if !self.sent {
                self.sent = true;
                return Some(live::json(
                    ServerEvent::default(),
                    StreamMessage::Timeline,
                    &self.timeline,
                ));
            }
            let now = piqueld_store::wall_time_ms();
            let delay = self
                .timeline
                .steps
                .iter()
                .filter(|step| step.state.running() && step.slow == Some(false))
                .filter_map(|step| step.until_slow(now))
                .min();
            self.pace.wait(&self.lease, delay).await;
            let Ok(changed) = self.state.advance_timeline(&mut self.timeline).await else {
                self.done = true;
                return Some(
                    live::named(StreamMessage::StreamError)
                        .data("Reload the timeline before reconnecting"),
                );
            };
            self.sent &= !changed;
        }
    }
}
