//! Pages the model made, served to a sandboxed frame.
//!
//! A page runs its own scripts, so it gets its own origin (`artifact://`) and
//! none of the app's powers: the response sandboxes it (an opaque origin, no
//! navigation of the app), allows no network unless the user turned it on,
//! and serves only files inside the folder the page itself is in.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

use tauri::State;
use tauri::http;

#[cfg(any(windows, target_os = "android"))]
const ORIGIN: &str = "http://artifact.localhost";
#[cfg(not(any(windows, target_os = "android")))]
const ORIGIN: &str = "artifact://localhost";

/// Where a page may load libraries and fonts from when the network is on.
const CDNS: &str = "https://cdnjs.cloudflare.com https://cdn.jsdelivr.net https://unpkg.com \
                    https://esm.sh https://fonts.googleapis.com https://fonts.gstatic.com";

/// Runs before the page: hands links to the app and reports errors.
///
/// On Windows the webview adds the app's bridge to every frame and it cannot be
/// removed. It does nothing here: messages from a frame do not reach the app's
/// handler, and `connect-src 'none'` with an opaque origin stops the other way
/// in. `docs/adr/0057` has the check.
const PRELUDE: &str = r#"<script>(function(){
const tell = (m) => parent.postMessage(Object.assign({ ramharness: 'artifact' }, m), '*');
addEventListener('error', (e) => tell({ type: 'error', text: e.message ? e.message + (e.lineno ? ' (line ' + e.lineno + ')' : '') : 'Something on the page failed to load' }), true);
addEventListener('unhandledrejection', (e) => tell({ type: 'error', text: String((e.reason && e.reason.message) || e.reason) }));
addEventListener('click', (e) => {
  const a = e.target && e.target.closest && e.target.closest('a[href]');
  if (a && /^https?:/.test(a.href) && !a.href.startsWith(location.origin)) { e.preventDefault(); tell({ type: 'open', url: a.href }); }
}, true);
})()</script>"#;

struct Page {
    html: String,
    folder: Option<PathBuf>,
    network: bool,
}

#[derive(Default)]
pub struct Pages {
    next: std::sync::atomic::AtomicU32,
    pages: Mutex<HashMap<String, Page>>,
}

/// Keeps a page and returns the address its frame loads. `folder` lets a page
/// from a project load the files beside it. A page replaces its older self.
#[tauri::command]
pub fn artifact_put(
    pages: State<'_, Pages>,
    key: String,
    html: String,
    folder: Option<String>,
    network: bool,
) -> Result<String, String> {
    let serial = pages
        .next
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut held = pages.pages.lock().map_err(|err| err.to_string())?;
    let prefix = format!("{key}~");
    held.retain(|id, _| !id.starts_with(&prefix));
    let id = format!("{prefix}{serial}");
    let folder = folder.and_then(|path| std::fs::canonicalize(path).ok());
    held.insert(
        id.clone(),
        Page {
            html,
            folder,
            network,
        },
    );
    Ok(format!("{ORIGIN}/{id}/"))
}

fn policy(network: bool) -> String {
    let cdns = if network { CDNS } else { "" };
    let images = if network { "https:" } else { "" };
    format!(
        "sandbox allow-scripts allow-forms allow-modals allow-pointer-lock; default-src 'none'; \
         script-src 'unsafe-inline' 'unsafe-eval' blob: {ORIGIN} {cdns}; \
         style-src 'unsafe-inline' {ORIGIN} {cdns}; font-src data: {ORIGIN} {cdns}; \
         img-src data: blob: {ORIGIN} {images}; media-src data: blob: {ORIGIN}; \
         worker-src blob:; connect-src 'none'; form-action 'none'; base-uri 'none'"
    )
}

fn respond(status: u16, mime: &str, csp: &str, body: Vec<u8>) -> http::Response<Vec<u8>> {
    http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Content-Security-Policy", csp)
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("Cache-Control", "no-store")
        // The page's origin is opaque, so its own module scripts are
        // cross-origin to it.
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_default()
}

/// Puts the prelude first, after a doctype so the page keeps standards mode.
fn with_prelude(html: &str) -> String {
    let start = html.len() - html.trim_start().len();
    let is_doctype = html
        .get(start..start + 9)
        .is_some_and(|head| head.eq_ignore_ascii_case("<!doctype"));
    let at = if is_doctype {
        html[start..]
            .find('>')
            .map_or(0, |offset| start + offset + 1)
    } else {
        0
    };
    let doctype = if is_doctype { "" } else { "<!doctype html>" };
    format!("{doctype}{}{PRELUDE}{}", &html[..at], &html[at..])
}

fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(byte) = hex {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A file inside `folder`, never outside it and never a hidden one.
fn inside(folder: &Path, relative: &str) -> Option<PathBuf> {
    if relative
        .split(['/', '\\'])
        .any(|part| part.starts_with('.') || part.contains(':'))
    {
        return None;
    }
    let path = std::fs::canonicalize(folder.join(relative)).ok()?;
    (path.starts_with(folder) && path.is_file()).then_some(path)
}

/// Answers `artifact://localhost/<id>/<path>`.
pub fn serve(pages: &Pages, path: &str) -> http::Response<Vec<u8>> {
    let gone = || respond(404, "text/plain", "default-src 'none'", Vec::new());
    let path = path.trim_start_matches('/');
    let (id, relative) = path.split_once('/').unwrap_or((path, ""));
    let Ok(held) = pages.pages.lock() else {
        return gone();
    };
    let Some(page) = held.get(&decode(id)) else {
        return gone();
    };
    let csp = policy(page.network);
    if relative.is_empty() {
        let html = with_prelude(&page.html).into_bytes();
        return respond(200, "text/html; charset=utf-8", &csp, html);
    }
    page.folder
        .as_deref()
        .and_then(|folder| inside(folder, &decode(relative)))
        .and_then(|path| Some((mime(&path), std::fs::read(&path).ok()?)))
        .map_or_else(gone, |(kind, body)| respond(200, kind, &csp, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(folder: Option<PathBuf>, network: bool) -> Pages {
        let pages = Pages::default();
        pages.pages.lock().unwrap().insert(
            "a~0".to_string(),
            Page {
                html: "<!DOCTYPE html><html><body>hi</body></html>".to_string(),
                folder,
                network,
            },
        );
        pages
    }

    #[test]
    fn a_page_is_sandboxed_and_offline() {
        let answer = serve(&pages(None, false), "/a~0/");
        let csp = answer.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap();
        assert!(csp.starts_with("sandbox allow-scripts"), "{csp}");
        assert!(!csp.contains("allow-same-origin"), "{csp}");
        assert!(csp.contains("connect-src 'none'"), "{csp}");
        assert!(!csp.contains("https:"), "{csp}");
        let body = String::from_utf8(answer.into_body()).unwrap();
        assert!(body.starts_with("<!DOCTYPE html><script>"), "{body}");
        assert_eq!(serve(&pages(None, false), "/b~0/").status(), 404);
    }

    #[test]
    fn only_files_beside_the_page_are_served() {
        let root = std::env::temp_dir().join(format!("rh-artifact-{}", std::process::id()));
        let site = root.join("site");
        std::fs::create_dir_all(site.join("css")).unwrap();
        std::fs::write(site.join("css/a b.css"), "x{}").unwrap();
        std::fs::write(site.join(".env"), "KEY=1").unwrap();
        std::fs::write(root.join("secret.txt"), "no").unwrap();
        let held = pages(Some(std::fs::canonicalize(&site).unwrap()), false);
        assert_eq!(serve(&held, "/a~0/css/a%20b.css").status(), 200);
        for path in ["/a~0/.env", "/a~0/../secret.txt", "/a~0/%2e%2e/secret.txt", "/a~0/..%5csecret.txt", "/a~0/css"] {
            assert_eq!(serve(&held, path).status(), 404, "{path}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
