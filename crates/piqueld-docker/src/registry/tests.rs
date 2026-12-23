use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A registry on `port` holding `repository`.
fn registry(port: u16, path: &str) -> BuildRegistry {
    BuildRegistry::new(
        BuildRepository::try_from(format!("localhost:{port}/{path}"))
            .expect("the repository parses"),
    )
    .expect("the registry builds")
}

/// Answers one request with `response`, returning the request line.
async fn answer(listener: &tokio::net::TcpListener, response: String) -> String {
    let (mut stream, _) = listener.accept().await.expect("the connection is accepted");
    let mut request = vec![0; 4096];
    let read = stream.read(&mut request).await.expect("the file is read");
    stream
        .write_all(response.as_bytes())
        .await
        .expect("the response is written");
    String::from_utf8_lossy(&request[..read])
        .lines()
        .next()
        .expect("the iterator yields an item")
        .to_owned()
}

/// An HTTP response with `status` and, if any, a registry error.
fn response(status: &str, error: Option<(&str, &str)>) -> String {
    let body = error.map_or_else(String::new, |(code, message)| {
        format!(r#"{{"errors":[{{"code":"{code}","message":"{message}"}}]}}"#)
    });
    with_body(status, "", &body)
}

/// An HTTP response with `status`, extra `headers` (each ending in `\r\n`)
/// and `body`, closing its connection, so each request opens another.
fn with_body(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-type: application/json\r\n{headers}content-length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// Answers one request after another with `responses`, returning their
/// request lines.
async fn answer_all(listener: &tokio::net::TcpListener, responses: Vec<String>) -> Vec<String> {
    let mut requests = Vec::new();
    for response in responses {
        requests.push(answer(listener, response).await);
    }
    requests
}

#[tokio::test]
async fn deletes_by_digest_and_reports_why_the_registry_kept_an_image() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let port = listener
        .local_addr()
        .expect("the listener has an address")
        .port();
    let piqueld = registry(port, "piqueld");
    let digest =
        Sha256Digest::parse(format!("sha256:{}", "a".repeat(64))).expect("the digest parses");
    let image = piqueld.repository.image(&digest);
    let unknown = Some(("MANIFEST_UNKNOWN", "manifest unknown"));
    let disabled = Some(("UNSUPPORTED", "The operation is unsupported."));
    for (answered, refused) in [
        (response("202 Accepted", None), None),
        (response("404 Not Found", unknown), None),
        (response("404 Not Found", None), Some("404 Not Found")),
        (
            response("405 Method Not Allowed", disabled),
            Some("405 Method Not Allowed: The operation is unsupported."),
        ),
    ] {
        let (request, result) = tokio::join!(answer(&listener, answered), piqueld.delete(&image));
        assert_eq!(
            request,
            format!("DELETE /v2/piqueld/manifests/{digest} HTTP/1.1")
        );
        match (result, refused) {
            (Ok(()), None) => {}
            (Err(error @ RegistryError::Refused { .. }), Some(reason)) => {
                assert!(error.to_string().ends_with(reason), "{error}");
            }
            (result, _) => panic!("unexpected {result:?}"),
        }
    }
    let other = registry(port, "other").repository.image(&digest);
    assert!(matches!(
        piqueld.delete(&other).await,
        Err(RegistryError::NotPushed(_))
    ));

    drop(listener);
    let owner = InstanceId::parse("instance-1").expect("the instance id parses");
    assert!(matches!(
        piqueld.pushed_images(&owner).await,
        Err(RegistryError::Unreachable { .. })
    ));
    assert!(matches!(
        piqueld.delete(&image).await,
        Err(RegistryError::Unreachable { .. })
    ));
}

#[test]
fn only_a_registry_on_this_hosts_loopback_is_reached_over_http() {
    for (repository, base, address) in [
        (
            "localhost:5000/piqueld",
            "http://localhost:5000",
            "localhost:5000",
        ),
        ("localhost/piqueld", "http://localhost", "localhost:80"),
        (
            "127.0.0.1:5000/piqueld",
            "http://127.0.0.1:5000",
            "127.0.0.1:5000",
        ),
        (
            "registry.example.ts.net:5000/piqueld",
            "https://registry.example.ts.net:5000",
            "registry.example.ts.net:5000",
        ),
        (
            "registry.example/team/piqueld",
            "https://registry.example",
            "registry.example:443",
        ),
    ] {
        let registry = BuildRegistry::new(
            BuildRepository::try_from(repository.to_owned()).expect("the repository parses"),
        )
        .expect("the registry builds");
        assert_eq!(
            (registry.base().as_str(), registry.address().as_str()),
            (base, address)
        );
    }
}

#[tokio::test]
async fn lists_only_this_installations_tagged_images_page_by_page() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let port = listener.local_addr().expect("the listener is bound").port();
    let piqueld = registry(port, "piqueld");
    let owner = InstanceId::parse("instance-1").expect("the instance id parses");
    let digest = |byte: char| format!("sha256:{}", byte.to_string().repeat(64));
    let found = |byte: char| {
        with_body(
            "200 OK",
            &format!("docker-content-digest: {}\r\n", digest(byte)),
            "",
        )
    };
    let tags = |tags: &str| format!(r#"{{"name":"piqueld","tags":[{tags}]}}"#);
    let next = "link: <?last=0&n=1000>; rel=\"prev\"\r\n\
        link: <https://proxy.example/v2/piqueld/tags/list?last=instance-1.a&n=1000>; rel=\"next\"\r\n";
    let last = "link: <?last=instance-1.gone&n=1000>; rel=next\r\n";
    let (requests, images) = tokio::join!(
        answer_all(
            &listener,
            vec![
                with_body(
                    "200 OK",
                    next,
                    &tags(r#""instance-10.x","latest","instance-1.a""#)
                ),
                with_body("200 OK", last, &tags(r#""instance-1.b","instance-1.gone""#)),
                with_body("200 OK", "", &tags("")),
                found('a'),
                found('b'),
                with_body("404 Not Found", "", ""),
            ],
        ),
        piqueld.pushed_images(&owner)
    );
    assert_eq!(
        requests,
        [
            "GET /v2/piqueld/tags/list?n=1000 HTTP/1.1",
            "GET /v2/piqueld/tags/list?last=instance-1.a&n=1000 HTTP/1.1",
            "GET /v2/piqueld/tags/list?last=instance-1.gone&n=1000 HTTP/1.1",
            "HEAD /v2/piqueld/manifests/instance-1.a HTTP/1.1",
            "HEAD /v2/piqueld/manifests/instance-1.b HTTP/1.1",
            "HEAD /v2/piqueld/manifests/instance-1.gone HTTP/1.1",
        ]
    );
    let expected = ['a', 'b'].map(|byte| {
        piqueld
            .repository
            .image(&Sha256Digest::parse(digest(byte)).expect("the digest parses"))
    });
    assert_eq!(images.expect("pages list"), expected.clone().into());

    let all = with_body(
        "200 OK",
        "",
        &tags(r#""instance-1.a","instance-1.b","instance-1.gone""#),
    );
    let missing = with_body("404 Not Found", "", "");
    let (requests, images) = tokio::join!(
        answer_all(&listener, vec![all.clone(), missing.clone()]),
        piqueld.pushed_images(&owner)
    );
    assert_eq!(
        requests,
        [
            "GET /v2/piqueld/tags/list?n=1000 HTTP/1.1",
            "HEAD /v2/piqueld/manifests/instance-1.gone HTTP/1.1",
        ]
    );
    assert_eq!(images.expect("pages list"), expected.clone().into());
    let (_, deleted) = tokio::join!(
        answer(&listener, response("202 Accepted", None)),
        piqueld.delete(&expected[0])
    );
    deleted.expect("the images are deleted");
    let (requests, images) = tokio::join!(
        answer_all(&listener, vec![all, missing]),
        piqueld.pushed_images(&owner)
    );
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(images.expect("pages list"), [expected[1].clone()].into());

    let unknown = response(
        "404 Not Found",
        Some(("NAME_UNKNOWN", "repository name not known")),
    );
    let (_, images) = tokio::join!(answer(&listener, unknown), piqueld.pushed_images(&owner));
    assert!(images.expect("pages list").is_empty());
    let (_, images) = tokio::join!(
        answer(&listener, response("404 Not Found", None)),
        piqueld.pushed_images(&owner)
    );
    assert!(matches!(images, Err(RegistryError::Unavailable { .. })));
    let (_, images) = tokio::join!(
        answer(&listener, response("502 Bad Gateway", None)),
        piqueld.pushed_images(&owner)
    );
    assert!(matches!(images, Err(RegistryError::Unavailable { .. })));
}

#[test]
fn each_push_gets_a_new_tag_naming_the_installation() {
    let owner = InstanceId::parse("instance-1").expect("the instance id parses");
    let (first, second) = (
        BuildRegistry::new_tag(&owner),
        BuildRegistry::new_tag(&owner),
    );
    assert_ne!(first, second);
    assert!(first.starts_with("instance-1.") && first.len() == "instance-1.".len() + 32);
}

#[tokio::test]
async fn checks_the_registry_api_without_credentials_or_redirects() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let registry = registry(listener.local_addr().expect("the address").port(), "app");
    for (status, headers, body, ready) in [
        (
            "200 OK",
            "Docker-Distribution-Api-Version: registry/2.0\r\n",
            "",
            true,
        ),
        ("200 OK", "", "{}\n", true),
        ("200 OK", "", "<html>Sign in</html>", false),
        ("401 Unauthorized", "", "sign in", false),
        ("302 Found", "Location: /login\r\n", "", false),
    ] {
        let (request, result) = tokio::join!(
            answer(&listener, with_body(status, headers, body)),
            registry.check()
        );
        assert_eq!(request, "GET /v2/ HTTP/1.1");
        if status == "302 Found" {
            assert!(matches!(result, Err(ProbeError::Status(StatusCode::FOUND))));
        } else {
            assert_eq!(result.is_ok(), ready, "{status} {body}: {result:?}");
        }
    }
}
