//! Public MCP discovery from the daemon's host. Only the configured origin
//! receives requests, even if a document points elsewhere.
use super::{ApplicationService, CHECK_TIMEOUT, CheckSettings, McpObservation, PublicHostname};
use crate::auth::oauth::{
    AUTHORIZATION_SERVER_PATH, AUTHORIZE_PATH, MCP_PATH, PROTECTED_RESOURCE_MCP_PATH,
    REGISTER_PATH, TOKEN_PATH, mcp_challenge,
};
use piqueld_core::api::{CheckAction, CheckState, SystemCheck, SystemCheckId};
use reqwest::{Client, StatusCode, header::WWW_AUTHENTICATE};
use serde_json::{Map, Value};
use tokio::time::{Instant, timeout_at};

/// How long installation checks reuse a verdict for the same hostname.
const PROBE_LIFETIME: std::time::Duration = std::time::Duration::from_secs(10);

/// A credential-free check of one public MCP origin.
struct Discovery {
    /// HTTPS origin without a trailing slash.
    origin: String,
    /// Direct client pinned to the addresses the DNS check found.
    client: Client,
}

impl ApplicationService {
    /// Checks the public endpoint's hostname, TLS, challenge and discovery
    /// documents, skipping installations without a public MCP hostname.
    /// Waiting for `mcp_observed` and probing share one deadline. Callers
    /// reuse the probe verdict, including a timeout, for [`PROBE_LIFETIME`].
    pub(super) async fn mcp_check(&self) -> SystemCheck {
        let Some(hostname) = self.mcp_hostname() else {
            return SystemCheck::new(
                SystemCheckId::Mcp,
                CheckState::Unconfigured,
                "No public MCP hostname is set.",
            )
            .next_step("For a hosted client, set the MCP hostname in Settings under Networking or with `piquelctl addresses set-mcp <hostname>`.")
            .action(CheckAction::configure(PublicHostname::Mcp.setting()));
        };
        let host = hostname.as_str();
        let check = |message, step| Discovery::problem(host, message, step);
        let timed_out = || {
            check(
                "timed out during discovery.",
                "Check DNS and HTTPS routing. Repeat the unauthenticated POST from another network.",
            )
        };
        let deadline = Instant::now() + CHECK_TIMEOUT;
        let Ok(mut observed) = timeout_at(deadline, self.mcp_observed.lock()).await else {
            return timed_out();
        };
        if let Some(last) = observed.as_ref()
            && last.host == host
            && last.at.elapsed() < PROBE_LIFETIME
        {
            return last.check.clone();
        }
        let run = async {
            let addresses = match tokio::net::lookup_host((host, 443)).await {
                Ok(found) => found.collect::<Vec<_>>(),
                Err(_) => Vec::new(),
            };
            if addresses.is_empty() {
                return check(
                    "did not resolve.",
                    "Check the hostname and DNS records. Repeat the lookup outside this network.",
                );
            }
            let Ok(client) = CheckSettings::probe_client()
                .resolve_to_addrs(host, &addresses)
                .build()
            else {
                return check(
                    "could not be checked.",
                    "Check the daemon host’s HTTPS client and trust store.",
                );
            };
            Discovery {
                origin: format!("https://{host}"),
                client,
            }
            .check()
            .await
        };
        let result = timeout_at(deadline, run)
            .await
            .unwrap_or_else(|_| timed_out());
        *observed = Some(McpObservation {
            host: host.to_owned(),
            at: Instant::now(),
            check: result.clone(),
        });
        result
    }
}

impl Discovery {
    /// Reports what the daemon observed at `target` and how to verify it.
    fn problem(target: &str, message: &str, step: &str) -> SystemCheck {
        SystemCheck::new(
            SystemCheckId::Mcp,
            CheckState::Degraded,
            format!("From this host, {target} {message}"),
        )
        .next_step(step)
    }

    /// Checks each response against the configured origin, stopping at the first mismatch.
    async fn check(&self) -> SystemCheck {
        let origin = &self.origin;
        let endpoint = format!("{origin}{MCP_PATH}");
        let problem = |message: &str, step: &str| Self::problem(origin, message, step);
        let response = match self.client.post(&endpoint).send().await {
            Ok(response) => response,
            Err(error) if CheckSettings::untrusted_certificate(&error) => {
                return problem(
                    "presented an untrusted TLS certificate.",
                    "Serve a trusted certificate and full chain for the MCP hostname.",
                );
            }
            Err(_) => {
                return problem(
                    "could not be reached over HTTPS.",
                    "Check port 443, TLS and routing through the gateway or your reverse proxy. Try from another network too.",
                );
            }
        };
        let challenge = mcp_challenge(origin);
        if response.status() != StatusCode::UNAUTHORIZED
            || !response
                .headers()
                .get_all(WWW_AUTHENTICATE)
                .iter()
                .any(|value| value.as_bytes() == challenge.as_bytes())
        {
            return problem(
                &format!(
                    "returned HTTP {} without the expected MCP challenge.",
                    response.status().as_u16()
                ),
                "Forward POST /api/v1/mcp unchanged, including Host. Expect 401 with the Bearer resource_metadata header.",
            );
        }
        let resource = match self.document(PROTECTED_RESOURCE_MCP_PATH).await {
            Ok(resource) => resource,
            Err(check) => return check,
        };
        if resource.get("resource").and_then(Value::as_str) != Some(&endpoint)
            || resource.get("authorization_servers") != Some(&serde_json::json!([origin]))
        {
            return problem(
                "advertised a different resource or authorization server.",
                "Preserve the public hostname. The resource must be its MCP URL and the authorization server its HTTPS origin.",
            );
        }
        let server = match self.document(AUTHORIZATION_SERVER_PATH).await {
            Ok(server) => server,
            Err(check) => return check,
        };
        for (field, path) in [
            ("issuer", ""),
            ("authorization_endpoint", AUTHORIZE_PATH),
            ("token_endpoint", TOKEN_PATH),
            ("registration_endpoint", REGISTER_PATH),
        ] {
            let expected = format!("{origin}{path}");
            if server.get(field).and_then(Value::as_str) != Some(&expected) {
                return problem(
                    &format!("did not advertise the expected {field}."),
                    &format!(
                        "Serve the daemon’s authorization server metadata with {field} set to {expected}."
                    ),
                );
            }
        }
        if !server
            .get("code_challenge_methods_supported")
            .and_then(Value::as_array)
            .is_some_and(|methods| methods.iter().any(|method| method == "S256"))
        {
            return problem(
                "did not advertise PKCE S256.",
                "Serve the daemon’s authorization server metadata unchanged and clear any stale cached copy.",
            );
        }
        SystemCheck::new(
            SystemCheckId::Mcp,
            CheckState::Ready,
            format!(
                "{endpoint} passed DNS, TLS, challenge and OAuth discovery from this host. Verify access from the client’s network separately."
            ),
        )
    }

    /// Fetches a JSON object at `path` without following redirects.
    /// Returns a degraded check if the request fails, the status differs from 200,
    /// or the body is invalid or exceeds 16 KiB.
    async fn document(&self, path: &str) -> Result<Map<String, Value>, SystemCheck> {
        let url = format!("{}{path}", self.origin);
        let failed = |message: &str| {
            Self::problem(
                &url,
                message,
                "Route this GET directly to piqueld. Expect a JSON document without a redirect or sign-in page.",
            )
        };
        let response = self.client.get(&url).send().await.map_err(|error| {
            if CheckSettings::untrusted_certificate(&error) {
                failed("presented an untrusted TLS certificate.")
            } else {
                failed("was unreachable.")
            }
        })?;
        if response.status() != StatusCode::OK {
            return Err(failed(&format!(
                "returned HTTP {}.",
                response.status().as_u16()
            )));
        }
        CheckSettings::read_document(response, 16 * 1024)
            .await
            .ok_or_else(|| failed("did not return a JSON object within 16 KiB."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use serde_json::json;

    #[tokio::test]
    async fn discovery_requires_matching_issuer_registration_and_s256() {
        for (field, expected) in [
            ("issuer", "issuer"),
            ("registration_endpoint", "registration_endpoint"),
            ("code_challenge_methods_supported", "S256"),
            ("unrelated", ""),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let origin = format!("http://{}", listener.local_addr().expect("address"));
            let challenge = mcp_challenge(&origin);
            let resource =
                json!({"resource":format!("{origin}{MCP_PATH}"), "authorization_servers":[origin]});
            let mut server = json!({
                "issuer":origin, "authorization_endpoint":format!("{origin}{AUTHORIZE_PATH}"),
                "token_endpoint":format!("{origin}{TOKEN_PATH}"),
                "registration_endpoint":format!("{origin}{REGISTER_PATH}"),
                "code_challenge_methods_supported":["S256"]
            });
            server[field] = json!("https://wrong.example");
            let routes =
                Router::new()
                    .route(
                        MCP_PATH,
                        post(|| async move {
                            (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, challenge)])
                        }),
                    )
                    .route(
                        PROTECTED_RESOURCE_MCP_PATH,
                        get(|| async move { Json(resource) }),
                    )
                    .route(
                        AUTHORIZATION_SERVER_PATH,
                        get(|| async move { Json(server) }),
                    );
            let task = tokio::spawn(axum::serve(listener, routes).into_future());
            let check = Discovery {
                origin,
                client: CheckSettings::probe_client().build().expect("client"),
            }
            .check()
            .await;
            task.abort();
            assert_eq!(
                check.state == Some(CheckState::Ready),
                expected.is_empty(),
                "{check:?}"
            );
            assert!(check.message.contains(expected), "{check:?}");
            assert!(!check.message.contains("wrong.example"));
        }
    }
}
