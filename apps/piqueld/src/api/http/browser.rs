//! Browser trust boundary for the TCP transport.

use super::ApiError;
use axum::{
    extract::Request,
    http::{StatusCode, header, uri::Authority},
    middleware::Next,
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use std::{net::IpAddr, sync::Arc};

/// Rejects browser requests whose host or fetch metadata the daemon does not trust.
#[derive(Clone)]
pub(super) struct BrowserPolicy {
    /// Host names, besides IP addresses and `localhost`, that requests may address.
    hosts: Arc<[String]>,
}

impl BrowserPolicy {
    /// Creates a policy allowing requests addressed to `hosts`.
    pub(super) fn new(hosts: Vec<String>) -> Self {
        Self {
            hosts: hosts.into(),
        }
    }

    /// Middleware: passes the request on if [`BrowserPolicy::check`] accepts it, else answers with
    /// its error.
    pub(super) async fn enforce(self, request: Request, next: Next) -> Response {
        if let Err(error) = self.check(&request) {
            return error.into_response();
        }
        next.run(request).await
    }

    /// Fails with `BrowserAccessDenied` unless the request's authority and fetch metadata are
    /// trusted.
    fn check(&self, request: &Request) -> Result<(), ApiError> {
        let denied = || {
            ApiError::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::BrowserAccessDenied,
                "request authority or browser fetch metadata is not trusted",
            )
        };
        let mut hosts = request.headers().get_all(header::HOST).iter();
        let host = hosts.next().and_then(|value| value.to_str().ok());
        if hosts.next().is_some() {
            return Err(denied());
        }
        let authority: Authority = host.ok_or_else(denied)?.parse().map_err(|error| {
            log_error!(DEBUG, error, "request authority is not valid");
            denied()
        })?;
        let host = authority.host();
        if !Self::valid_authority(&authority) {
            return Err(denied());
        }
        let ip_host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        if ip_host.parse::<IpAddr>().is_err()
            && !host.eq_ignore_ascii_case("localhost")
            && !self
                .hosts
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        {
            return Err(denied());
        }
        if request
            .uri()
            .authority()
            .is_some_and(|target| !target.as_str().eq_ignore_ascii_case(authority.as_str()))
        {
            return Err(denied());
        }
        if !request.method().is_safe()
            && request
                .headers()
                .get("sec-fetch-site")
                .is_some_and(|site| site != "same-origin" && site != "none")
        {
            return Err(denied());
        }
        Ok(())
    }

    /// `Authority` alone accepts suffixes after IPv6 brackets and nonnumeric
    /// ports. Reject those rather than trusting only its extracted host.
    fn valid_authority(authority: &Authority) -> bool {
        let host = authority.host();
        let Some(suffix) = authority.as_str().strip_prefix(host) else {
            return false;
        };
        !authority.as_str().contains('@')
            && (!host.contains(':') || host.starts_with('['))
            && (suffix.is_empty()
                || suffix.strip_prefix(':').is_some_and(|port| {
                    !port.is_empty()
                        && port.bytes().all(|byte| byte.is_ascii_digit())
                        && port.parse::<u16>().is_ok()
                }))
    }
}
