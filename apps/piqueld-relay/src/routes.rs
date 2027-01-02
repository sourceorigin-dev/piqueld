//! The relay's endpoints, at [`piqueld_core::push::paths`].

use crate::caller::{Body, Caller, Leaving, Refusal};
use crate::storage::SubscribeError;
use crate::{Delivered, Relay};
use axum::Json;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use piqueld_core::ErrorChain as _;
use piqueld_core::push::{
    Alert, Credential, DeviceAlert, Heartbeat, RelayErrorCode, Rotated, Subscribe, Subscription,
    SubscriptionId, TokenChange, paths,
};

impl Relay {
    /// The relay's endpoints, serving this relay.
    pub fn router(self) -> axum::Router {
        axum::Router::new()
            .route(paths::HEALTH, get(|| async { StatusCode::NO_CONTENT }))
            .route(paths::INSTALLATIONS, post(enroll))
            .route(paths::INSTALLATION, delete(remove_installation))
            .route(paths::INSTALLATION_SECRET, post(rotate))
            .route(paths::HEARTBEAT, put(heartbeat))
            .route(paths::SUBSCRIPTIONS, get(subscriptions).post(subscribe))
            .route(paths::SUBSCRIPTION, delete(unsubscribe))
            .route(paths::SUBSCRIPTION_TOKEN, put(change_token))
            .route(paths::SUBSCRIPTION_ALERTS, post(alert))
            .layer(DefaultBodyLimit::max(crate::BODY_LIMIT))
            .with_state(self)
    }
}

/// The subscription a path names, refused as missing when it can't be one.
fn subscription(id: &str) -> Result<SubscriptionId, Refusal> {
    id.parse().map_err(|error: piqueld_core::push::TokenError| {
        Refusal::new(RelayErrorCode::NotFound, error.to_string())
    })
}

/// Enrolls a new installation, within the relay's enrollment limit.
async fn enroll(State(relay): State<Relay>) -> Result<(StatusCode, Json<Credential>), Refusal> {
    relay.enrollments.admit(()).map_err(Refusal::rate_limited)?;
    let credential = relay.enroll().await?;
    tracing::info!(installation = %credential.installation, "enrolled an installation");
    Ok((StatusCode::CREATED, Json(credential)))
}

/// Removes the caller's installation and its subscriptions.
async fn remove_installation(
    State(relay): State<Relay>,
    Leaving(caller): Leaving,
) -> Result<StatusCode, Refusal> {
    if !relay
        .remove_installation(&caller.installation, &caller.used)
        .await?
    {
        return Err(Refusal::unauthorized());
    }
    tracing::info!(installation = %caller.installation, "removed an installation");
    Ok(StatusCode::NO_CONTENT)
}

/// Replaces the caller's secret.
async fn rotate(State(relay): State<Relay>, caller: Caller) -> Result<Json<Rotated>, Refusal> {
    let secret = relay
        .rotate(&caller.installation, caller.used)
        .await?
        .ok_or_else(Refusal::unauthorized)?;
    Ok(Json(Rotated { secret }))
}

/// Checks in or disarms monitoring using the relay's clock.
async fn heartbeat(
    State(relay): State<Relay>,
    caller: Caller,
    Body(signal): Body<Heartbeat>,
) -> Result<StatusCode, Refusal> {
    if signal.sequence < 1 || signal.misses.is_some_and(|n| !(2..=60).contains(&n)) {
        return Err(Refusal::new(
            RelayErrorCode::InvalidRequest,
            "use a positive sequence and 2 to 60 misses, or null to disarm",
        ));
    }
    if !relay
        .record_heartbeat(&caller.installation, &signal, crate::storage::now_ms())
        .await?
    {
        return Err(Refusal::new(
            RelayErrorCode::InvalidRequest,
            "stale heartbeat sequence",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Lists the caller's subscriptions.
async fn subscriptions(
    State(relay): State<Relay>,
    caller: Caller,
) -> Result<Json<Vec<Subscription>>, Refusal> {
    Ok(Json(relay.subscriptions(&caller.installation).await?))
}

/// Adds a subscription, or replaces the platform and token of the profile's.
async fn subscribe(
    State(relay): State<Relay>,
    caller: Caller,
    Body(request): Body<Subscribe>,
) -> Result<(StatusCode, Json<Subscription>), Refusal> {
    match relay.subscribe(&caller.installation, request).await {
        Ok(subscription) => {
            tracing::info!(installation = %caller.installation, subscription = %subscription.id, "subscribed");
            Ok((StatusCode::CREATED, Json(subscription)))
        }
        Err(SubscribeError::Limit) => Err(Refusal::new(
            RelayErrorCode::SubscriptionLimit,
            SubscribeError::Limit.to_string(),
        )),
        Err(SubscribeError::Removed) => Err(Refusal::unauthorized()),
        Err(SubscribeError::Storage(error)) => Err(error.into()),
    }
}

/// Replaces a subscription's provider token.
async fn change_token(
    State(relay): State<Relay>,
    caller: Caller,
    Path(id): Path<String>,
    Body(change): Body<TokenChange>,
) -> Result<StatusCode, Refusal> {
    let id = subscription(&id)?;
    if relay
        .change_token(&caller.installation, &id, &change.token)
        .await?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Refusal::not_found())
    }
}

/// Removes a subscription.
async fn unsubscribe(
    State(relay): State<Relay>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<StatusCode, Refusal> {
    let id = subscription(&id)?;
    if relay.unsubscribe(&caller.installation, &id).await? {
        tracing::info!(installation = %caller.installation, subscription = %id, "unsubscribed");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Refusal::not_found())
    }
}

/// Hands an alert for one of the caller's subscriptions to its provider.
/// A token the provider no longer knows removes the subscription.
async fn alert(
    State(relay): State<Relay>,
    caller: Caller,
    Path(id): Path<String>,
    Body(alert): Body<Alert>,
) -> Result<StatusCode, Refusal> {
    let id = subscription(&id)?;
    relay.deliver(&caller.installation, &id, alert).await
}

impl Relay {
    /// Delivers one alert and drops the subscription if the provider retired its token.
    pub(crate) async fn deliver(
        &self,
        installation: &piqueld_core::push::InstallationId,
        id: &SubscriptionId,
        alert: Alert,
    ) -> Result<StatusCode, Refusal> {
        let target = self
            .target(installation, id)
            .await?
            .ok_or_else(Refusal::not_found)?;
        let device = DeviceAlert {
            profile: target.profile.clone(),
            category: alert.category,
        };
        let delivered = self
            .provider
            .deliver(target.platform, &target.token, &device)
            .await;
        let outcome = match &delivered {
            Ok(Delivered::Accepted) => "accepted".to_owned(),
            Ok(Delivered::Unregistered) => "unregistered".to_owned(),
            Err(error) => error.chain(),
        };
        tracing::info!(category = %alert.category, %outcome, "handed an alert to its provider");
        match delivered {
            Ok(Delivered::Accepted) => Ok(StatusCode::ACCEPTED),
            Ok(Delivered::Unregistered) => Err(if self.remove_unregistered(id, &target).await? {
                Refusal::new(
                    RelayErrorCode::Unregistered,
                    "the provider no longer knows the token, so the subscription was removed",
                )
            } else {
                Refusal::new(
                    RelayErrorCode::ProviderUnavailable,
                    "the subscription changed during delivery; send the alert again",
                )
            }),
            Err(_) => Err(Refusal::new(RelayErrorCode::ProviderUnavailable, outcome)),
        }
    }
}
