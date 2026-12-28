use super::*;
use crate::testing::template;
use crate::{Mutation, MutationResponse};
use piqueld_core::NormalizedApplication;
use piqueld_core::manifest::{ApplicationTemplate, Variable};
use std::fmt::Write as _;

fn app(name: &str, hostname: Option<&str>) -> NormalizedApplication {
    routed(name, hostname.as_slice())
}

/// An application routing each of `hostnames` to its service.
fn routed(name: &str, hostnames: &[&str]) -> NormalizedApplication {
    let mut text = format!(
        "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='{name}'\n[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'"
    );
    for hostname in hostnames {
        write!(
            text,
            "\n[[spec.routes]]\nhostname='{hostname}'\nservice='web'\nport=80"
        )
        .expect("the tasks succeed");
    }
    piqueld_core::parse_toml(&text)
        .expect("parse toml succeeds")
        .normalize(
            piqueld_core::ApplicationId::parse("input-app").expect("the application id parses"),
        )
}

async fn save(
    store: &Store,
    application: NormalizedApplication,
    deploy: bool,
) -> Result<piqueld_core::api::SavedApplication, StoreError> {
    let (response, _) = store
        .accept(
            Actor::Daemon,
            Mutation::Save {
                delete_environments: Vec::new(),
                application: Box::new(ApplicationTemplate::from(&application)),
                expected_application_id: None,
                deploy,
            },
            None,
            true,
            None,
        )
        .await?;
    let MutationResponse::Saved(saved) = response else {
        panic!("saved response")
    };
    Ok(saved)
}

#[tokio::test]
async fn installation_hostnames_and_subdomains_are_never_routed() {
    let (_directory, store) = Store::temporary().await;
    let early = app("early", Some("app.piqueld.example.com"));
    let saved = save(&store, early.clone(), true)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    store
        .stage_routes(&id, &early.spec().routes, true, None)
        .await
        .expect("stage routes succeeds");

    let website = Hostname::parse("piqueld.example.com").expect("the hostname parses");
    let conflicts = store
        .reserve_installation_hostnames(std::slice::from_ref(&website))
        .await
        .expect("reserve installation hostnames succeeds");
    assert_eq!(conflicts, [early.spec().routes[0].hostname.clone()]);
    let table = store.routing_table().await.expect("routing table succeeds");
    assert_eq!(table[&id], []);
    store
        .acknowledge_routes(&table)
        .await
        .expect("acknowledge routes succeeds");

    for hostname in ["piqueld.example.com", "api.piqueld.example.com"] {
        assert!(matches!(
            save(&store, app("late", Some(hostname)), false).await,
            Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
        ));
    }
    save(
        &store,
        app("sibling", Some("notpiqueld.example.com")),
        false,
    )
    .await
    .expect("save succeeds");
}

#[tokio::test]
async fn wildcards_keep_the_names_they_serve_from_other_applications() {
    let (_directory, store) = Store::temporary().await;
    save(
        &store,
        app("exact", Some("early.tenants.example.com")),
        false,
    )
    .await
    .expect("save succeeds");
    save(&store, app("tenants", Some("*.tenants.example.com")), false)
        .await
        .expect("save succeeds");
    assert!(matches!(
        save(&store, app("other", Some("late.tenants.example.com")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { hostname })) if hostname == "late.tenants.example.com"
    ));
    save(
        &store,
        app("other", Some("a.late.tenants.example.com")),
        false,
    )
    .await
    .expect("save succeeds");
    let both = ["*.tenants.example.com", "admin.tenants.example.com"];
    save(&store, routed("tenants", &both), false)
        .await
        .expect("save succeeds");
}

#[tokio::test]
async fn environments_of_one_application_cannot_share_a_hostname() {
    let (_directory, store) = Store::temporary().await;
    let saved = save(&store, app("one", Some("site.example.com")), false)
        .await
        .expect("save succeeds");
    let staging = Mutation::CreateEnvironment {
        application: saved.application_id.clone(),
        name: piqueld_core::EnvironmentName::parse("staging").expect("the environment name parses"),
        source: None,
    };
    assert!(matches!(
        store.force(staging).await,
        Err(StoreError::Hostname(HostnameConflict::Sibling { hostname, environment }))
            if hostname == "site.example.com" && environment.as_str() == "production"
    ));
    assert_eq!(
        store
            .environments(&saved.application_id)
            .await
            .expect("environments succeeds")
            .len(),
        1,
        "failed creation rolls back the environment"
    );
}

#[tokio::test]
async fn environments_render_their_own_hostnames_from_variables() {
    let (_directory, store) = Store::temporary().await;
    let template = template(
        "notes",
        "[spec.variables]\ndomain='piquel.fr'\n[spec.environments.production]\n[spec.environments.staging.variables]\ndomain='staging.piquel.fr'\n[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'\n[[spec.routes]]\nhostname='${{ vars.domain }}'\nservice='web'\nport=80",
    );
    let saved = store.save_template(template, false).await;
    let application = saved.application_id.clone();
    let staging = store
        .environments(&application)
        .await
        .expect("environments succeeds")
        .into_iter()
        .find(|environment| environment.name.as_str() == "staging")
        .expect("the item exists");
    let production = store.production(&application).await;
    let mut deployed = Vec::new();
    for environment in [&production, &staging.id] {
        let (MutationResponse::Operation(operation), _) = store
            .accept(
                Actor::Daemon,
                Mutation::deploy(environment.clone()),
                None,
                true,
                None,
            )
            .await
            .expect("accept succeeds")
        else {
            panic!("operation response")
        };
        let rendering = store
            .deployment_snapshot(&operation.operation_id)
            .await
            .expect("deployment snapshot succeeds")
            .rendering
            .expect("rendering is present");
        deployed.push(rendering.application.spec().routes[0].hostname.to_string());
    }
    assert_eq!(deployed, ["piquel.fr", "staging.piquel.fr"]);
    assert!(matches!(
        save(&store, app("other", Some("staging.piquel.fr")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));

    let same = piqueld_core::edit::Variables {
        defaults: [("domain".into(), Variable::String("piquel.fr".into()))].into(),
        ..Default::default()
    };
    let edit = Mutation::Edit {
        id: application,
        edit: Box::new(piqueld_core::edit::ApplicationEdit::Variables(same)),
        deploy: false,
    };
    assert!(matches!(
        store.force(edit).await,
        Err(StoreError::Hostname(HostnameConflict::Sibling { hostname, environment }))
            if hostname == "piquel.fr" && environment.as_str() == "production"
    ));
}

#[tokio::test]
async fn replacing_pending_deployment_releases_only_superseded_hostnames() {
    let (_directory, store) = Store::temporary().await;
    save(&store, app("one", Some("old.example.com")), true)
        .await
        .expect("save succeeds");
    save(&store, app("one", Some("new.example.com")), true)
        .await
        .expect("save succeeds");
    save(&store, app("two", Some("old.example.com")), false)
        .await
        .expect("save succeeds");
    assert!(matches!(
        save(&store, app("three", Some("new.example.com")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));
}

#[tokio::test]
async fn hostname_conflict_rolls_back_deployment_and_replay_receipt() {
    let (_directory, store) = Store::temporary().await;
    save(&store, app("one", Some("taken.example.com")), false)
        .await
        .expect("save succeeds");
    let saved = save(&store, app("two", None), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let result = store
        .accept(
            Actor::Daemon,
            Mutation::Save {
                delete_environments: Vec::new(),
                application: Box::new(ApplicationTemplate::from(&app(
                    "two",
                    Some("taken.example.com"),
                ))),
                expected_application_id: None,
                deploy: true,
            },
            None,
            true,
            Some("conflicting-deploy"),
        )
        .await;
    assert!(matches!(
        result,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));
    assert_eq!(
        store
            .get(&id)
            .await
            .expect("the environment exists")
            .manifest()
            .expect("manifest succeeds")
            .spec()
            .routes,
        [] as [piqueld_core::manifest::Route; 0]
    );
    assert!(
        store
            .latest_operation_for_environment(&id)
            .await
            .expect("latest operation for environment succeeds")
            .is_none()
    );
    store
        .accept(
            Actor::Daemon,
            Mutation::Save {
                delete_environments: Vec::new(),
                application: Box::new(ApplicationTemplate::from(&app(
                    "two",
                    Some("free.example.com"),
                ))),
                expected_application_id: None,
                deploy: true,
            },
            None,
            true,
            Some("conflicting-deploy"),
        )
        .await
        .expect("accept succeeds");
}

#[tokio::test]
async fn concurrent_saves_cannot_claim_the_same_hostname() {
    let (_directory, store) = Store::temporary().await;
    let (one, two) = tokio::join!(
        save(&store, app("one", Some("site.example.com")), false),
        save(&store, app("two", Some("SITE.EXAMPLE.COM.")), false)
    );
    assert!(matches!(
        (&one, &two),
        (
            Ok(_),
            Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
        ) | (
            Err(StoreError::Hostname(HostnameConflict::Reserved { .. })),
            Ok(_)
        )
    ));
    assert_eq!(
        store
            .list(None, 10)
            .await
            .expect("list succeeds")
            .items
            .len(),
        1,
        "failed reservation rolls back the entire save"
    );
}

/// A stopped environment's routes are withdrawn from the gateway, while
/// it keeps their hostnames, certificates and DNS records, which follow
/// the complete table. Deploying it serves them again.
#[tokio::test]
async fn stopped_environments_keep_their_routes_unserved() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), true)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let routes = &input.spec().routes;
    store
        .stage_routes(&id, routes, true, None)
        .await
        .expect("stage routes succeeds");
    let accept = async |mutation| {
        let accepted = store.accept(Actor::Daemon, mutation, None, true, None);
        accepted.await.expect("accepted is present");
    };

    accept(Mutation::Stop { id: id.clone() }).await;
    assert_eq!(
        store.served_table().await.expect("served table succeeds")[&id],
        []
    );
    assert_eq!(
        &store.routing_table().await.expect("routing table succeeds")[&id],
        routes
    );
    store
        .acknowledge_routes(&store.served_table().await.expect("served table succeeds"))
        .await
        .expect("acknowledge routes succeeds");
    assert!(matches!(
        save(&store, app("two", Some("site.example.com")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));

    accept(Mutation::deploy(id.clone())).await;
    assert_eq!(
        &store.served_table().await.expect("served table succeeds")[&id],
        routes
    );
}

/// One hostname's routes read alone agree with the full tables.
#[tokio::test]
async fn one_hostnames_routes_match_the_tables() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let hostname = RouteHostname::parse("site.example.com").expect("the route hostname parses");
    assert_eq!(
        store
            .hostname_routes(&hostname)
            .await
            .expect("hostname routes succeeds"),
        HostnameRoutes::default()
    );
    let routes = &input.spec().routes;
    store
        .stage_routes(&id, routes, true, None)
        .await
        .expect("stage routes succeeds");
    let desired = HostnameRoutes {
        desired: true,
        ..HostnameRoutes::default()
    };
    assert_eq!(
        store
            .hostname_routes(&hostname)
            .await
            .expect("hostname routes succeeds"),
        desired
    );
    store
        .acknowledge_routes(&store.routing_table().await.expect("routing table succeeds"))
        .await
        .expect("acknowledge routes succeeds");
    store
        .track_dns_records(&hostname, false)
        .await
        .expect("track dns records succeeds");
    let applied = HostnameRoutes {
        applied: Some(routes[0].clone()),
        desired: true,
        tracked: true,
    };
    assert_eq!(
        store
            .hostname_routes(&hostname)
            .await
            .expect("hostname routes succeeds"),
        applied
    );
    let installation = Hostname::parse("example.com").expect("the hostname parses");
    store
        .reserve_installation_hostnames(std::slice::from_ref(&installation))
        .await
        .expect("reserve installation hostnames succeeds");
    assert!(
        !store
            .hostname_routes(&hostname)
            .await
            .expect("hostname routes succeeds")
            .desired
    );
}

#[tokio::test]
async fn only_changed_routes_are_acknowledged() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    store
        .stage_routes(&id, &input.spec().routes, true, None)
        .await
        .expect("stage routes succeeds");
    let table = store.routing_table().await.expect("routing table succeeds");
    assert!(
        store
            .acknowledge_routes(&table)
            .await
            .expect("acknowledge routes succeeds")
    );
    assert!(
        !store
            .acknowledge_routes(&table)
            .await
            .expect("acknowledge routes succeeds")
    );
    assert_eq!(
        store.applied_table().await.expect("applied table succeeds"),
        table
    );
    store
        .stage_routes(&id, &[], true, None)
        .await
        .expect("stage routes succeeds");
    let withdrawn = store.routing_table().await.expect("routing table succeeds");
    assert!(
        store
            .acknowledge_routes(&withdrawn)
            .await
            .expect("acknowledge routes succeeds")
    );
    assert_eq!(
        store.applied_table().await.expect("applied table succeeds"),
        withdrawn
    );
}

/// Concurrent acknowledgements run one at a time, in order, so the later
/// table ends up applied whole: the earlier one can't compare against
/// stale routes and leave half of each.
#[tokio::test]
async fn concurrent_acknowledgements_end_with_the_later_table() {
    let (_directory, store) = Store::temporary().await;
    let mut routes = Vec::new();
    for (name, hostname) in [("one", "one.example.com"), ("two", "two.example.com")] {
        let input = app(name, Some(hostname));
        let saved = save(&store, input.clone(), false)
            .await
            .expect("save succeeds");
        let id = store.production(&saved.application_id).await;
        store
            .stage_routes(&id, &[], true, None)
            .await
            .expect("stage routes succeeds");
        routes.push((id, input.spec().routes.clone()));
    }
    let [(one, one_routes), (two, two_routes)] =
        <[_; 2]>::try_from(routes).expect("the value fits");
    let empty = RoutingTable::from([(one.clone(), vec![]), (two.clone(), vec![])]);
    assert_eq!(
        store.applied_table().await.expect("applied table succeeds"),
        empty
    );
    let earlier = RoutingTable::from([(one.clone(), one_routes), (two.clone(), vec![])]);
    let later = RoutingTable::from([(one, vec![]), (two, two_routes)]);

    let held = store.acknowledgements.lock().await;
    let mut first = std::pin::pin!(store.acknowledge_routes(&earlier));
    assert!(futures_util::poll!(first.as_mut()).is_pending());
    let mut second = std::pin::pin!(store.acknowledge_routes(&later));
    assert!(futures_util::poll!(second.as_mut()).is_pending());
    drop(held);
    let (first, second) = tokio::join!(first, second);
    assert!(first.expect("the first item exists") && second.expect("the second item exists"));
    assert_eq!(
        store.applied_table().await.expect("applied table succeeds"),
        later
    );
}

#[tokio::test]
async fn deployed_names_survive_disabled_ingress_and_failed_gateway_withdrawal() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    store
        .stage_routes(&id, &input.spec().routes, true, None)
        .await
        .expect("stage routes succeeds");
    store
        .acknowledge_routes(&store.routing_table().await.expect("routing table succeeds"))
        .await
        .expect("acknowledge routes succeeds");
    save(&store, app("one", None), false)
        .await
        .expect("save succeeds");
    assert!(matches!(
        save(&store, app("two", Some("site.example.com")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));
    store
        .stage_routes(&id, &[], true, None)
        .await
        .expect("stage routes succeeds");
    assert!(
        matches!(
            save(&store, app("two", Some("site.example.com")), false).await,
            Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
        ),
        "last accepted configuration still reserves its host"
    );
    store
        .acknowledge_routes(&store.routing_table().await.expect("routing table succeeds"))
        .await
        .expect("acknowledge routes succeeds");
    save(&store, app("two", Some("site.example.com")), false)
        .await
        .expect("save succeeds");
}

#[tokio::test]
async fn captured_and_fetched_deployments_reserve_hostnames() {
    let (_directory, store) = Store::temporary().await;
    let saved = save(&store, app("one", Some("site.example.com")), true)
        .await
        .expect("save succeeds");
    save(&store, app("one", None), false)
        .await
        .expect("save succeeds");
    assert!(matches!(
        save(&store, app("two", Some("site.example.com")), false).await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));
    save(&store, app("two", Some("taken.example.com")), false)
        .await
        .expect("save succeeds");
    let operation = store
        .operation(&saved.operation_id.expect("operation id is present"))
        .await
        .expect("operation succeeds");
    store.mark_running(&operation.id).await;
    let environment = store
        .get(&operation.environment_id)
        .await
        .expect("the environment exists");
    let fetched = ApplicationTemplate::from(&app("one", Some("taken.example.com")))
        .with_id(environment.application.application.id().clone());
    let rendering = environment
        .render(&fetched, &operation.id)
        .expect("render succeeds");
    assert!(matches!(
        store
            .save_deployment_input(&operation, (&fetched, None), &rendering, (None, None), &[])
            .await,
        Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
    ));
}

#[tokio::test]
async fn superseded_operations_cannot_publish_routes() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), true)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let operation = saved.operation_id.expect("operation id is present");
    store.mark_running(&operation).await;
    save(&store, app("one", Some("new.example.com")), true)
        .await
        .expect("save succeeds");
    assert!(matches!(
        store
            .stage_routes(&id, &input.spec().routes, true, Some(&operation))
            .await,
        Err(StoreError::IllegalTransition)
    ));
    assert!(
        store
            .routing_table()
            .await
            .expect("routing table succeeds")
            .is_empty()
    );
}

#[tokio::test]
async fn withdrawals_precede_cutover_and_repointing_waits_for_readiness() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let mut changed = input.spec().routes.clone();
    let retained = "995".parse().expect("retained listener");
    changed[0].tcp_ports = [retained, "993".parse().expect("removed listener")].into();
    store
        .stage_routes(&id, &changed, true, None)
        .await
        .expect("stage routes succeeds");
    changed[0].target = serde_json::from_value(serde_json::json!({"service":"web","port":3000}))
        .expect("from value succeeds");
    changed[0].tcp_ports = [retained, "587".parse().expect("new listener")].into();
    store
        .stage_routes(&id, &changed, false, None)
        .await
        .expect("stage routes succeeds");
    let table = store.routing_table().await.expect("routing table succeeds");
    assert_eq!(table[&id][0].target.to_string(), "web:80");
    assert_eq!(table[&id][0].tcp_ports, [retained].into());
    store
        .stage_routes(&id, &changed, true, None)
        .await
        .expect("stage routes succeeds");
    assert_eq!(
        store.routing_table().await.expect("routing table succeeds")[&id][0]
            .target
            .to_string(),
        "web:3000"
    );
    store
        .stage_routes(&id, &[], false, None)
        .await
        .expect("stage routes succeeds");
    assert_eq!(
        store.routing_table().await.expect("routing table succeeds")[&id],
        [] as [ValidatedRoute; 0]
    );
}

#[tokio::test]
async fn changing_visibility_withdraws_the_route_until_backends_are_ready() {
    let (_directory, store) = Store::temporary().await;
    let input = app("one", Some("site.example.com"));
    let saved = save(&store, input.clone(), false)
        .await
        .expect("save succeeds");
    let id = store.production(&saved.application_id).await;
    let mut public = input.spec().routes.clone();
    public[0].visibility = piqueld_core::manifest::Visibility::Public;
    store
        .stage_routes(&id, &public, true, None)
        .await
        .expect("stage routes succeeds");
    let private = input.spec().routes.clone();
    store
        .stage_routes(&id, &private, false, None)
        .await
        .expect("stage routes succeeds");
    assert_eq!(
        store.routing_table().await.expect("routing table succeeds")[&id],
        [] as [ValidatedRoute; 0]
    );
    store
        .stage_routes(&id, &private, true, None)
        .await
        .expect("stage routes succeeds");
    assert_eq!(
        store.routing_table().await.expect("routing table succeeds")[&id],
        private
    );
}

#[tokio::test]
async fn route_statuses_are_limited_to_readable_applications() {
    let (_directory, store) = Store::temporary().await;
    let mut statuses = Vec::new();
    let mut applications = Vec::new();
    for (name, hostname) in [("one", "one.example.com"), ("two", "two.example.com")] {
        let input = app(name, Some(hostname));
        let saved = save(&store, input.clone(), false)
            .await
            .expect("save succeeds");
        let application = saved.application_id;
        let route = &input.spec().routes[0];
        statuses.push(RouteStatus {
            tcp_ports: route.tcp_ports.clone(),
            name: None,
            environment_id: store.production(&application).await,
            hostname: hostname.into(),
            visibility: route.visibility,
            dns: piqueld_core::api::DnsRecords::ServerAddresses {
                addresses: Vec::new(),
            },
            dns_state: piqueld_core::api::DnsRecordState::Manual,
            target: route.target.clone(),
            state: "ready".into(),
            message: String::new(),
        });
        applications.push(application);
    }
    let hostnames = |routes: Vec<RouteStatus>| {
        routes
            .into_iter()
            .map(|route| route.hostname)
            .collect::<Vec<_>>()
    };
    let all = store.readable_routes(&Scope::All, statuses.clone()).await;
    assert_eq!(
        hostnames(all.expect("all is present")),
        ["one.example.com", "two.example.com"]
    );
    let one = Scope::one(applications[0].clone());
    let limited = store.readable_routes(&one, statuses.clone()).await;
    assert_eq!(
        hostnames(limited.expect("limited is present")),
        ["one.example.com"]
    );
    let none = store.readable_routes(&Scope::NONE, statuses).await;
    assert_eq!(hostnames(none.expect("none is present")), [] as [String; 0]);
}

/// Saving a manifest that renames a block whose route has a fixed hostname
/// fails, naming the old environment to delete, unless the save confirms its
/// deletion: then the hostname passes to the new environment, and the old
/// one's route leaves what the gateway serves in the same transaction.
/// Deleting the application before the old one is deleted succeeds.
#[tokio::test]
async fn a_confirmed_deletion_hands_its_hostnames_to_the_new_environment() {
    let (_directory, store) = Store::temporary().await;
    let declared = |environment: &str| {
        template(
            "shop",
            &format!(
                "[spec.environments.{environment}]\n[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'\n[[spec.routes]]\nhostname='shop.example.com'\nservice='web'\nport=80"
            ),
        )
    };
    let saved = store.save_template(declared("production"), false).await;
    let production = store.production(&saved.application_id).await;
    let routed = app("shop", Some("shop.example.com"));
    store
        .stage_routes(&production, &routed.spec().routes, true, None)
        .await
        .expect("stage routes succeeds");
    let served = store.served_table().await.expect("served table succeeds");
    store
        .acknowledge_routes(&served)
        .await
        .expect("acknowledge routes succeeds");

    let rename = |delete_environments| {
        Mutation::save_deleting(
            declared("live"),
            Some(saved.application_id.clone()),
            false,
            delete_environments,
        )
    };
    assert!(matches!(
        store.force(rename(Vec::new())).await,
        Err(StoreError::Hostname(HostnameConflict::UndeclaredSibling { environment, .. }))
            if environment.as_str() == "production"
    ));
    let production_name =
        piqueld_core::EnvironmentName::parse("production").expect("the name parses");
    store
        .force(rename(vec![production_name]))
        .await
        .expect("force succeeds");
    let live = store
        .environments(&saved.application_id)
        .await
        .expect("environments succeeds")
        .into_iter()
        .find(|environment| environment.name.as_str() == "live")
        .expect("the renamed environment exists");
    let owner = sqlx::query_scalar!(
        "SELECT environment_id FROM hostname_reservations WHERE hostname='shop.example.com'"
    )
    .fetch_one(&store.pool)
    .await
    .expect("the hostname is reserved");
    assert_eq!(owner, live.id.as_str());
    let served = store.served_table().await.expect("served table succeeds");
    assert_eq!(served[&production], []);
    store
        .acknowledge_routes(&served)
        .await
        .expect("the old environment's withdrawal is acknowledged");
    let delete = Mutation::DeleteApplication {
        id: saved.application_id.clone(),
        environments: ["live", "production"]
            .map(|name| piqueld_core::EnvironmentName::parse(name).expect("the name parses"))
            .to_vec(),
    };
    store
        .force(delete)
        .await
        .expect("deleting the application while the old environment is deleting succeeds");
}

/// Renaming an environment whose route has a fixed hostname, declared or
/// not, hands the hostname to its replacement.
#[tokio::test]
async fn renames_hand_their_hostnames_to_the_replacement() {
    let (_directory, store) = Store::temporary().await;
    let route = "[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'\n[[spec.routes]]\nhostname='{application}.example.com'\nservice='web'\nport=80";
    for (application, block) in [("blog", ""), ("shop", "[spec.environments.production]\n")] {
        let spec = format!("{block}{}", route.replace("{application}", application));
        let saved = store
            .save_template(template(application, &spec), false)
            .await;
        let production = store.production(&saved.application_id).await;
        let rename = Mutation::RenameEnvironment {
            id: production,
            name: piqueld_core::EnvironmentName::parse("live").expect("the name parses"),
        };
        let MutationResponse::Environment(live) =
            store.force(rename).await.expect("the rename succeeds")
        else {
            panic!("environment response")
        };
        let hostname = format!("{application}.example.com");
        let owner = sqlx::query_scalar!(
            "SELECT environment_id FROM hostname_reservations WHERE hostname=?1",
            hostname
        )
        .fetch_one(&store.pool)
        .await
        .expect("the hostname is reserved");
        assert_eq!(owner, live.id.as_str(), "{application}");
    }
}

#[tokio::test]
async fn installation_addresses_never_take_over_routes() {
    let (_directory, store) = Store::temporary().await;
    save(&store, app("blog", Some("mcp.example.com")), false)
        .await
        .expect("save succeeds");
    save(&store, app("tenants", Some("*.apps.example.net")), false)
        .await
        .expect("save succeeds");
    let mcp = |name: &str| crate::Addresses {
        mcp_hostname: Some(Hostname::parse(name).expect("the hostname parses")),
        ..crate::Addresses::default()
    };
    let before = mcp("old.example.com");
    store
        .set_addresses(Actor::Daemon, &before, None)
        .await
        .expect("a free hostname is stored");

    for (hostname, route) in [
        ("mcp.example.com", "mcp.example.com"),
        ("example.com", "mcp.example.com"),
        ("x.apps.example.net", "*.apps.example.net"),
    ] {
        let refused = store
            .set_addresses(Actor::Daemon, &mcp(hostname), None)
            .await;
        assert!(
            matches!(
                &refused,
                Err(StoreError::Hostname(HostnameConflict::Routed { route: holder, .. }))
                    if matches!(&**holder, RouteHolder::Visible { route: held, .. } if held.as_str() == route)
            ),
            "{hostname}: {refused:?}"
        );
    }
    assert_eq!(store.addresses().await.expect("read"), before);
    assert_eq!(
        store.reserved_hostnames().await.expect("read"),
        [Hostname::parse("old.example.com").expect("the hostname parses")]
    );

    assert!(matches!(
        store.check_addresses(Actor::Setup, &mcp("mcp.example.com")).await,
        Err(StoreError::Hostname(HostnameConflict::Routed { route, .. }))
            if *route == RouteHolder::Hidden
    ));

    let mut grants = piqueld_core::access::Grants::default();
    grants
        .grant(
            piqueld_core::access::Permission::Global(
                piqueld_core::access::GlobalPermission::SettingsManage,
            ),
            &Scope::All,
        )
        .expect("the permission is granted");
    let manager = store.seed_caller("manager", &grants).await;
    assert!(matches!(
        store.check_addresses(manager, &mcp("mcp.example.com")).await,
        Err(StoreError::Hostname(HostnameConflict::Routed { route, .. }))
            if *route == RouteHolder::Hidden
    ));

    for hostname in ["old.example.com", "a.old.example.com"] {
        assert!(matches!(
            save(&store, app("late", Some(hostname)), false).await,
            Err(StoreError::Hostname(HostnameConflict::Reserved { .. }))
        ));
    }

    let overridden = crate::Addresses {
        public_url: Some("https://dashboard.example.org".into()),
        ..crate::Addresses::default()
    };
    store
        .set_addresses(Actor::Daemon, &overridden, None)
        .await
        .expect("a free hostname is stored");
    store
        .reserve_installation_hostnames(&[])
        .await
        .expect("a start whose configuration overrides the dashboard reserves none");
    save(&store, app("docs", Some("dashboard.example.org")), false)
        .await
        .expect("save succeeds");
    assert!(matches!(
        store
            .set_addresses(
                Actor::Daemon,
                &crate::Addresses {
                    mcp_hostname: Some(
                        Hostname::parse("dashboard.example.org").expect("the hostname parses")
                    ),
                    ..overridden
                },
                None,
            )
            .await,
        Err(StoreError::Hostname(HostnameConflict::Routed { .. }))
    ));
}
