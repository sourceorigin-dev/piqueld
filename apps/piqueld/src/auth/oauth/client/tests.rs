use super::*;

#[test]
fn an_old_registration_can_still_use_its_other_callback() {
    let callback = "https://client.example/callback";
    let reserved = "https://client.example/old?%69ss=other";
    let registration = ClientRegistration::new(None, vec![reserved.into(), callback.into()]);
    let id = registration.client_id();
    let client = id.parse::<ClientId>().expect("existing client ID");
    Client::registered(client, &registration)
        .redirects_to(&callback.parse().expect("valid callback"))
        .expect("listed callback");
    assert!(matches!(
        ClientId::registered(&registration),
        Err(ClientError::InvalidRedirect { uri, .. }) if uri == reserved
    ));
}

#[test]
fn client_ids_are_canonical_https_urls_with_a_dns_host_and_a_path_or_registrations() {
    for valid in [
        "https://claude.ai/oauth/mcp-oauth-client-metadata",
        "https://client.example.com/metadata.json",
        "dcr.eyJjbGllbnRfbmFtZSI6IlQzIENvZGUiLCJyZWRpcmVjdF91cmlzIjpbImh0dHA6Ly9sb2NhbGhvc3QvY2FsbGJhY2siXX0",
    ] {
        assert!(valid.parse::<ClientId>().is_ok(), "refused {valid}");
    }
    for invalid in [
        "http://claude.ai/oauth/metadata",
        "https://claude.ai/",
        "https://claude.ai",
        "https://203.0.113.10/metadata",
        "https://[2001:db8::1]/metadata",
        "https://user:pass@claude.ai/metadata",
        "https://claude.ai/metadata#fragment",
        "https://CLAUDE.ai/metadata",
        "claude.ai/metadata",
        "dcr.not-base64!",
        "dcr.eyJjbGllbnRfbmFtZSI6IiBUMyBDb2RlICIsInJlZGlyZWN0X3VyaXMiOlsiaHR0cDovL2xvY2FsaG9zdC9jYWxsYmFjayJdfQ",
    ] {
        assert!(
            matches!(
                invalid.parse::<ClientId>(),
                Err(ClientError::InvalidId { .. })
            ),
            "accepted {invalid}"
        );
    }
}

#[test]
fn documents_must_name_their_own_url_and_list_the_redirect_uri() {
    let url = Url::parse("https://claude.ai/oauth/metadata").expect("the ID is valid");
    let document = |client_id: &str, method: Option<&str>| -> Document {
        let document = serde_json::json!({
            "client_id": client_id,
            "client_name": "Claude",
            "redirect_uris": [
                "https://claude.ai/api/mcp/auth_callback",
                "http://localhost/callback",
            ],
            "token_endpoint_auth_method": method,
        });
        serde_json::from_value(document).expect("the document parses")
    };
    let elsewhere = document("https://evil.example/metadata", None);
    assert!(matches!(
        Client::checked(url.clone(), elsewhere),
        Err(ClientError::Mismatch(_))
    ));
    let confidential = document(url.as_str(), Some("client_secret_basic"));
    assert!(matches!(
        Client::checked(url.clone(), confidential),
        Err(ClientError::AuthMethod(_))
    ));
    let client = Client::checked(url.clone(), document(url.as_str(), Some("none")))
        .expect("the document is valid");
    assert_eq!(client.name, "Claude");
    for listed in [
        "https://claude.ai/api/mcp/auth_callback",
        "http://localhost:53123/callback",
        "http://localhost/callback",
    ] {
        let uri = listed.parse::<RedirectUri>().expect("the URI parses");
        assert!(client.redirects_to(&uri).is_ok(), "refused {listed}");
    }
    for unlisted in [
        "https://claude.ai/api/mcp/auth_callback/",
        "https://evil.example/api/mcp/auth_callback",
        "http://localhost:53123/elsewhere",
        "http://127.0.0.1:53123/callback",
        "https://localhost/callback",
    ] {
        let uri = unlisted.parse::<RedirectUri>().expect("the URI parses");
        assert!(
            matches!(
                client.redirects_to(&uri),
                Err(ClientError::UnlistedRedirect(_))
            ),
            "accepted {unlisted}"
        );
    }
    for invalid in [
        "http://claude.ai/api/mcp/auth_callback",
        "https://CLAUDE.ai:443/api/mcp/auth_callback",
        "https://claude.ai/api/mcp/auth_callback#fragment",
        "https://claude.ai/api/mcp/auth_callback?%69ss=other",
        "https://claude.ai@evil.example/api/mcp/auth_callback",
        "javascript://claude.ai/%0aalert(1)//",
    ] {
        assert!(
            matches!(
                invalid.parse::<RedirectUri>(),
                Err(ClientError::InvalidRedirect { .. })
            ),
            "parsed {invalid}"
        );
    }
}

#[test]
fn supported_methods_take_precedence_over_the_clients_preference() {
    let url = Url::parse("https://chatgpt.com/oauth/client.json").expect("the ID is valid");
    let check = |preferred: &str, supported: &[&str]| {
        let document = serde_json::json!({
            "client_id": url.as_str(),
            "redirect_uris": ["https://chatgpt.com/connector_platform_oauth_redirect"],
            "token_endpoint_auth_method": preferred,
            "token_endpoint_auth_methods_supported": supported,
        });
        Client::checked(
            url.clone(),
            serde_json::from_value(document).expect("valid metadata"),
        )
    };
    check("private_key_jwt", &["none", "private_key_jwt"]).expect("both support public clients");
    assert!(matches!(
        check("none", &["private_key_jwt"]),
        Err(ClientError::NoPublicMethod)
    ));
}

#[test]
fn only_public_addresses_are_fetched_from() {
    for public in ["160.79.104.10", "8.8.8.8", "2606:4700::1111"] {
        let address: IpAddr = public.parse().expect("the address parses");
        assert!(PublicResolver::public(address), "refused {public}");
    }
    for private in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.100.100.100",
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "198.18.0.1",
        "::1",
        "::",
        "fd7a:115c:a1e0::1",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "64:ff9b::a00:1",
        "::127.0.0.1",
        "::ffff:0:127.0.0.1",
        "2002:7f00:1::1",
        "2001::1",
        "100::1",
        "3fff::1",
    ] {
        let address: IpAddr = private.parse().expect("the address parses");
        assert!(!PublicResolver::public(address), "accepted {private}");
    }
}

/// A client ID whose host resolves to loopback is refused before any
/// connection, as one whose document redirects nowhere.
#[tokio::test]
async fn a_client_on_a_private_address_is_never_fetched() {
    let clients = Clients::new().expect("the registry builds");
    let id = "https://localhost/metadata"
        .parse::<ClientId>()
        .expect("the ID is valid");
    let refused = clients.get(&id).await.expect_err("localhost is private");
    assert!(
        matches!(refused, ClientError::PrivateAddress { .. }),
        "{refused:?}"
    );
}
