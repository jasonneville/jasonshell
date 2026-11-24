//! The `icon` URI scheme (`http://icon.localhost/...` on Windows).
//!
//! Routes (anything else is 404, nothing touches the disk):
//!
//! * `GET|HEAD /<hash>`: an icon PNG from the [`IconStore`]. `public, max-age=31536000, immutable`
//!   (the URL is a content hash, so the bytes behind it never change).
//! * `GET|HEAD /preview/<hash>`: a window preview PNG. `no-store` (it shows other apps' window
//!   contents) and only for the task-preview and task-gallery webviews.
//!
//! `<hash>` must be exactly 32 lowercase hex characters. The handler answers off the UI thread.

use super::preview::{self, PreviewStore, PREVIEW_PATH_PREFIX};
use super::{IconHash, IconStore};
use crate::shell_windows::{TASK_GALLERY_LABEL, TASK_PREVIEW_LABEL};
use std::borrow::Cow;
use tauri::http::{header, Method, Response, StatusCode};
use tauri::{Builder, Runtime};

pub(crate) const SCHEME: &str = "icon";
const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
/// Webviews allowed to read window previews.
const PREVIEW_VIEWERS: [&str; 2] = [TASK_PREVIEW_LABEL, TASK_GALLERY_LABEL];

type Reply = Response<Cow<'static, [u8]>>;

enum Route {
    Icon(IconHash),
    Preview(IconHash),
}

fn parse_route(path: &str) -> Option<Route> {
    let rest = path.strip_prefix('/')?;
    if let Some(hash) = rest
        .strip_prefix(PREVIEW_PATH_PREFIX)
        .and_then(|tail| tail.strip_prefix('/'))
    {
        return IconHash::parse(hash).map(Route::Preview);
    }
    IconHash::parse(rest).map(Route::Icon)
}

fn reply(status: StatusCode, cache: &str, body: Cow<'static, [u8]>, is_png: bool) -> Reply {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CONTENT_LENGTH, body.len().to_string());
    builder = if is_png {
        builder.header(header::CONTENT_TYPE, "image/png")
    } else {
        builder.header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
    };
    builder.body(body).unwrap_or_else(|_| {
        let mut fallback = Response::new(Cow::Borrowed(&[][..]));
        *fallback.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        fallback
    })
}

fn error_reply(status: StatusCode) -> Reply {
    reply(status, "no-store", Cow::Borrowed(&[]), false)
}

/// Pure request handler (the registered closure only adds threading), so it is testable.
pub(crate) fn serve(
    method: &Method,
    path: &str,
    webview_label: &str,
    icons: &IconStore,
    previews: &PreviewStore,
) -> Reply {
    let head = method == Method::HEAD;
    if method != Method::GET && !head {
        let mut response = error_reply(StatusCode::METHOD_NOT_ALLOWED);
        response
            .headers_mut()
            .insert(header::ALLOW, header::HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    let Some(route) = parse_route(path) else {
        return error_reply(StatusCode::NOT_FOUND);
    };
    let (bytes, cache) = match route {
        Route::Icon(hash) => (icons.blob(&hash), IMMUTABLE_CACHE),
        Route::Preview(hash) => {
            if !PREVIEW_VIEWERS.contains(&webview_label) {
                return error_reply(StatusCode::FORBIDDEN);
            }
            (previews.get(&hash), "no-store")
        }
    };
    let Some(bytes) = bytes else {
        return error_reply(StatusCode::NOT_FOUND);
    };
    let length = bytes.len();
    if head {
        let mut response = reply(StatusCode::OK, cache, Cow::Borrowed(&[]), true);
        if let Ok(value) = header::HeaderValue::from_str(&length.to_string()) {
            response.headers_mut().insert(header::CONTENT_LENGTH, value);
        }
        return response;
    }
    reply(StatusCode::OK, cache, Cow::Owned(bytes.to_vec()), true)
}

/// Registers the asynchronous `icon` scheme on the app builder.
pub(crate) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol(SCHEME, |context, request, responder| {
        let label = context.webview_label().to_string();
        let method = request.method().clone();
        let path = request.uri().path().to_string();
        // Answer off the UI thread: the handler itself runs there.
        tauri::async_runtime::spawn_blocking(move || {
            responder.respond(serve(
                &method,
                &path,
                &label,
                super::global(),
                preview::global(),
            ));
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stores() -> (IconStore, PreviewStore) {
        (
            IconStore::new(1024 * 1024),
            PreviewStore::new(8, 1024 * 1024),
        )
    }

    fn header_of<'a>(reply: &'a Reply, name: &str) -> &'a str {
        reply
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    }

    #[test]
    fn serves_a_stored_icon_with_immutable_cache_and_nosniff() {
        let (icons, previews) = stores();
        let icon = icons
            .intern_png(vec![0x89, b'P', b'N', b'G', 1, 2, 3])
            .expect("icon");
        let path = format!("/{}", icon.hash().to_hex());
        let reply = serve(&Method::GET, &path, "bottom-bar", &icons, &previews);
        assert_eq!(reply.status(), StatusCode::OK);
        assert_eq!(header_of(&reply, "content-type"), "image/png");
        assert_eq!(
            header_of(&reply, "cache-control"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(header_of(&reply, "x-content-type-options"), "nosniff");
        assert_eq!(reply.body().as_ref(), &[0x89, b'P', b'N', b'G', 1, 2, 3]);
        assert!(reply.headers().get("access-control-allow-origin").is_none());
    }

    #[test]
    fn head_returns_headers_and_length_without_a_body() {
        let (icons, previews) = stores();
        let icon = icons.intern_png(vec![9; 40]).expect("icon");
        let path = format!("/{}", icon.hash().to_hex());
        let reply = serve(&Method::HEAD, &path, "bottom-bar", &icons, &previews);
        assert_eq!(reply.status(), StatusCode::OK);
        assert_eq!(header_of(&reply, "content-length"), "40");
        assert!(reply.body().is_empty());
    }

    #[test]
    fn only_get_and_head_are_allowed() {
        let (icons, previews) = stores();
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            let reply = serve(
                &method,
                "/00000000000000000000000000000000",
                "x",
                &icons,
                &previews,
            );
            assert_eq!(reply.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
            assert_eq!(header_of(&reply, "allow"), "GET, HEAD");
        }
    }

    #[test]
    fn unknown_and_malformed_paths_are_404_and_never_reach_a_filesystem() {
        let (icons, previews) = stores();
        let bad = [
            "/",
            "",
            "/00000000000000000000000000000000",
            "/../secret",
            "/..%2f..%2fWindows%2fwin.ini",
            "/C:/Windows/win.ini",
            "/00000000000000000000000000000000/extra",
            "/00000000000000000000000000000000.png",
            "/0000000000000000000000000000000G",
            "/ABCDEFABCDEFABCDEFABCDEFABCDEFAB",
            "/preview",
            "/preview/",
            "/preview/zz",
            "/preview/../00000000000000000000000000000000",
            "//preview/00000000000000000000000000000000",
            "/icons/00000000000000000000000000000000",
        ];
        for path in bad {
            let reply = serve(&Method::GET, path, "task-preview", &icons, &previews);
            assert_eq!(reply.status(), StatusCode::NOT_FOUND, "path {path:?}");
            assert_eq!(header_of(&reply, "cache-control"), "no-store");
            assert!(reply.body().is_empty());
        }
    }

    #[test]
    fn previews_are_no_store_and_limited_to_preview_webviews() {
        let (icons, previews) = stores();
        let url = previews.insert(vec![7; 64]).expect("preview");
        assert!(url.starts_with(super::super::ICON_ORIGIN));
        let path = format!("/preview/{}", url.rsplit('/').next().expect("hash"));
        let path = path.as_str();
        for label in ["task-preview", "task-gallery"] {
            let reply = serve(&Method::GET, path, label, &icons, &previews);
            assert_eq!(reply.status(), StatusCode::OK, "{label}");
            assert_eq!(header_of(&reply, "cache-control"), "no-store");
        }
        for label in ["bottom-bar", "top-bar", "search-panel", ""] {
            let reply = serve(&Method::GET, path, label, &icons, &previews);
            assert_eq!(reply.status(), StatusCode::FORBIDDEN, "{label:?}");
            assert!(reply.body().is_empty());
        }
        previews.clear();
        let reply = serve(&Method::GET, path, "task-preview", &icons, &previews);
        assert_eq!(reply.status(), StatusCode::NOT_FOUND, "cleared on hide");
    }

    #[test]
    fn icon_hashes_do_not_resolve_in_the_preview_namespace_and_vice_versa() {
        let (icons, previews) = stores();
        let icon = icons.intern_png(vec![1; 10]).expect("icon");
        let preview_url = previews.insert(vec![2; 10]).expect("preview");
        let preview_hash = preview_url.rsplit('/').next().expect("hash").to_string();
        let as_preview = format!("/preview/{}", icon.hash().to_hex());
        assert_eq!(
            serve(&Method::GET, &as_preview, "task-preview", &icons, &previews).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            serve(
                &Method::GET,
                &format!("/{preview_hash}"),
                "task-preview",
                &icons,
                &previews
            )
            .status(),
            StatusCode::NOT_FOUND
        );
    }
}
