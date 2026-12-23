use super::{Github, GithubError};
use axum::http::{HeaderMap, StatusCode};
use axum::{
    Json, Router,
    extract::Path,
    routing::{get, post},
};
use base64::Engine as _;
use piqueld_core::github::{GithubAppCode, GithubAppStart, GithubLogin};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A GitHub API that converts any manifest code into the app `piqueld-test`
/// of the organization `example`, is installed on `example/private` only,
/// and issues the token `ghs_test` to requests signed by `key`, counting
/// them in `issued`. As the app, it lists that installation, without push
/// events, and one failed `ping` delivery, and keeps the webhook
/// configuration that requests signed by `key` set, with a JSON content type
/// and a 64-character secret, which it returns.
async fn fake_github(
    store: Arc<piqueld_store::Store>,
    key: openssl::pkey::PKey<openssl::pkey::Public>,
    issued: Arc<AtomicUsize>,
) -> Github {
    let hook = Arc::new(parking_lot::Mutex::new(serde_json::json!({ "url": "" })));
    let (patched, signer) = (Arc::clone(&hook), key.clone());
    let api = Router::new()
        .route(
            "/app",
            get(|| async {
                Json(serde_json::json!({
                    "id": 7, "slug": "piqueld-test",
                    "owner": { "login": "Example", "type": "Organization" }
                }))
            }),
        )
        .route(
            "/app/hook/config",
            get(move || async move { Json(hook.lock().clone()) }).patch(
                move |headers: HeaderMap, Json(config): Json<serde_json::Value>| async move {
                    if !signed(&headers, &signer) {
                        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({})));
                    }
                    if config["content_type"] != "json"
                        || config["secret"].as_str().map(str::len) != Some(64)
                    {
                        return (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            Json(serde_json::json!({})),
                        );
                    }
                    *patched.lock() = config.clone();
                    (StatusCode::OK, Json(config))
                },
            ),
        )
        .route(
            "/app/installations",
            get(|| async {
                Json(serde_json::json!([{
                    "id": 42,
                    "account": { "login": "example" },
                    "repository_selection": "selected",
                    "events": ["installation"],
                    "suspended_at": null,
                }]))
            }),
        )
        .route(
            "/app/hook/deliveries",
            get(|| async {
                Json(serde_json::json!([{
                    "id": 1,
                    "guid": "0b989ba4",
                    "delivered_at": "2026-12-15T10:00:00Z",
                    "redelivery": false,
                    "event": "ping",
                    "status_code": 502,
                    "status": "Invalid HTTP Response: 502",
                }]))
            }),
        )
        .route(
            "/app-manifests/{code}/conversions",
            post(|Path(code): Path<String>| async move {
                Json(serde_json::json!({
                    "id": 7,
                    "slug": "piqueld-test",
                    "name": code,
                    "owner": { "login": "example", "type": "Organization" },
                    "pem": "-----BEGIN RSA PRIVATE KEY-----",
                    "webhook_secret": "secret",
                }))
            }),
        )
        .route(
            "/repos/{owner}/{name}/installation",
            get(|Path((owner, name)): Path<(String, String)>| async move {
                match (owner.as_str(), name.as_str()) {
                    ("Example", "private") => {
                        (StatusCode::OK, Json(serde_json::json!({ "id": 42 })))
                    }
                    ("Example", "unauthorized") => (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({ "message": "Bad credentials" })),
                    ),
                    _ => (
                        StatusCode::NOT_FOUND,
                        Json(serde_json::json!({ "message": "Not Found" })),
                    ),
                }
            }),
        )
        .route(
            "/app/installations/42/access_tokens",
            post(
                move |headers: HeaderMap, Json(request): Json<serde_json::Value>| async move {
                    assert_eq!(
                        request,
                        serde_json::json!({
                            "repositories": ["private"],
                            "permissions": { "contents": "read", "metadata": "read" }
                        })
                    );
                    if !signed(&headers, &key) {
                        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({})));
                    }
                    issued.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::CREATED,
                        Json(serde_json::json!({ "token": "ghs_test" })),
                    )
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let address = listener.local_addr().expect("the listener has an address");
    tokio::spawn(axum::serve(listener, api).into_future());
    Github::with_api(reqwest::Client::new(), format!("http://{address}"), store)
}

/// Whether `headers` carry a JWT signed by `key` and issued by the app `7`.
fn signed(headers: &HeaderMap, key: &openssl::pkey::PKey<openssl::pkey::Public>) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|jwt| verifies(jwt, key))
}

/// Whether `jwt` is signed by `key` and issued by the app `7`.
fn verifies(jwt: &str, key: &openssl::pkey::PKey<openssl::pkey::Public>) -> bool {
    let decode = |part: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(part)
            .unwrap_or_default()
    };
    let Some((signed, signature)) = jwt.rsplit_once('.') else {
        return false;
    };
    let claims = signed
        .split_once('.')
        .and_then(|(_, claims)| serde_json::from_slice::<serde_json::Value>(&decode(claims)).ok());
    openssl::sign::Verifier::new(openssl::hash::MessageDigest::sha256(), key)
        .and_then(|mut verifier| verifier.verify_oneshot(&decode(signature), signed.as_bytes()))
        .unwrap_or(false)
        && claims.is_some_and(|claims| claims["iss"] == "7")
}

/// A store in `directory`, and a fake GitHub API over it whose app signs
/// with `private_key`'s pair, counting the tokens it issues.
async fn harness(
    directory: &std::path::Path,
    private_key: &openssl::pkey::PKey<openssl::pkey::Private>,
) -> (Arc<piqueld_store::Store>, Github, Arc<AtomicUsize>) {
    let store = Arc::new(
        piqueld_store::Store::open_unsynced(directory.join("state.db"))
            .await
            .expect("the store opens"),
    );
    let public = openssl::pkey::PKey::public_key_from_pem(
        &private_key
            .public_key_to_pem()
            .expect("the public key encodes"),
    )
    .expect("the public key decodes");
    let issued = Arc::new(AtomicUsize::new(0));
    let github = fake_github(Arc::clone(&store), public, Arc::clone(&issued)).await;
    (store, github, issued)
}

#[tokio::test]
async fn a_started_flow_finishes_once_with_the_app_github_created() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let key = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("RSA"))
        .expect("the key wraps");
    let (_store, github, _issued) = harness(directory.path(), &key).await;
    let start = GithubAppStart {
        organization: Some(GithubLogin::parse("example").expect("the login is valid")),
        mode: None,
        loopback_port: None,
    };
    let form = github
        .start(
            &start,
            "https://piqueld.example.com",
            Some("https://hooks.example.com/hooks/github"),
        )
        .expect("the flow starts");
    let (page, state) = form.url.split_once("?state=").expect("the URL has a state");
    assert_eq!(
        page,
        "https://github.com/organizations/example/settings/apps/new"
    );
    let manifest: serde_json::Value =
        serde_json::from_str(&form.manifest).expect("the manifest is JSON");
    assert_eq!(
        manifest["redirect_url"],
        "https://piqueld.example.com/dashboard/settings"
    );
    assert_eq!(
        manifest["hook_attributes"]["url"],
        "https://hooks.example.com/hooks/github"
    );
    assert_eq!(manifest["default_events"], serde_json::json!(["push"]));
    let loopback = GithubAppStart {
        organization: None,
        mode: None,
        loopback_port: std::num::NonZeroU16::new(8123),
    };
    let returned_form = github
        .start(&loopback, "https://piqueld.example.com", None)
        .expect("the flow starts");
    let (_, loopback_state) = returned_form
        .url
        .split_once("?state=")
        .expect("the URL has a state");
    let returned: serde_json::Value =
        serde_json::from_str(&returned_form.manifest).expect("the manifest is JSON");
    assert_eq!(returned["redirect_url"], "http://127.0.0.1:8123/callback");
    assert_eq!(
        returned["setup_url"],
        "https://piqueld.example.com/dashboard/settings"
    );
    let invalid = GithubAppCode {
        code: String::new(),
        state: state.into(),
    };
    assert!(matches!(
        github.finish(&invalid).await,
        Err(GithubError::InvalidCode)
    ));
    let code = GithubAppCode {
        code: "abc123".into(),
        state: state.into(),
    };
    let app = github.finish(&code).await.expect("the flow finishes");
    assert_eq!(
        (
            app.id,
            app.slug.as_str(),
            app.owner.as_str(),
            app.organization
        ),
        (7, "piqueld-test", "example", true)
    );
    assert_eq!(
        app.webhook_secret.as_deref().map(String::as_str),
        Some("secret")
    );
    assert!(matches!(
        github.finish(&code).await,
        Err(GithubError::UnknownFlow)
    ));
    let no_webhook = github
        .finish(&GithubAppCode {
            code: "def456".into(),
            state: loopback_state.into(),
        })
        .await
        .expect("the loopback flow finishes");
    assert!(no_webhook.webhook_secret.is_none());
}

/// Git reads a github.com repository the app is installed on with one
/// installation token, reused, and every other repository anonymously.
#[tokio::test]
async fn git_reads_installed_repositories_with_a_reused_installation_token() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let key = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("RSA"))
        .expect("the key wraps");
    let (store, github, issued) = harness(directory.path(), &key).await;
    let private = "https://github.com/Example/private.git";
    let authorization = async |url| {
        github
            .access(url)
            .await
            .authorization
            .map(|header| header.as_str().to_owned())
    };
    assert_eq!(authorization(private).await, None);
    let pem = String::from_utf8(key.private_key_to_pem_pkcs8().expect("the key encodes"))
        .expect("the PEM is UTF-8");
    store
        .connect_github_app(
            piqueld_store::Actor::Daemon,
            piqueld_store::NewGithubApp {
                id: 7,
                slug: "piqueld-test".into(),
                name: "piqueld-test".into(),
                owner: GithubLogin::parse("example").expect("the login is valid"),
                organization: true,
                private_key: pem.into(),
                webhook_secret: None,
            },
        )
        .await
        .expect("the app connects");
    let basic = base64::engine::general_purpose::STANDARD.encode("x-access-token:ghs_test");
    let expected = Some(format!("Authorization: Basic {basic}"));
    assert_eq!(authorization(private).await, expected);
    assert_eq!(
        authorization("https://github.com/example/private/").await,
        expected
    );
    assert_eq!(issued.load(Ordering::SeqCst), 1);
    assert_eq!(
        authorization("https://github.com/example/public").await,
        None
    );
    assert_eq!(
        authorization("https://github.com/Example/unauthorized").await,
        None
    );
    assert_eq!(
        authorization("https://gitlab.com/Example/private").await,
        None
    );
    for invalid in [
        "https://github.com/../app",
        "https://github.com/./private",
        "https://github.com/example/..",
        "https://github.com/example/.",
    ] {
        assert!(super::Repository::parse(invalid).is_none(), "{invalid}");
    }
}

/// Pointing the webhook sends GitHub the URL and a new secret as the app,
/// and checking reads back its installations, its webhook's URL and its
/// latest delivery.
#[tokio::test]
async fn the_webhook_is_pointed_then_checked_as_the_app() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let key = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("RSA"))
        .expect("the key wraps");
    let (_store, mut github, _issued) = harness(directory.path(), &key).await;
    let key = super::GithubAppKey {
        id: 7,
        private_key: key
            .private_key_to_pem_pkcs8()
            .expect("the key encodes")
            .into(),
    };
    let before = github.check(&key).await.expect("GitHub answers");
    assert_eq!(before.webhook_url, None);

    let url = "https://hooks.example.com/hooks/github";
    let secret = github
        .point_webhook(&key, url)
        .await
        .expect("GitHub takes the webhook");
    assert_eq!(secret.len(), 64);
    let check = github.check(&key).await.expect("GitHub answers");
    assert_eq!(check.webhook_url.as_deref(), Some(url));
    assert_eq!(
        check.installations,
        [piqueld_core::github::GithubInstallation {
            account: "example".into(),
            all_repositories: false,
            push: false,
            suspended: false,
        }]
    );
    let delivery = check.latest_delivery.expect("a delivery is listed");
    assert_eq!(
        (delivery.event.as_str(), delivery.status_code),
        ("ping", 502)
    );
    assert!(!delivery.succeeded());

    github.configure(piqueld_config::GithubAppConfig {
        id: 7,
        slug: "another-app".into(),
        owner: GithubLogin::parse("example").expect("valid login"),
        organization: true,
        private_key: "unused".into(),
        webhook_secret: None,
    });
    assert!(matches!(
        github.check(&key).await,
        Err(GithubError::AppMismatch("slug"))
    ));
    github
        .configured
        .get_mut()
        .expect("configured app")
        .app
        .slug = "piqueld-test".into();
    let check = github.check(&key).await.expect("the app matches");
    assert_eq!(check.configured_app, github.configured_app());
}
