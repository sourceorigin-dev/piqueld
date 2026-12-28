use super::*;
use crate::ingress::tests::{Engine, application, private_config, request_deployment};
use piqueld_config::TunnelCredentials;
use piqueld_config::dns::provider::{
    DnsProvider, DnsProviderConfig,
    test_provider::{Mimics, Outage, TestProvider},
};
use piqueld_core::{
    EnvironmentId,
    manifest::{RouteHostname, ValidatedRoute},
};
use piqueld_store::{Store, ingress::AcmeChallenge};
use std::sync::Arc;

const PUBLIC: &str = "203.0.113.10";
const TUNNEL: &str = "6ff42ae2-765d-4adf-8112-31c55c1551ef";

/// An ingress whose only provider keeps `example.com` in memory, with
/// private ingress enabled and Docker never called.
struct Harness {
    engine: Engine,
    store: Arc<Store>,
    provider: TestProvider,
    ingress: Ingress,
}

impl Harness {
    async fn new(manage_records: bool) -> Self {
        let engine = Engine::unused().await;
        let provider = TestProvider::new(&["example.com"]);
        let ingress = Self::ingress(&engine, &provider, manage_records, None).await;
        ingress.converged();
        Self {
            store: Arc::clone(&engine.store),
            engine,
            provider,
            ingress,
        }
    }

    /// A manager of `engine`'s store and `provider`'s zone.
    async fn ingress(
        engine: &Engine,
        provider: &TestProvider,
        manage_records: bool,
        tunnel: Option<TunnelCredentials>,
    ) -> Ingress {
        let ingress = Self::undiscovered(engine, provider, manage_records, tunnel);
        ingress.certificates.dns.discover().await;
        ingress
    }

    /// [`Self::ingress`] before it has discovered any zone, as right after
    /// a restart.
    fn undiscovered(
        engine: &Engine,
        provider: &TestProvider,
        manage_records: bool,
        tunnel: Option<TunnelCredentials>,
    ) -> Ingress {
        engine
            .ingress(true)
            .with_dns(
                &piqueld_config::DnsConfig {
                    providers: vec![DnsProviderConfig {
                        provider: DnsProvider::Test(provider.clone()),
                        manage_records,
                        name: None,
                    }],
                },
                piqueld_core::api::AcmeSettings::default(),
            )
            .expect("the ingress builds with DNS")
            .with_private(&private_config())
            .with_tunnel(&tunnel.map_or_default(piqueld_config::TunnelConfig::Configured))
            .with_public_addresses(&[PUBLIC.parse().expect("the value parses")])
    }

    /// Another manager of this store and zone, as after a restart, before its
    /// gateway has converged.
    async fn restart(&self, tunnel: Option<TunnelCredentials>) -> Ingress {
        Self::ingress(&self.engine, &self.provider, true, tunnel).await
    }

    /// Sets the apps node's tailnet addresses.
    async fn node_addresses(&self, addresses: &[&str]) {
        self.ingress.health.write().await.private.addresses =
            addresses.iter().map(|a| (*a).to_owned()).collect();
    }

    /// Saves an application, returning its environment and the route to
    /// `host` with `visibility`.
    async fn route(&self, host: &str, visibility: &str) -> (EnvironmentId, ValidatedRoute) {
        let name = host
            .trim_start_matches("*.")
            .split('.')
            .next()
            .expect("the next item exists");
        let app = application(name, host, "body");
        let (id, _) = request_deployment(&self.store, crate::api::Actor::Daemon, app.clone()).await;
        let mut manifest = app.to_manifest();
        manifest.spec.routes[0].visibility = visibility.parse().expect("the value parses");
        let route = manifest
            .validate()
            .expect("the manifest validates")
            .spec()
            .routes[0]
            .clone();
        (id, route)
    }

    /// Stages `routes` as a deployment does, `ready` or not.
    async fn stage(&self, id: &EnvironmentId, routes: &[ValidatedRoute], ready: bool) {
        self.store
            .stage_routes(id, routes, ready, None)
            .await
            .expect("stage routes succeeds");
    }

    /// Saves an application routing `host` publicly, and stages and applies
    /// the route as a deployment and the gateway do.
    async fn applied(&self, host: &str) -> EnvironmentId {
        let (id, route) = self.route(host, "public").await;
        self.stage(&id, &[route], true).await;
        self.apply().await;
        id
    }

    /// Acknowledges the desired table, as the gateway does once applied.
    async fn apply(&self) {
        let table = self
            .store
            .routing_table()
            .await
            .expect("the routing table loads");
        self.store
            .acknowledge_routes(&table)
            .await
            .expect("acknowledge routes succeeds");
    }

    /// One reconciliation pass of `ingress` over every hostname, returning
    /// whether each succeeded.
    async fn pass_of(ingress: &Ingress) -> bool {
        let plan = ingress.plan_records().await.expect("plan records succeeds");
        let every = plan.keys().cloned().collect();
        ingress
            .reconcile_records(&plan, &every, &CancellationToken::new())
            .await
            .expect("reconcile records succeeds")
            .is_empty()
    }

    async fn pass(&self) -> bool {
        Self::pass_of(&self.ingress).await
    }

    fn state(&self, host: &str) -> RouteDns {
        self.ingress
            .route_dns(&RouteHostname::parse(host).expect("the route hostname parses"))
    }

    /// Phases of the journal actions that started since the last call.
    async fn journaled(&self, since: &mut i64) -> Vec<String> {
        let mut events = self
            .store
            .events(None, None, 100)
            .await
            .expect("the events load")
            .items;
        events.retain(|event| event.id > *since);
        *since = events.iter().map(|event| event.id).max().unwrap_or(*since);
        events.sort_by_key(|event| event.id);
        events
            .into_iter()
            .filter(|event| event.kind == piqueld_core::EventKind::ActionStarted)
            .map(|event| {
                event
                    .phase
                    .map_or_else(String::new, |phase| phase.to_string())
            })
            .collect()
    }

    /// Asserts that nothing changed at the provider since the last check.
    fn unchanged(&self) {
        assert_eq!(self.provider.changes(), Vec::<String>::new());
    }

    /// Forgets the changes made at the provider so far.
    fn forget_changes(&self) {
        drop(self.provider.changes());
    }

    /// Changes the address of `host` by hand, as drift piqueld must notice.
    fn drift(&self, host: &str) {
        let drifted = self.provider.found(host).expect("the provider has records");
        self.provider
            .set(
                host,
                Some(&drifted[0].id),
                &Record::A("198.51.100.7".parse().expect("the value parses")),
            )
            .expect("the variable is set");
        self.forget_changes();
    }

    /// Saves a challenge record at `name` in `zone`, holding `value`, as an
    /// earlier attempt left it.
    async fn save_challenge(
        &self,
        name: &str,
        zone: &str,
        value: &str,
        record_id: Option<String>,
    ) -> AcmeChallenge {
        let challenge = AcmeChallenge {
            name: name.into(),
            zone: Hostname::parse(zone).expect("the hostname parses"),
            value: value.into(),
            record_id,
        };
        self.store
            .save_acme_challenge(&challenge)
            .await
            .expect("save acme challenge succeeds");
        challenge
    }

    /// Writes a TXT record `value` at `name` in `example.com`, and saves it
    /// by ID as a challenge record an earlier attempt left.
    async fn leftover(&self, name: &str, value: &str) {
        self.provider.insert(name, Record::Txt(value.into()));
        let id = self.provider.found(name).expect("the provider has records")[0]
            .id
            .clone();
        self.save_challenge(name, "example.com", value, Some(id.0))
            .await;
    }

    /// The ownership record of `host` for this installation.
    fn owner(&self, host: &str) -> String {
        format!(
            "_piqueld.{host} TXT {:?}",
            self.store.instance_id().as_str()
        )
    }
}

/// The credentials of the tunnel `TUNNEL`.
fn tunnel() -> TunnelCredentials {
    TunnelCredentials {
        id: TUNNEL.parse().expect("the value parses"),
        file: "{}".into(),
    }
}

impl Ingress {
    /// Marks the gateway as converged with this configuration.
    fn converged(&self) {
        self.gateway_converged
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn changes_update_in_place_and_delete_before_creating() {
    let found = |id: &str, record: Record| Found {
        id: RecordId(id.into()),
        record,
        proxied: false,
    };
    let a = |last: u8| Record::A(std::net::Ipv4Addr::new(192, 0, 2, last));
    let cname = Record::Cname {
        target: Hostname::parse("x.cfargotunnel.com").expect("the hostname parses"),
        proxied: true,
    };
    let current = [found("1", a(1)), found("2", a(2)), found("3", a(2))];
    assert_eq!(
        Changes::between(&current, &BTreeSet::from([a(2), a(3)])),
        Changes {
            update: vec![(RecordId("1".into()), a(3))],
            delete: vec![RecordId("3".into())],
            create: Vec::new(),
        }
    );
    assert_eq!(
        Changes::between(&current[..1], &BTreeSet::from([cname.clone()])),
        Changes {
            update: Vec::new(),
            delete: vec![RecordId("1".into())],
            create: vec![cname],
        }
    );
    assert!(Changes::between(&current[..2], &BTreeSet::from([a(1), a(2)])).is_empty());
    let proxied = Found {
        proxied: true,
        ..found("4", a(1))
    };
    assert_eq!(
        Changes::between(&[proxied], &BTreeSet::from([a(1)])),
        Changes {
            update: vec![(RecordId("4".into()), a(1))],
            ..Changes::default()
        }
    );
}

/// A failed hostname is retried on its own, a minute after its pass ended
/// and then less often, while the others wait for their plan to change or
/// the next repair.
#[test]
fn failed_hostnames_back_off_while_others_wait_for_a_repair() {
    let hostname = |name: &str| RouteHostname::parse(name).expect("the route hostname parses");
    let (failing, working) = (hostname("a.example.com"), hostname("b.example.com"));
    let mut plan = BTreeMap::from([
        (failing.clone(), Plan::Manual),
        (working.clone(), Plan::Manual),
    ]);
    let mut schedule = Schedule::new(REPAIR, RETRY);
    let start = Instant::now();
    let ms = |seconds: u64| i64::try_from(seconds * 1000).expect("the seconds fit");
    let mut pass =
        |plan: &BTreeMap<RouteHostname, Plan>, seconds, took, failed: &[&RouteHostname]| {
            let started = start + Duration::from_secs(seconds);
            let due = schedule.due(plan, started, ms(seconds));
            let failed = failed.iter().map(|hostname| (*hostname).clone()).collect();
            schedule.record(plan.clone(), &due, failed, started, ms(seconds + took));
            due.into_iter().collect::<Vec<_>>()
        };
    assert_eq!(
        pass(&plan, 0, 90, &[&failing]),
        [failing.clone(), working.clone()]
    );
    assert_eq!(pass(&plan, 100, 0, &[]), []);
    assert_eq!(
        pass(&plan, 150, 0, &[&failing]),
        std::slice::from_ref(&failing)
    );
    assert_eq!(pass(&plan, 200, 0, &[]), []);
    let added = hostname("c.example.com");
    plan.insert(added.clone(), Plan::Manual);
    assert_eq!(pass(&plan, 210, 0, &[]), [added]);
    assert_eq!(pass(&plan, 270, 0, &[]), std::slice::from_ref(&failing));
    assert_eq!(pass(&plan, 300, 0, &[]).len(), 3);
}

#[tokio::test]
async fn records_are_written_once_applied_and_never_on_foreign_names() {
    let harness = Harness::new(true).await;
    let (id, public) = harness.route("www.example.com", "public").await;

    harness
        .stage(&id, std::slice::from_ref(&public), true)
        .await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::Pending
    );
    harness.unchanged();

    harness.apply().await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.dump(),
        [
            harness.owner("www.example.com"),
            format!("www.example.com A {PUBLIC}")
        ]
    );
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::Managed
    );
    let mut since = 0;
    assert_eq!(harness.journaled(&mut since).await, ["ingress_dns_create"]);
    harness.forget_changes();
    assert!(harness.pass().await);
    harness.unchanged();
    assert_eq!(harness.journaled(&mut since).await, Vec::<String>::new());

    harness.drift("www.example.com");
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.changes(),
        [format!("write www.example.com A {PUBLIC}")]
    );
    assert_eq!(harness.journaled(&mut since).await, ["ingress_dns_update"]);

    let (other, taken) = harness.route("taken.example.com", "public").await;
    harness.provider.insert(
        "taken.example.com",
        Record::A("198.51.100.1".parse().expect("the value parses")),
    );
    harness.stage(&other, &[taken], true).await;
    harness.apply().await;
    assert!(harness.pass().await);
    harness.unchanged();
    let conflict = harness.state("taken.example.com");
    assert_eq!(conflict.state, DnsRecordState::DnsConflict);
    assert!(
        conflict
            .message
            .expect("the message is set")
            .contains("A 198.51.100.1"),
        "conflict names the record"
    );
}

/// Of two installations claiming a free name at once, one that sees the
/// other's claim withdraws its own and writes no addresses.
#[tokio::test]
async fn a_name_claimed_at_the_same_time_is_left_to_the_other_installation() {
    let harness = Harness::new(true).await;
    let rival = Record::Txt("other-installation".into());
    harness
        .provider
        .rival("_piqueld.www.example.com", rival.clone());
    harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.dump(),
        [format!("_piqueld.www.example.com {rival}")]
    );
    let conflict = harness.state("www.example.com");
    assert_eq!(conflict.state, DnsRecordState::DnsConflict);
    assert!(
        conflict
            .message
            .expect("the message is set")
            .starts_with("Another installation claimed"),
        "conflict says why"
    );
    let events = harness
        .store
        .events(None, None, 100)
        .await
        .expect("the events load")
        .items;
    assert!(
        events
            .iter()
            .all(|event| event.kind != piqueld_core::EventKind::ActionFailed)
    );
}

/// A claim that lost a race but could not be deleted then is deleted by a
/// later pass, instead of leaving both claims in conflict for good.
#[tokio::test]
async fn a_claim_whose_withdrawal_failed_is_withdrawn_by_the_next_pass() {
    let harness = Harness::new(true).await;
    let rival = Record::Txt("other-installation".into());
    let owner = "_piqueld.www.example.com";
    harness.provider.rival(owner, rival.clone());
    harness.provider.fail(Some(Outage::Delete));
    harness.applied("www.example.com").await;
    assert!(!harness.pass().await);
    assert_eq!(
        harness.provider.dump(),
        [harness.owner("www.example.com"), format!("{owner} {rival}")]
    );

    harness.provider.fail(None);
    assert!(harness.pass().await);
    assert_eq!(harness.provider.dump(), [format!("{owner} {rival}")]);
    let conflict = harness.state("www.example.com");
    assert_eq!(conflict.state, DnsRecordState::DnsConflict);
    assert!(harness.pass().await);
    assert!(harness.ingress.withdrawing.lock().is_empty());
}

/// With a provider that stages changes, a withdrawal whose publish failed
/// is published by the next pass, though the claim is no longer listed.
#[tokio::test]
async fn a_staged_withdrawal_is_published_by_the_next_pass() {
    let harness = Harness::new(true).await;
    harness.provider.mimic(Mimics::Ovh);
    let rival = Record::Txt("other-installation".into());
    let owner = "_piqueld.www.example.com";
    harness.provider.rival(owner, rival.clone());
    harness.provider.fail(Some(Outage::Publish));
    harness.applied("www.example.com").await;
    assert!(!harness.pass().await);
    assert_eq!(harness.provider.dump(), [format!("{owner} {rival}")]);

    harness.provider.fail(None);
    harness.forget_changes();
    assert!(harness.pass().await);
    assert_eq!(harness.provider.changes(), ["publish"]);
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::DnsConflict
    );
    assert!(harness.ingress.withdrawing.lock().is_empty());
    assert!(harness.pass().await);
    assert_eq!(harness.provider.changes(), Vec::<String>::new());
}

/// Challenge records saved before a restart are deleted by the next pass:
/// by ID once known, else by value, leaving other TXT values alone.
#[tokio::test]
async fn saved_challenge_records_are_deleted_after_a_restart() {
    let harness = Harness::new(true).await;
    let txt = |value: &str| Record::Txt(value.into());
    harness
        .leftover("_acme-challenge.www.example.com", "created")
        .await;
    let unanswered = "_acme-challenge.example.com";
    harness.provider.insert(unanswered, txt("unanswered"));
    harness.provider.insert(unanswered, txt("someone else's"));
    harness
        .save_challenge(unanswered, "example.com", "unanswered", None)
        .await;
    let elsewhere = harness
        .save_challenge(
            "_acme-challenge.elsewhere.test",
            "elsewhere.test",
            "kept",
            Some("1".into()),
        )
        .await;

    let restarted = Harness::undiscovered(&harness.engine, &harness.provider, true, None);
    let token = CancellationToken::new();
    restarted
        .maintain_certificates(&BTreeSet::new(), &BTreeSet::new(), 0, &token)
        .await;
    assert_eq!(
        harness.provider.dump(),
        [format!("{unanswered} {}", txt("someone else's"))]
    );
    assert_eq!(
        harness
            .store
            .acme_challenges()
            .await
            .expect("acme challenges succeeds"),
        [elsewhere]
    );
    let mut since = 0;
    let journaled = harness.journaled(&mut since).await;
    assert_eq!(journaled, ["ingress_certificate_challenge_delete"; 2]);
}

/// A leftover challenge record that keeps failing to delete is retried with
/// a doubling delay, not on every pass, and deleted once it can be.
#[tokio::test]
async fn failing_challenge_deletions_back_off() {
    let harness = Harness::new(true).await;
    harness
        .leftover("_acme-challenge.www.example.com", "left")
        .await;
    harness.provider.fail(Some(Outage::Delete));

    let (token, unneeded) = (CancellationToken::new(), BTreeSet::new());
    let pass = |now| {
        harness
            .ingress
            .maintain_certificates(&unneeded, &unneeded, now, &token)
    };
    let (minute, mut since) = (60_000, 0);
    for (now, attempts) in [(0, 1), (minute / 2, 0), (minute, 1), (2 * minute, 0)] {
        pass(now).await;
        assert_eq!(harness.journaled(&mut since).await.len(), attempts, "{now}");
    }
    harness.provider.fail(None);
    pass(3 * minute).await;
    assert_eq!(harness.journaled(&mut since).await.len(), 1);
    assert_eq!(harness.provider.dump(), Vec::<String>::new());
    assert_eq!(
        harness
            .store
            .acme_challenges()
            .await
            .expect("acme challenges succeeds"),
        []
    );
}

#[tokio::test]
async fn wildcards_get_records_with_ownership_beside_their_parent() {
    let harness = Harness::new(true).await;
    harness.applied("*.tenants.example.com").await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.dump(),
        [
            harness.owner("_wildcard.tenants.example.com"),
            format!("*.tenants.example.com A {PUBLIC}"),
        ]
    );
    assert_eq!(
        harness.state("*.tenants.example.com").state,
        DnsRecordState::Managed
    );
}

#[tokio::test]
async fn visibility_changes_withdraw_before_repointing() {
    let harness = Harness::new(true).await;
    let (id, public) = harness.route("www.example.com", "public").await;
    harness
        .stage(&id, std::slice::from_ref(&public), true)
        .await;
    harness.apply().await;
    assert!(harness.pass().await);
    harness.forget_changes();

    let mut private = public.clone();
    private.visibility = Visibility::Private;
    harness
        .node_addresses(&["100.64.0.5", "fd7a:115c:a1e0::5"])
        .await;
    harness
        .stage(&id, std::slice::from_ref(&private), false)
        .await;
    assert!(harness.pass().await);
    harness.unchanged();
    harness.apply().await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.changes(),
        [
            format!("delete www.example.com A {PUBLIC}"),
            format!("delete {}", harness.owner("www.example.com")),
        ]
    );
    let mut since = 0;
    assert_eq!(
        harness.journaled(&mut since).await,
        ["ingress_dns_create", "ingress_dns_delete"]
    );
    harness
        .stage(&id, std::slice::from_ref(&private), true)
        .await;
    harness.apply().await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.dump(),
        [
            harness.owner("www.example.com"),
            "www.example.com A 100.64.0.5".into(),
            "www.example.com AAAA fd7a:115c:a1e0::5".into(),
        ]
    );
    harness
        .node_addresses(&["100.64.0.9", "fd7a:115c:a1e0::5"])
        .await;
    harness.forget_changes();
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.changes(),
        ["write www.example.com A 100.64.0.9"]
    );
    harness.node_addresses(&[]).await;
    assert!(harness.pass().await);
    harness.unchanged();
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::Pending
    );

    harness.stage(&id, &[], true).await;
    harness.apply().await;
    let restarted = harness.restart(None).await;
    restarted.converged();
    assert!(Harness::pass_of(&restarted).await);
    assert_eq!(harness.provider.dump(), Vec::<String>::new());
    assert!(
        harness
            .store
            .dns_records()
            .await
            .expect("the dns records load")
            .is_empty()
    );
}

#[tokio::test]
async fn tunnel_mode_replaces_addresses_with_a_proxied_cname() {
    let harness = Harness::new(true).await;
    harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    let tunnel = harness.restart(Some(tunnel())).await;
    harness.forget_changes();
    assert!(Harness::pass_of(&tunnel).await);
    harness.unchanged();
    tunnel.converged();
    assert!(Harness::pass_of(&tunnel).await);
    assert_eq!(
        harness.provider.changes(),
        [
            format!("delete www.example.com A {PUBLIC}"),
            format!("write www.example.com CNAME (proxied) {TUNNEL}.cfargotunnel.com"),
        ]
    );
}

#[tokio::test]
async fn failures_keep_records_and_unmanaged_zones_stay_manual() {
    let harness = Harness::new(true).await;
    harness.applied("www.example.com").await;
    harness.provider.fail(Some(Outage::All));
    assert!(!harness.pass().await, "a failed pass is retried sooner");
    let failed = harness.state("www.example.com");
    assert_eq!(failed.state, DnsRecordState::Pending);
    assert!(
        failed
            .message
            .expect("the message is set")
            .contains("retries")
    );
    harness.provider.fail(None);
    assert!(harness.pass().await);
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::Managed
    );

    let manual = Harness::new(false).await;
    manual.applied("www.example.com").await;
    assert!(manual.pass().await);
    manual.unchanged();
    assert_eq!(
        manual.state("www.example.com").state,
        DnsRecordState::Manual
    );
}

#[tokio::test]
async fn disabled_ingress_deletes_records_once_the_gateway_stopped() {
    let harness = Harness::new(true).await;
    harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    harness.forget_changes();
    harness.store.assume_settings(|settings| {
        settings.ingress.public = false;
        settings.ingress.private = false;
    });
    harness.ingress.refresh_listeners();
    assert!(harness.pass().await);
    harness.unchanged();
    harness.ingress.converged();
    assert!(harness.pass().await);
    assert_eq!(harness.provider.dump(), Vec::<String>::new());
}

#[tokio::test]
async fn names_another_installation_claims_are_never_changed() {
    let harness = Harness::new(true).await;
    let id = harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    harness
        .provider
        .insert("_piqueld.www.example.com", Record::Txt("other".into()));
    harness.drift("www.example.com");
    assert!(harness.pass().await);
    harness.unchanged();
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::DnsConflict
    );
    harness.stage(&id, &[], true).await;
    harness.apply().await;
    assert!(harness.pass().await);
    assert_eq!(
        harness.provider.changes(),
        [format!("delete {}", harness.owner("www.example.com"))]
    );
    assert_eq!(
        harness.provider.dump(),
        [
            "www.example.com A 198.51.100.7",
            "_piqueld.www.example.com TXT \"other\"",
        ]
    );
}

#[tokio::test]
async fn staged_changes_are_published_after_a_failed_publish() {
    let harness = Harness::new(true).await;
    harness.provider.mimic(Mimics::Ovh);
    let id = harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    harness.forget_changes();
    harness.stage(&id, &[], true).await;
    harness.apply().await;
    harness.provider.fail(Some(Outage::Publish));
    assert!(!harness.pass().await);
    harness.forget_changes();
    harness.provider.fail(None);
    assert!(harness.pass().await);
    assert_eq!(harness.provider.changes(), ["publish"]);
    assert!(
        harness
            .store
            .dns_records()
            .await
            .expect("the dns records load")
            .is_empty()
    );
    assert!(harness.pass().await);
    harness.unchanged();
}

#[tokio::test]
async fn a_route_changed_during_a_pass_waits_for_the_next_one() {
    let harness = Harness::new(true).await;
    let id = harness.applied("www.example.com").await;
    let plan = harness
        .ingress
        .plan_records()
        .await
        .expect("plan records succeeds");
    let every = plan.keys().cloned().collect();
    harness.stage(&id, &[], true).await;
    harness.apply().await;
    harness
        .ingress
        .reconcile_records(&plan, &every, &CancellationToken::new())
        .await;
    harness.unchanged();
    assert_eq!(
        harness.state("www.example.com").state,
        DnsRecordState::Pending
    );
}

#[tokio::test]
async fn tunnel_routes_wait_in_zones_that_cannot_proxy() {
    let harness = Harness::new(true).await;
    harness.provider.mimic(Mimics::Ovh);
    harness.applied("www.example.com").await;
    let tunnel = harness.restart(Some(tunnel())).await;
    tunnel.converged();
    assert!(Harness::pass_of(&tunnel).await);
    harness.unchanged();
    let state = tunnel
        .route_dns(&RouteHostname::parse("www.example.com").expect("the route hostname parses"));
    assert_eq!(state.state, DnsRecordState::Pending);
    assert!(
        state
            .message
            .expect("the message is set")
            .contains("Cloudflare")
    );
}

#[tokio::test]
async fn the_webhook_hostname_gets_a_public_routes_records() {
    let harness = Harness::new(true).await;
    let hooks = Hostname::parse("hooks.example.com").expect("the hostname parses");
    let direct = harness
        .restart(None)
        .await
        .with_webhooks(Some(hooks.clone()));
    direct.converged();
    assert!(Harness::pass_of(&direct).await);
    assert_eq!(
        harness.provider.dump(),
        [
            harness.owner("hooks.example.com"),
            format!("hooks.example.com A {PUBLIC}")
        ]
    );
    let tunneled = harness
        .restart(Some(tunnel()))
        .await
        .with_webhooks(Some(hooks));
    tunneled.converged();
    harness.forget_changes();
    assert!(Harness::pass_of(&tunneled).await);
    assert_eq!(
        harness.provider.changes(),
        [
            format!("delete hooks.example.com A {PUBLIC}"),
            format!("write hooks.example.com CNAME (proxied) {TUNNEL}.cfargotunnel.com"),
        ]
    );
}

/// A preview reads each public hostname's records as a pass would and
/// writes nothing; saving the addresses then repoints the owned records on
/// the next pass.
#[tokio::test]
async fn previews_say_what_new_public_addresses_change_without_writing() {
    let harness = Harness::new(true).await;
    harness.applied("www.example.com").await;
    assert!(harness.pass().await);
    harness.applied("fresh.example.com").await;
    let (other, taken) = harness.route("taken.example.com", "public").await;
    harness.provider.insert(
        "taken.example.com",
        Record::A("198.51.100.1".parse().expect("the value parses")),
    );
    harness.stage(&other, &[taken], true).await;
    harness.apply().await;
    harness.forget_changes();

    let preview = async |addresses: &[&str]| {
        let addresses: Vec<IpAddr> = addresses
            .iter()
            .map(|address| address.parse().expect("the address parses"))
            .collect();
        let previews = harness
            .ingress
            .preview_public_records(&addresses, harness.ingress.public_traffic())
            .await
            .expect("the preview reads the store");
        previews
            .into_iter()
            .map(|(environment, records)| {
                assert!(environment.is_some(), "every hostname here is a route's");
                (
                    records.hostname,
                    records.change,
                    records.current,
                    records.desired,
                )
            })
            .collect::<Vec<_>>()
    };
    let a = |address: &str| vec![format!("A {address}")];
    assert_eq!(
        preview(&[PUBLIC]).await,
        [
            (
                "fresh.example.com".into(),
                RecordChange::Create,
                vec![],
                a(PUBLIC)
            ),
            (
                "taken.example.com".into(),
                RecordChange::Conflict,
                a("198.51.100.1"),
                a(PUBLIC)
            ),
            (
                "www.example.com".into(),
                RecordChange::Unchanged,
                a(PUBLIC),
                a(PUBLIC)
            ),
        ]
    );
    let moved = "198.51.100.20";
    assert_eq!(
        preview(&[moved]).await[2],
        (
            "www.example.com".into(),
            RecordChange::Update,
            a(PUBLIC),
            a(moved)
        )
    );
    let cleared: Vec<_> = preview(&[])
        .await
        .into_iter()
        .map(|(_, change, ..)| change)
        .collect();
    assert_eq!(
        cleared,
        [
            RecordChange::Manual,
            RecordChange::Manual,
            RecordChange::Release
        ]
    );
    harness.unchanged();

    harness
        .ingress
        .set_public_addresses(vec![moved.parse().expect("the address parses")]);
    assert!(harness.pass().await);
    assert!(
        harness
            .provider
            .dump()
            .contains(&format!("www.example.com A {moved}")),
        "{:?}",
        harness.provider.dump()
    );
}
