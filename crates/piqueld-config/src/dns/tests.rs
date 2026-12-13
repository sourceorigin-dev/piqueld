use super::*;
use provider::{
    DnsProvider,
    test_provider::{Outage, TestProvider},
};

fn host(name: &str) -> Hostname {
    Hostname::parse(name).expect("the hostname parses")
}

fn provider(zone: &str) -> DnsProviderConfig {
    DnsProvider::Test(TestProvider::new(&[zone])).into()
}

#[tokio::test]
async fn replacing_providers_keeps_the_zones_of_unchanged_ones() {
    let (kept, removed) = (provider("kept.test"), provider("removed.test"));
    let dns = Dns::new(vec![kept.clone(), removed]).expect("the client builds");
    dns.discover().await;
    let zone = async |name: &str| {
        let owner = dns.zone_for(&host(name)).await;
        owner.map(|(owner, zone)| (owner.manage_records, zone.name.to_string()))
    };
    let kept = DnsProviderConfig {
        manage_records: true,
        ..kept
    };

    let changed = dns.replace(vec![provider("added.test"), kept], None).await;

    assert!(changed);
    assert_eq!(zone("a.kept.test").await, Ok((true, "kept.test".into())));
    assert_eq!(
        zone("a.removed.test").await,
        Err(ZoneError::NoZone(host("a.removed.test")))
    );
    assert_eq!(
        zone("a.added.test").await,
        Err(ZoneError::NoZone(host("a.added.test"))),
        "a new provider waits for its discovery"
    );
    dns.refresh().await;
    assert_eq!(zone("a.added.test").await, Ok((false, "added.test".into())));
}

#[tokio::test]
async fn checked_credentials_replace_a_failed_discovery() {
    let test = TestProvider::new(&["fixed.test"]);
    let config = DnsProviderConfig::from(DnsProvider::Test(test.clone()));
    let dns = Dns::new(vec![config.clone()]).expect("the client builds");
    test.fail(Some(Outage::All));
    dns.discover().await;
    test.fail(None);

    let checked = (dns.check(config.provider.clone()).await).expect("the check lists the zones");
    let changed = dns.replace(vec![config], Some(checked)).await;

    assert!(changed);
    let [status] = dns.status().await.try_into().expect("one provider");
    assert_eq!(status.zones, ["fixed.test"]);
    assert!(status.healthy, "{}", status.message);
}

#[tokio::test]
async fn dashboard_zone_survives_credential_rotation_but_not_removal_or_duplicate_ownership() {
    let name = DnsProviderName::parse("main").expect("account");
    let other = DnsProviderName::parse("other").expect("account");
    let hostname = host("dashboard.apps.example.com");
    let mut account = provider("apps.example.com");
    account.name = Some(name.clone());
    let dns = Dns::new(vec![provider("example.com"), account]).expect("the client builds");
    let rotated = dns
        .check(provider("apps.example.com").provider)
        .await
        .expect("checked");
    assert!(dns.preserves_zone(&hostname, &name, Some(&rotated)).await);
    assert!(!dns.preserves_zone(&hostname, &name, None).await);
    assert!(!dns.preserves_zone(&hostname, &other, Some(&rotated)).await);
}
