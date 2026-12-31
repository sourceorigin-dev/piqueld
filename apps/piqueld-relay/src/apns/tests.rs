use super::*;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use openssl::bn::BigNum;
use openssl::ec::EcGroup;
use serde_json::{Value, json};
use std::future::{Ready, ready};
use std::sync::Arc;

/// Apple's answer, and the requests it got: each token, headers and body.
struct Apple {
    answer: Mutex<(StatusCode, &'static str)>,
    requests: Mutex<Vec<(String, HeaderMap, Value)>>,
}

impl Apple {
    /// A stand-in for Apple on a loopback port, and a provider using it for
    /// the sandbox alone.
    async fn serve() -> (Arc<Self>, Apns) {
        let apple = Arc::new(Self {
            answer: Mutex::new((StatusCode::OK, "")),
            requests: Mutex::default(),
        });
        let router = axum::Router::new()
            .route("/3/device/{token}", post(Self::receive))
            .with_state(apple.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("an address");
        tokio::spawn(async move { axum::serve(listener, router).await });
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).expect("the curve");
        let pem = EcKey::generate(&group)
            .and_then(|key| openssl::pkey::PKey::from_ec_key(key)?.private_key_to_pem_pkcs8())
            .expect("a key as Apple encodes it");
        let key = ApnsKey::new("TEAM".to_owned(), "KEY".to_owned(), &pem).expect("the key reads");
        let provider = Apns::new(key, "dev.example.app".to_owned()).expect("a provider");
        let provider = Apns {
            production: "http://127.0.0.1:1".to_owned(),
            sandbox: format!("http://{address}"),
            ..provider
        };
        (apple, provider)
    }

    fn receive(
        State(apple): State<Arc<Self>>,
        Path(token): Path<String>,
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> Ready<(StatusCode, axum::Json<Value>)> {
        apple.requests.lock().push((token, headers, body));
        let (status, reason) = *apple.answer.lock();
        ready((status, axum::Json(json!({ "reason": reason }))))
    }
}

fn alert() -> (ProviderToken, DeviceAlert) {
    (
        "ab".repeat(32).parse().expect("a token"),
        DeviceAlert {
            profile: "profile-key-0123456789".parse().expect("a key"),
            category: AlertCategory::DeploymentFailed,
        },
    )
}

#[tokio::test]
async fn apple_gets_a_signed_request_that_names_only_the_profile_and_category() {
    let (apple, provider) = Apple::serve().await;
    let (token, alert) = alert();
    for _ in 0..2 {
        let delivered = provider
            .deliver(Platform::ApnsSandbox, &token, &alert)
            .await;
        assert_eq!(delivered.expect("an answer"), Delivered::Accepted);
    }
    let requests = apple.requests.lock();
    let (sent, headers, body) = &requests[0];
    assert_eq!(sent, token.as_str());
    assert_eq!(headers["apns-topic"], "dev.example.app");
    assert_eq!(headers["apns-push-type"], "alert");
    assert_eq!(
        *body,
        json!({
            "aps": {
                "alert": {
                    "title": "Deployment failed",
                    "body": "Open piqueld to see what went wrong.",
                },
                "sound": "default",
            },
            "body": { "profile": alert.profile.as_str(), "category": "deployment_failed" },
        })
    );
    assert_eq!(
        headers[AUTHORIZATION], requests[1].1[AUTHORIZATION],
        "Apple refuses a new token for every request"
    );

    let authorization = headers[AUTHORIZATION].to_str().expect("text");
    let (signed, signature) = authorization
        .strip_prefix("bearer ")
        .and_then(|token| token.rsplit_once('.'))
        .expect("a token");
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).expect("base64");
    let (header, claims) = signed.split_once('.').expect("two parts");
    let header: Value = serde_json::from_slice(&decode(header)).expect("JSON");
    let claims: Value = serde_json::from_slice(&decode(claims)).expect("JSON");
    assert_eq!(header, json!({ "alg": "ES256", "kid": "KEY" }));
    assert_eq!(claims["iss"], "TEAM");
    let signature = decode(signature);
    let (r, s) = signature.split_at(32);
    let number = |half: &[u8]| BigNum::from_slice(half).expect("a number");
    let signature = EcdsaSig::from_private_components(number(r), number(s)).expect("a signature");
    assert!(
        signature
            .verify(&Sha256::digest(signed), &provider.key.key)
            .expect("the key verifies")
    );
}

#[tokio::test]
async fn only_a_dead_token_unregisters_the_phone() {
    let (apple, provider) = Apple::serve().await;
    let (token, alert) = alert();
    for (status, reason, unregistered) in [
        (StatusCode::GONE, "Unregistered", true),
        (StatusCode::BAD_REQUEST, "BadDeviceToken", true),
        (StatusCode::BAD_REQUEST, "DeviceTokenNotForTopic", false),
        (StatusCode::FORBIDDEN, "InvalidProviderToken", false),
        (StatusCode::TOO_MANY_REQUESTS, "TooManyRequests", false),
    ] {
        *apple.answer.lock() = (status, reason);
        let delivered = provider
            .deliver(Platform::ApnsSandbox, &token, &alert)
            .await;
        match delivered {
            Ok(delivered) => {
                assert!(unregistered, "{reason}");
                assert_eq!(delivered, Delivered::Unregistered);
            }
            Err(error) => {
                assert!(!unregistered, "{reason}");
                assert!(error.to_string().contains(reason), "{error}");
            }
        }
    }

    let error = provider
        .deliver(Platform::Apns, &token, &alert)
        .await
        .expect_err("nothing answers there");
    let error = piqueld_core::ErrorChain::chain(&error);
    assert!(!error.contains(token.as_str()), "{error}");
}
