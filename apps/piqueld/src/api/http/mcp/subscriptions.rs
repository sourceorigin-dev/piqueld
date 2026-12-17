//! Native resource updates over a single stateless MCP response.
use super::{History, Server};
use crate::api::{
    Expensive,
    http::{auth::TailnetSource, lease::Lease, live::Pace},
};
use rmcp::{ErrorData, model::SubscriptionFilter, service::SubscriptionContext};
use std::{collections::BTreeMap, time::Duration};

impl Lease {
    /// Ends the subscription if the agent loses access or its history scope changes.
    async fn history_changed(&mut self, visible: &piqueld_store::Visibility) -> bool {
        self.due()
            && !self
                .history()
                .await
                .is_ok_and(|current| &current == visible)
    }
}

impl Server {
    /// Maximum number of resource filters checked per write on one connection.
    const MAX_WATCHES: usize = 8;

    /// The SDK intersects this selection with the requested and advertised capabilities.
    pub(super) fn accepted_history(&self, requested: &SubscriptionFilter) -> SubscriptionFilter {
        let (Some(access), Some(uris)) = (&self.subscription, &requested.resource_subscriptions)
        else {
            return SubscriptionFilter::default();
        };
        if uris.len() > Self::MAX_WATCHES {
            return SubscriptionFilter::default();
        }
        SubscriptionFilter::builder()
            .resource_subscriptions(
                uris.iter()
                    .filter(|uri| History::parse(uri).is_ok_and(|history| history.allowed(access)))
                    .cloned(),
            )
            .build()
    }

    /// Replays from each supplied cursor, then wakes on writes. Only matching pages
    /// produce a URI notification. Clients advance their own cursor after reading.
    pub(super) async fn follow_history(
        &self,
        context: &SubscriptionContext,
    ) -> Result<(), ErrorData> {
        let (Some(access), Some(uris)) = (
            &self.subscription,
            &context.accepted().resource_subscriptions,
        ) else {
            return Ok(());
        };
        let visible = &access.visible;
        let mut watches = BTreeMap::new();
        for uri in uris {
            watches.insert(uri, History::parse(uri)?);
        }
        let state = &self.endpoint.state;
        let _admitted = state.admit(Expensive::EventStream).map_err(|error| {
            log_error!(DEBUG, error, "MCP event stream refused");
            ErrorData::internal_error("Event stream capacity reached", None)
        })?;
        let parts = Self::parts(context.request_context())?;
        let identity = Self::identity(parts)?;
        let mut lease = Lease::new(
            state.clone(),
            identity.clone(),
            TailnetSource::of(&parts.extensions),
        );
        let mut pace = Pace::new(state.written());
        loop {
            let mut behind = false;
            for (uri, watch) in &mut watches {
                if lease.history_changed(visible).await {
                    return Ok(());
                }
                if watch.advance(state, visible).await? {
                    if lease.history_changed(visible).await {
                        return Ok(());
                    }
                    if let Err(error) = context.sink().notify_resource_updated(uri.as_str()).await {
                        log_error!(DEBUG, error, "MCP subscription closed");
                        return Ok(());
                    }
                    behind = true;
                }
            }
            pace.wait(&lease, behind.then_some(Duration::ZERO)).await;
        }
    }
}
