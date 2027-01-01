//! Journaled actions and health reporting, against a stub Docker Engine.
use super::*;
use piqueld_core::{
    EventActor, Phase,
    observability::{DiagnosticCode, EventScope},
};

#[tokio::test]
async fn journaled_requests_commit_intent_and_record_sanitized_failures() {
    let engine = Engine::failing().await;
    let ingress = engine.ingress(true);
    let journal = ingress
        .journal(Phase::IngressCreateNetwork, "edge")
        .await
        .expect("the journal records the phase");
    let labels = json!({});
    journal
        .run(journal.change(|docker| docker.create_bridge_network("edge", &labels)))
        .await
        .expect_err("the journal reports the failure");

    let events = engine.history().await;
    let kinds: Vec<_> = events.iter().map(|event| event.kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["action_started", "action_requested", "action_failed"]
    );
    let failed = &events[2];
    assert_eq!(failed.scope, EventScope::Daemon);
    assert_eq!(failed.error_code.as_deref(), Some("ingress_unavailable"));
    assert!(
        failed
            .diagnostic
            .as_ref()
            .expect("the value is present")
            .causes
            .contains(&"Docker returned HTTP status 500".to_owned())
    );
    assert!(
        failed
            .diagnostic
            .as_ref()
            .expect("the value is present")
            .causes
            .contains(&"Docker operation: create network".to_owned())
    );
}

/// Gateway passes credit the deployment they serve, but the DNS and
/// certificate loops, which run alongside them, are the daemon's own.
#[tokio::test]
async fn only_gateway_actions_credit_the_deployment_they_serve() {
    let engine = Engine::failing().await;
    let ingress = engine.ingress(true);
    let actor = Actor::System(piqueld_core::sync::SystemActor::SyncPoll);
    let app = application("blog", "blog.example.test", "blog");
    let (_, operation) = request_deployment(&engine.store, actor, app).await;
    *ingress.requester.lock().await = Some(operation);
    let gateway = ingress.journal(Phase::IngressConfigureRoutes, "gateway");
    gateway
        .await
        .expect("the journal records the phase")
        .run(async { Ok(()) })
        .await
        .expect("the journal records the outcome");
    let records = ingress.journal_as(
        DiagnosticCode::DnsRecordsFailed,
        Phase::IngressDnsCreate,
        "blog",
    );
    records
        .await
        .expect("the journal records the phase")
        .run(async { Ok(()) })
        .await
        .expect("the journal records the outcome");

    let events = engine.history().await;
    let actor = |phase: Phase| {
        let started = events.iter().find(|event| {
            event.kind == piqueld_core::EventKind::ActionStarted && event.phase == Some(phase)
        });
        started.expect("the work starts").actor.clone()
    };
    assert_eq!(
        actor(Phase::IngressConfigureRoutes),
        Some(EventActor::System {
            actor: piqueld_core::sync::SystemActor::SyncPoll
        })
    );
    assert_eq!(actor(Phase::IngressDnsCreate), None);
}

#[tokio::test]
async fn failed_gateway_sync_reports_health_without_response_details() {
    let engine = Engine::failing().await;
    let ingress = engine.ingress(true);
    ingress
        .synchronize()
        .await
        .expect_err("synchronizing fails");

    let events = engine.history().await;
    let [health] = events.as_slice() else {
        panic!("expected one health transition: {events:#?}")
    };
    assert_eq!(health.kind, "dependency_health_changed");
    assert_eq!(health.scope, EventScope::Daemon);
    assert_eq!(health.error_code.as_deref(), Some("ingress_unavailable"));
    let status = ingress.status().await;
    assert!(!status.healthy);
    assert_eq!(
        status.message,
        "Ingress unavailable: could not prepare the Caddy gateway. See daemon logs for details."
    );
}

#[tokio::test]
async fn old_docker_engine_is_named_in_ingress_health() {
    let engine = Engine::serving(|_| {
        axum::Router::new()
            .fallback(|| async { axum::Json(json!({"Version": "27.5.0", "ApiVersion": "1.47"})) })
    })
    .await;
    let ingress = engine.ingress(true);
    ingress
        .synchronize()
        .await
        .expect_err("synchronizing fails");
    assert_eq!(
        ingress.status().await.message,
        "Ingress unavailable: could not prepare the Caddy gateway: Docker Engine 27.5.0 with \
         API 1.47 is too old for ingress, which needs Engine 28+ with API 1.48+. See daemon \
         logs for details."
    );
}

/// Changing either switch updates the same running gateway, even when
/// Docker is unavailable to carry out the change, and the gateway runs
/// while either is on.
#[tokio::test]
async fn the_gateway_picks_up_both_listener_switches() {
    let engine = Engine::failing().await;
    let ingress = engine.ingress(false);
    for (public, private) in [(true, true), (true, false), (false, true), (false, false)] {
        engine.store.assume_settings(|settings| {
            settings.ingress.public = public;
            settings.ingress.private = private;
        });
        ingress.refresh().await.expect_err("the engine fails");
        let status = ingress.status().await;
        assert_eq!(
            (
                status.enabled,
                status.public != PublicIngressStatus::Off,
                status.private.enabled
            ),
            (public || private, public, private)
        );
        assert!(!status.healthy);
    }
}

/// Whether only private traffic or all traffic is off, the apps node is
/// unconfirmed until Docker confirms it is gone, even when the gateway
/// failed first.
#[tokio::test]
async fn a_disabled_apps_node_is_unconfirmed_until_it_is_removed() {
    for (public, message) in [
        (true, "Removing the apps node is not confirmed"),
        (false, "Stopping the apps node is not confirmed"),
    ] {
        let engine = Engine::failing().await;
        let ingress = engine.ingress(public);
        ingress
            .synchronize()
            .await
            .expect_err("synchronizing fails");
        let status = ingress.status().await.status.private;
        assert_eq!((status.enabled, status.healthy), (false, false));
        assert!(status.message.starts_with(message), "{}", status.message);
    }
}

#[tokio::test]
async fn an_unhealthy_apps_node_alone_makes_ingress_unavailable() {
    let (engine, ingress) = private_ingress().await;
    let private = PrivateIngressStatus {
        enabled: true,
        healthy: false,
        ..PrivateIngressStatus::default()
    };

    ingress.observe_availability(true, &private).await;

    let events = engine.history().await;
    let [health] = events.as_slice() else {
        panic!("expected one health transition: {events:#?}")
    };
    assert_eq!(health.kind, "dependency_health_changed");
    assert_eq!(health.error_code.as_deref(), Some("ingress_unavailable"));
}

/// The private listener fails once it has been down for a minute, also while
/// it needs a login nobody has a link for; one that waits for a person's
/// approval starts over.
#[tokio::test(start_paused = true)]
async fn the_private_listener_fails_only_after_the_start_grace() {
    let node = node::Node::new(&private_config(), Path::new("/nonexistent"));
    let status = |state: &str| PrivateIngressStatus {
        enabled: true,
        state: state.into(),
        ..PrivateIngressStatus::default()
    };
    node.observe(&status(""));
    tokio::time::advance(Duration::from_secs(59)).await;
    node.observe(&status("Starting"));
    assert!(!node.failed());
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(node.failed());
    node.observe(&status("NeedsMachineAuth"));
    assert!(!node.failed());
    node.observe(&status("NeedsLogin"));
    tokio::time::advance(Duration::from_mins(1)).await;
    assert!(node.failed());
}

/// A failure seen when one gateway pass ended keeps being observed while the
/// next pass hangs on Docker, so a sustained outage notifies even though no
/// pass ends within the observation gap.
#[tokio::test]
async fn a_failure_notifies_while_the_next_pass_is_slow() {
    use piqueld_core::observability::{DestinationKind, DestinationSettings};
    let engine = Engine::unused().await;
    let ingress = engine.ingress(true);
    let settings = DestinationSettings::new(DestinationKind::Json);
    (engine.store)
        .add_destination("test", "https://example.com/hook", settings)
        .await;
    let failed_at = now_ms();
    ingress
        .observe_availability(true, &PrivateIngressStatus::default())
        .await;
    for period in 1..=9 {
        ingress
            .repeat_availability(failed_at + period * 15_000)
            .await;
    }
    let deliveries = engine
        .store
        .deliveries(None, 100)
        .await
        .expect("the deliveries load")
        .items;
    assert_eq!(deliveries.len(), 1);
}

#[tokio::test]
async fn caddy_denial_explains_private_setup_until_recovery_without_exposing_logs() {
    let (_engine, ingress) = private_ingress().await;
    let pass = async |gateway| {
        let private = PrivateIngressStatus {
            enabled: true,
            healthy: gateway,
            ..PrivateIngressStatus::default()
        };
        let mut health = ingress.health.write().await;
        ingress.record_listener_health(
            &mut health,
            gateway,
            gateway,
            PublicIngressStatus::Direct,
            private,
        );
        health.pass = Some(Pass {
            applied: gateway,
            tunnel_starting: false,
        });
    };
    pass(false).await;
    let denial = "Error: open /config/caddy/autosave.json: permission denied";
    let at = piqueld_docker::now_ns();
    ingress.diagnostics.lock().caddy(at, denial);
    ingress.diagnostics.lock().caddy(at, PRIVATE_BODY);
    let status = ingress.status().await;
    assert_eq!(status.private.message, status.message);
    assert!(status.message.contains("autosave.json"));
    assert!(!status.message.contains(PRIVATE_BODY));

    ingress.select_tunnel(None).await;
    let changing = ingress.status().await;
    assert!(!changing.message.contains("autosave.json"));
    pass(false).await;
    assert_eq!(ingress.status().await.message, status.message);

    pass(true).await;
    ingress.diagnostics.lock().caddy(at, denial);
    pass(false).await;
    assert!(!ingress.status().await.message.contains("autosave.json"));
}

#[test]
fn connector_denials_stay_with_their_listener_and_expire() {
    let mut diagnostics = diagnostics::Diagnostics::default();
    let mut status = GatewayHealth::from(IngressStatus {
        enabled: true,
        gateway: true,
        message: "An application network is unavailable.".into(),
        public: PublicIngressStatus::Tunnel {
            id: "test".into(),
            connected: false,
            message: "Disconnected".into(),
        },
        private: PrivateIngressStatus {
            enabled: true,
            ..PrivateIngressStatus::default()
        },
        ..IngressStatus::default()
    });
    let at = piqueld_docker::now_ns();
    let socket = "safesocket.Listen: listen unix /run/tailscaled.sock: bind: permission denied";
    let credentials = "open /etc/cloudflared/credentials.json: permission denied (private detail)";
    diagnostics.tailscale(at, socket);
    diagnostics.cloudflared(at, credentials);
    let mut snapshot = status.clone();
    diagnostics.explain(&mut snapshot);
    assert!(snapshot.private.message.contains("ingress/tailscale/run"));
    assert!(snapshot.message.starts_with(&status.message));
    assert!(snapshot.message.contains("ingress/tunnel"));
    assert!(
        matches!(snapshot.status.public, PublicIngressStatus::Tunnel { message, .. }
        if message.contains("ingress/tunnel") && !message.contains("private detail"))
    );
    diagnostics.clear_tunnel();
    diagnostics.cloudflared(at, credentials);
    let mut delayed = diagnostics::Diagnostics::default();
    delayed.tailscale(at - 120_000_000_000, socket);
    delayed.explain(&mut status);
    assert_eq!(status.private.message, "");
    diagnostics.explain(&mut status);
    assert!(
        matches!(status.status.public, PublicIngressStatus::Tunnel { message, .. }
        if message == "Disconnected")
    );
}

/// Each log relay starts with the next container, so a slow engine that
/// uses up the relay's budget on the first never starves the others.
#[tokio::test]
async fn log_relays_take_turns_starting_with_each_container() {
    let engine = Engine::unused().await;
    let ingress = engine.ingress(true);
    let first: Vec<String> = (0..4).map(|_| ingress.relay_order()[0].clone()).collect();
    let gateway = ingress.name.clone();
    assert_eq!(
        first,
        [
            gateway.clone(),
            ingress.node_name(),
            ingress.tunnel_name(),
            gateway
        ]
    );
}

#[tokio::test]
async fn a_request_to_stop_is_not_a_confirmed_shutdown() {
    let engine = Engine::failing().await;
    let ingress = engine.ingress(true).with_private(&private_config());
    let app = application("notes", "notes.example.com", "ok");
    let (id, _) = save(&engine.store, Actor::Daemon, &app, false).await;
    let routes = routes(Visibility::Private, "notes.example.com");
    engine
        .store
        .stage_routes(&id, &routes, true, None)
        .await
        .expect("stage");
    {
        let mut health = ingress.health.write().await;
        health.healthy = true;
        health.private.enabled = true;
        health.private.healthy = true;
    }
    for enabled in [true, false] {
        engine.store.assume_settings(|settings| {
            settings.ingress.public = enabled;
            settings.ingress.private = false;
        });
        ingress.refresh_listeners();
        ingress.probe_routes().await;
        let status = ingress.status().await;
        assert_ne!(status.routes[0].state, "disabled");
        ingress.synchronize().await.expect_err("the engine fails");
        assert_ne!(ingress.status().await.routes[0].state, "disabled");
    }
}
