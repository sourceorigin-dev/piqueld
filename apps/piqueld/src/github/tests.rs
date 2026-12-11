use super::{Github, GithubError};
use axum::{Json, Router, extract::Path, routing::post};
use piqueld_core::github::{GithubAppCode, GithubAppStart, GithubLogin};

/// A GitHub API that converts any manifest code into the app `piqueld-test`
/// of the organization `example`.
async fn fake_github() -> Github {
    let api = Router::new().route(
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
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let address = listener.local_addr().expect("the listener has an address");
    tokio::spawn(axum::serve(listener, api).into_future());
    Github::with_api(reqwest::Client::new(), format!("http://{address}"))
}

#[tokio::test]
async fn a_started_flow_finishes_once_with_the_app_github_created() {
    let github = fake_github().await;
    let start = GithubAppStart {
        organization: Some(GithubLogin::parse("example").expect("the login is valid")),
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
