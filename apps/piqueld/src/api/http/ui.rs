//! Embedded dashboard assets and client-side route fallback handling.

use super::ApiState;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::path::Path;

/// One embedded dashboard file: its bundle name relative to `/dashboard/`,
/// plus its bytes.
pub(super) type EmbeddedFile = (&'static str, &'static [u8]);

/// The complete set of dashboard files compiled into the daemon binary.
pub type EmbeddedBundle = [EmbeddedFile];

/// Content-Security-Policy for every dashboard response once the first account
/// exists.
///
/// The shell loads only same-origin script files and has no inline scripts.
/// Compiling the dashboard's WebAssembly needs `'wasm-unsafe-eval'`, and
/// creating the GitHub App posts a form to GitHub; everything else stays
/// same-origin.
const DASHBOARD_CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
     style-src 'self'; img-src 'self' data:; font-src 'self'; \
     connect-src 'self'; object-src 'none'; base-uri 'none'; \
     form-action https://github.com; frame-ancestors 'none'";

/// Content-Security-Policy while first-run onboarding is open: identical to
/// [`DASHBOARD_CONTENT_SECURITY_POLICY`] except `connect-src` allows probing
/// the newly chosen origin's `/health` after an address switch and restart.
const ONBOARDING_CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
     style-src 'self'; img-src 'self' data:; font-src 'self'; \
     connect-src 'self' https: http://localhost:*; object-src 'none'; base-uri 'none'; \
     form-action https://github.com; frame-ancestors 'none'";

/// Hardening headers added to dashboard responses besides CSP.
const SECURITY_HEADERS: [(&str, &str); 2] = [
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
];

/// Applies dashboard headers once, including router-generated errors.
/// API and liveness responses retain their own response policy. Headers the
/// inner response already set are left untouched.
pub(super) async fn security_headers(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Response {
    let dashboard = !is_api_path(request.uri().path()) && request.uri().path() != "/health";
    let mut response = next.run(request).await;
    if dashboard {
        let onboarding = state
            .auth_initialized()
            .await
            .is_ok_and(|initialized| !initialized);
        let csp = if onboarding {
            ONBOARDING_CONTENT_SECURITY_POLICY
        } else {
            DASHBOARD_CONTENT_SECURITY_POLICY
        };
        response
            .headers_mut()
            .entry(header::CONTENT_SECURITY_POLICY)
            .or_insert(header::HeaderValue::from_static(csp));
        for (name, value) in SECURITY_HEADERS {
            response
                .headers_mut()
                .entry(header::HeaderName::from_static(name))
                .or_insert(header::HeaderValue::from_static(value));
        }
    }
    response
}

/// Describes whether the dashboard is available to the daemon.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiAssets {
    /// The binary was built without a dashboard; no dashboard routes are
    /// registered and the process serves the API only.
    Disabled,
    /// Serve this compile-time bundle below `/dashboard/`.
    Embedded(&'static EmbeddedBundle),
}

impl UiAssets {
    /// Resolves dashboard availability for the current binary.
    ///
    /// The dashboard exists exactly when the build script embedded one (see
    /// `ui_bundle`); there is no runtime configuration.
    #[must_use]
    pub fn resolve() -> Self {
        #[cfg(embedded_dashboard)]
        {
            Self::Embedded(crate::ui_bundle::BUNDLE)
        }

        #[cfg(not(embedded_dashboard))]
        {
            Self::Disabled
        }
    }
}

/// Returns whether a path belongs to the versioned API namespace.
pub(super) fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// Returns a permanent redirect to the canonical dashboard root.
pub(super) async fn redirect() -> impl IntoResponse {
    axum::response::Redirect::permanent("/dashboard/")
}

/// Serves embedded bundle files below `/dashboard/` and falls back to the
/// dashboard shell for extensionless Leptos routes.
///
/// Every lookup is an exact match against the compile-time bundle, so request
/// paths can never traverse anywhere outside it.
pub(super) fn serve(bundle: &'static EmbeddedBundle, request: &Request) -> Response {
    let head = *request.method() == Method::HEAD;
    let mut response = if !matches!(*request.method(), Method::GET | Method::HEAD) {
        let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
        response
            .headers_mut()
            .insert(header::ALLOW, header::HeaderValue::from_static("GET, HEAD"));
        response
    } else if let Some(relative) = request.uri().path().strip_prefix("/dashboard/") {
        match lookup(bundle, relative) {
            Some((name, body)) => asset_response(name, body),
            None if Path::new(relative).extension().is_none() => shell_response(bundle),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    } else {
        return not_found();
    };
    if head {
        *response.body_mut() = Body::empty();
    }
    response
}

/// Bare 404 for non-API paths outside the dashboard bundle.
pub(super) fn not_found() -> Response<Body> {
    StatusCode::NOT_FOUND.into_response()
}

/// Finds a bundle file by its exact relative name, e.g. `index.html`.
fn lookup(bundle: &'static EmbeddedBundle, name: &str) -> Option<EmbeddedFile> {
    bundle
        .iter()
        .copied()
        .find(|(candidate, _)| *candidate == name)
}

/// Serves one bundle file with its content type and cache policy. The build
/// script content-hashes asset filenames, so those may be cached forever;
/// everything else must revalidate because a new daemon binary can replace
/// the bytes under an unchanged URL.
fn asset_response(name: &str, body: &'static [u8]) -> Response {
    let cache = if is_content_hashed(name) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    file_response(body, content_type(name), cache)
}

/// Serves the dashboard shell for extensionless client-side routes such as
/// `/dashboard/applications/notes`. The shell references hashed assets by
/// URL, so cached copies of it must never outlive the daemon that served it.
fn shell_response(bundle: &'static EmbeddedBundle) -> Response {
    match lookup(bundle, "index.html") {
        Some((_, body)) => file_response(body, "text/html; charset=utf-8", "no-store"),
        None => not_found(),
    }
}

/// A bundle file's bytes with its `Content-Type` and `Cache-Control`.
fn file_response(
    body: &'static [u8],
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, cache_control),
        ],
        body,
    )
        .into_response()
}

/// The `Content-Type` of the bundle file `name`, by its extension;
/// `application/octet-stream` for an unknown extension or none.
fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, tail)| tail);
    match extension {
        "css" => "text/css; charset=utf-8",
        "gif" => "image/gif",
        "htm" | "html" => "text/html; charset=utf-8",
        "ico" => "image/x-icon",
        "jpeg" | "jpg" => "image/jpeg",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "otf" => "font/otf",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// Returns whether the build script content-hashed this filename, making it
/// immutable.
///
/// The digest is the last `-` separated segment of the stem; wasm-bindgen
/// appends further underscore suffixes such as `_bg` behind it. The minimum length keeps ordinary short words like
/// `added.css` or `cafe.js` from being mistaken for digests.
///
/// ```text
/// app-3f2a9c1d8e7b6a50_bg.wasm -> true
/// index.html                   -> false
/// ```
fn is_content_hashed(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let digest = stem.rsplit('-').next().unwrap_or(stem);
    let digest = digest.split('_').next().unwrap_or(digest);
    digest.len() >= 8
        && digest.len() <= 64
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
