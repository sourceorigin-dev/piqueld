//! Routes on Tailscale Services' `ts.net` hostnames, whose certificates come
//! from the apps node instead of DNS-01.
use super::*;
use piqueld_config::tailscale::FakeLocalApi;

/// The hostname of `svc:notes` in the apps node's tailnet.
const NOTES: &str = "notes.tail1234.ts.net";

/// A private ingress whose apps node is `fake`, reached through a link at the
/// node's socket.
fn ingress_with_node(engine: &Engine, fake: &FakeLocalApi) -> Ingress {
    let ingress = engine.ingress(true).with_private(&private_config());
    let socket = node::Node::socket(&ingress.directory);
    std::fs::create_dir_all(socket.parent().expect("the socket has a directory"))
        .expect("the run directory is created");
    std::os::unix::fs::symlink(fake.socket(), &socket).expect("the socket is linked");
    ingress
}

#[tokio::test]
async fn a_tailscale_service_gets_its_certificate_from_the_apps_node() {
    let key = rcgen::KeyPair::generate().expect("the key is generated");
    let certificate = rcgen::CertificateParams::new(vec![NOTES.to_owned()])
        .expect("the parameters are valid")
        .self_signed(&key)
        .expect("the certificate is signed");
    let sec1 = openssl::pkey::PKey::private_key_from_pem(key.serialize_pem().as_bytes())
        .and_then(|key| key.ec_key()?.private_key_to_pem())
        .expect("the key converts to SEC 1, as tailscaled writes it");
    let pair = format!(
        "{}{}",
        String::from_utf8(sec1).expect("PEM is ASCII"),
        certificate.pem()
    );
    let path = format!("/localapi/v0/cert/{NOTES}?type=pair&min_validity=0s");
    let fake = FakeLocalApi::serve(&[(&path, 200, &pair)]).expect("the fake serves");
    let engine = Engine::unused().await;
    let ingress = ingress_with_node(&engine, &fake);
    let desired = [RouteHostname::parse(NOTES).expect("the hostname parses")].into();

    ingress
        .maintain_certificates(&desired, now_ms(), &CancellationToken::new())
        .await;

    let loaded = ingress.certificates.loaded();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].0, certificate.pem());
    drop(fake);
    let restarted = engine.ingress(true).with_private(&private_config());
    restarted
        .maintain_certificates(&desired, now_ms(), &CancellationToken::new())
        .await;
    assert_eq!(restarted.certificates.loaded(), loaded);
    assert_eq!(
        restarted
            .certificates
            .problem(&desired.first().cloned().expect("one hostname")),
        None
    );
}

#[tokio::test]
async fn an_unapproved_tailscale_service_says_what_to_approve() {
    let fake = FakeLocalApi::serve(&[]).expect("the fake serves");
    let engine = Engine::unused().await;
    let ingress = ingress_with_node(&engine, &fake);
    let hostname = RouteHostname::parse(NOTES).expect("the hostname parses");

    ingress
        .maintain_certificates(
            &[hostname.clone()].into(),
            now_ms(),
            &CancellationToken::new(),
        )
        .await;

    let problem = ingress
        .certificates
        .problem(&hostname)
        .expect("the certificate failed");
    assert!(
        problem.contains("svc:notes must be defined in the Tailscale admin console"),
        "{problem}"
    );
}
