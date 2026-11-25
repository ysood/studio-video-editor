//! The `scene://` protocol: the one page a 3D layer's code runs in (ADR-0011).
//!
//! A scene carries a script, and the script is untrusted: it comes from a project file
//! or an agent. It runs in an iframe whose document is served from here rather than from
//! the app's own origin, because only a document served by us has response headers we
//! chose. Those headers are the sandbox. The policy gives the page no network, and its
//! `sandbox` directive gives it an opaque origin even if somebody embeds the URL without
//! the iframe attribute, so it cannot reach the window around it.
//!
//! Only two kinds of path are served, both from the bundled frontend: the frame page and
//! what sits under `assets/` (the scripts it imports). Anything else is a 404, so the
//! protocol cannot be used to read the rest of the bundle.

use std::borrow::Cow;
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{UriSchemeContext, Wry};

pub const SCHEME: &str = "scene";

/// The page's own content security policy. Scripts only from this scheme (plus
/// `unsafe-eval`, which a scene's script needs and which is the whole reason this page
/// is boxed in), no `connect-src` so no request can leave, and `sandbox allow-scripts`
/// so the origin is opaque. `worker-src blob:` is for the worker the scene runs in: the
/// page's origin is opaque, so a blob is the only worker it can start.
pub const POLICY: &str = "default-src 'none'; script-src scene: http://scene.localhost 'unsafe-eval'; worker-src blob:; style-src 'unsafe-inline'; img-src data: blob:; sandbox allow-scripts";

const PAGE: &str = "scene-frame.html";
const ASSETS: &str = "assets/";

/// One file from the bundle.
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// The bundle path a request path names, or `None` when it names anything we do not
/// serve. Strict on purpose: no dot segments, empty segments, backslashes, colons or
/// percent escapes, so a path cannot be spelled into one that means something else.
fn served_path(uri_path: &str) -> Option<&str> {
    let path = uri_path.strip_prefix('/')?;
    if path == PAGE {
        return Some(path);
    }
    let rest = path.strip_prefix(ASSETS)?;
    let plain = |segment: &str| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && !segment.contains(['\\', '%', ':'])
    };
    rest.split('/').all(plain).then_some(path)
}

fn builder(status: StatusCode, mime: &str) -> tauri::http::response::Builder {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_SECURITY_POLICY, POLICY)
        // Module scripts are fetched in CORS mode, and from an opaque origin that
        // means the only origin there is to allow is every one.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
}

fn refuse(status: StatusCode) -> Response<Cow<'static, [u8]>> {
    builder(status, "text/plain")
        .body(Cow::Borrowed(&b""[..]))
        .expect("a fixed response builds")
}

/// Answer a request. `resolve` looks a bundle path up; it is a parameter so the rules
/// here can be tested without an app.
pub fn respond(
    method: &Method,
    uri_path: &str,
    resolve: impl FnOnce(&str) -> Option<Asset>,
) -> Response<Cow<'static, [u8]>> {
    if method != Method::GET && method != Method::HEAD {
        return refuse(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Some(asset) = served_path(uri_path).and_then(resolve) else {
        return refuse(StatusCode::NOT_FOUND);
    };
    let body = if method == Method::HEAD {
        Vec::new()
    } else {
        asset.bytes
    };
    builder(StatusCode::OK, &asset.mime)
        .body(Cow::Owned(body))
        .expect("headers built from known values are valid")
}

/// The handler registered in `lib.rs`.
pub fn handler(
    context: UriSchemeContext<'_, Wry>,
    request: Request<Vec<u8>>,
) -> Response<Cow<'static, [u8]>> {
    let app = context.app_handle();
    respond(request.method(), request.uri().path(), |path| {
        app.asset_resolver()
            .get(path.to_string())
            .map(|asset| Asset {
                bytes: asset.bytes,
                mime: asset.mime_type,
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(path: &str) -> Option<Asset> {
        Some(Asset {
            bytes: format!("<{path}>").into_bytes(),
            mime: "text/javascript".into(),
        })
    }

    fn get(path: &str) -> Response<Cow<'static, [u8]>> {
        respond(&Method::GET, path, bundle)
    }

    #[test]
    fn the_frame_page_and_anything_under_assets_are_served() {
        for path in [
            "/scene-frame.html",
            "/assets/three-abc.js",
            "/assets/a/b.js",
        ] {
            let response = get(path);
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(
                response.body().as_ref(),
                format!("<{}>", &path[1..]).as_bytes()
            );
        }
    }

    #[test]
    fn everything_else_is_not_found() {
        let refused = [
            "/",
            "/index.html",
            "/scene-frame.html/",
            "/assets",
            "/assets/",
            "/assets//x.js",
            "/assets/../index.html",
            "/assets/./x.js",
            "/assets/%2e%2e/index.html",
            "/assets\\x.js",
            "/assets/a:b",
            "scene-frame.html",
            "/other/scene-frame.html",
        ];
        for path in refused {
            assert_eq!(get(path).status(), StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[test]
    fn a_path_the_bundle_does_not_have_is_not_found() {
        let response = respond(&Method::GET, "/assets/missing.js", |_| None);
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn every_response_carries_the_sandbox_headers_even_a_refusal() {
        let responses = [
            get("/scene-frame.html"),
            get("/nope"),
            respond(&Method::POST, "/scene-frame.html", bundle),
        ];
        for response in responses {
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_SECURITY_POLICY], POLICY);
            assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        }
    }

    #[test]
    fn the_policy_has_no_network_and_an_opaque_origin() {
        assert!(!POLICY.contains("connect-src"));
        assert!(POLICY.starts_with("default-src 'none'"));
        assert!(POLICY.ends_with("sandbox allow-scripts"));
        assert!(!POLICY.contains("allow-same-origin"));
    }

    #[test]
    fn the_assets_own_type_is_what_is_sent() {
        let response = get("/assets/x.js");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript");
    }

    #[test]
    fn a_head_request_has_no_body_and_other_methods_are_refused() {
        let head = respond(&Method::HEAD, "/scene-frame.html", bundle);
        assert_eq!(head.status(), StatusCode::OK);
        assert!(head.body().is_empty());
        let post = respond(&Method::POST, "/scene-frame.html", bundle);
        assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}
