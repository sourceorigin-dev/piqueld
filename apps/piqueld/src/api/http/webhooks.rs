//! The webhook listener receiving the GitHub App's deliveries.
//!
//! The listener is its own router, served on a Unix socket only the gateway
//! reaches, with nothing but `POST /hooks/github`. It shares no middleware
//! with the API: deliveries carry no credentials, only GitHub's signature,
//! and every other path is a 404.
use super::ApiState;
use crate::api::{Delivery, WEBHOOK_BODY_LIMIT, WebhookError};
use crate::github::WEBHOOK_PATH;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

/// Deliveries handled at once; more get 503, which GitHub reports.
const CONCURRENCY: usize = 16;
/// Longest a delivery may take, including uploading its body.
const TIMEOUT: Duration = Duration::from_secs(10);

impl ApiState {
    /// Builds the webhook router: bodies above `WEBHOOK_BODY_LIMIT` get 413, at
    /// most `CONCURRENCY` deliveries run at once, and each gets `TIMEOUT`.
    pub fn webhook_router(self) -> Router {
        let slots = Arc::new(Semaphore::new(CONCURRENCY));
        Router::new()
            .route(WEBHOOK_PATH, post(receive))
            .layer(DefaultBodyLimit::max(WEBHOOK_BODY_LIMIT))
            .layer(middleware::from_fn(move |request: Request, next: Next| {
                let slots = Arc::clone(&slots);
                async move {
                    let Ok(_slot) = slots.try_acquire() else {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    };
                    tokio::time::timeout(TIMEOUT, next.run(request))
                        .await
                        .unwrap_or_else(|_| StatusCode::REQUEST_TIMEOUT.into_response())
                }
            }))
            .with_state(self)
    }
}

/// Receives a delivery from the GitHub App: 204 once its signature
/// verifies, whatever its event, and 401 otherwise.
async fn receive(State(state): State<ApiState>, headers: HeaderMap, body: Bytes) -> Response {
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let delivery = state
        .receive_webhook(
            header("x-hub-signature-256"),
            headers
                .get("x-github-event")
                .is_some_and(|event| event == "push"),
            &body,
        )
        .await;
    match delivery {
        Ok(Delivery::Push) => {
            tracing::info!("webhook reported a push");
            StatusCode::NO_CONTENT
        }
        Ok(Delivery::Ignored) => StatusCode::NO_CONTENT,
        Err(WebhookError::Unauthorized) => {
            tracing::warn!("webhook delivery refused: its signature does not verify");
            StatusCode::UNAUTHORIZED
        }
        Err(WebhookError::Unavailable(error)) => {
            log_error!(ERROR, error, "webhook delivery could not be verified");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
    .into_response()
}
