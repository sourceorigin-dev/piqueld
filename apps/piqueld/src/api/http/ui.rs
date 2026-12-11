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
    let dashboard = matches!(
        Route::from(request.uri().path()),
        Route::Dashboard(_) | Route::Other
    );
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
    Route::from(path) == Route::Api
}

/// Which part of the daemon's URL space a path belongs to.
#[derive(Eq, PartialEq)]
pub(super) enum Route<'a> {
    /// `/api` and below.
    Api,
    /// `/health`.
    Health,
    /// Below `/dashboard/`, with the path relative to it.
    Dashboard(&'a str),
    /// Anything else.
    Other,
}

impl<'a> From<&'a str> for Route<'a> {
    fn from(path: &'a str) -> Self {
        if path == "/api" || path.starts_with("/api/") {
            Self::Api
        } else if path == "/health" {
            Self::Health
        } else if let Some(relative) = path.strip_prefix("/dashboard/") {
            Self::Dashboard(relative)
        } else {
            Self::Other
        }
    }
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
    } else if let Route::Dashboard(relative) = Route::from(request.uri().path()) {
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
    file_response(body, AssetKind::of(name).content_type(), cache)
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

/// What a bundle file's extension says it is, which fixes its `Content-Type`.
#[derive(Clone, Copy)]
enum AssetKind {
    /// `.css`.
    Css,
    /// `.gif`.
    Gif,
    /// `.htm` or `.html`.
    Html,
    /// `.ico`.
    Icon,
    /// `.jpeg` or `.jpg`.
    Jpeg,
    /// `.js` or `.mjs`.
    JavaScript,
    /// `.json` or `.map`.
    Json,
    /// `.otf`.
    Otf,
    /// `.png`.
    Png,
    /// `.svg`.
    Svg,
    /// `.ttf`.
    Ttf,
    /// `.txt`.
    Text,
    /// `.wasm`.
    Wasm,
    /// `.webp`.
    Webp,
    /// `.woff`.
    Woff,
    /// `.woff2`.
    Woff2,
    /// Any other extension, or none.
    Other,
}

impl AssetKind {
    /// The kind of file `name` is, by its extension.
    fn of(name: &str) -> Self {
        match name.rsplit_once('.').map_or("", |(_, tail)| tail) {
            "css" => Self::Css,
            "gif" => Self::Gif,
            "htm" | "html" => Self::Html,
            "ico" => Self::Icon,
            "jpeg" | "jpg" => Self::Jpeg,
            "js" | "mjs" => Self::JavaScript,
            "json" | "map" => Self::Json,
            "otf" => Self::Otf,
            "png" => Self::Png,
            "svg" => Self::Svg,
            "ttf" => Self::Ttf,
            "txt" => Self::Text,
            "wasm" => Self::Wasm,
            "webp" => Self::Webp,
            "woff" => Self::Woff,
            "woff2" => Self::Woff2,
            _ => Self::Other,
        }
    }

    /// The conservative static `Content-Type`; unknown extensions are
    /// `application/octet-stream`.
    const fn content_type(self) -> &'static str {
        match self {
            Self::Css => "text/css; charset=utf-8",
            Self::Gif => "image/gif",
            Self::Html => "text/html; charset=utf-8",
            Self::Icon => "image/x-icon",
            Self::Jpeg => "image/jpeg",
            Self::JavaScript => "text/javascript; charset=utf-8",
            Self::Json => "application/json",
            Self::Otf => "font/otf",
            Self::Png => "image/png",
            Self::Svg => "image/svg+xml",
            Self::Ttf => "font/ttf",
            Self::Text => "text/plain; charset=utf-8",
            Self::Wasm => "application/wasm",
            Self::Webp => "image/webp",
            Self::Woff => "font/woff",
            Self::Woff2 => "font/woff2",
            Self::Other => "application/octet-stream",
        }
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
