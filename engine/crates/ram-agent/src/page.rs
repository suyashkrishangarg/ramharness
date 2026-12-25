//! A look at a web page the agent wrote.
//!
//! A model that writes a page rarely opens it: a 120B model made an animation
//! in which nothing moved, searched its own file for links and called that
//! "verified". So after a page is written, the browser that is on this computer
//! opens it unseen, and the result of the edit says what went wrong: errors of
//! its scripts, files it did not find, nothing on it, nothing moving. With
//! `view_image`, a model that sees pictures gets the page as one.
//!
//! The page is code of the agent, so it gets nothing the agent's commands do
//! not have. The browser reaches one place, a small proxy in this process,
//! and that answers only for files of the workspace the agent may read. No
//! other host, no port of this computer, no `file:` address. Its profile is
//! new and thrown away after. `RAMHARNESS_PAGE_CHECK=0` turns it off.

use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::net::TcpStream;

const OFF_ENV: &str = "RAMHARNESS_PAGE_CHECK";
/// A name that never exists (RFC 2606): only the proxy knows it.
const HOST: &str = "page.invalid";
/// Where the page sends its errors.
const REPORTS: &str = "/.ramharness-look";
/// When the two pictures are taken, in milliseconds of the page's own time.
const EARLY: u32 = 700;
const LATE: u32 = 2600;
/// Longer than this and the edit goes on without a look.
const PATIENCE: Duration = Duration::from_secs(15);
const MAX_PAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_PROBLEMS: usize = 5;

/// Runs before the page's own scripts, on the first line, so that the line
/// numbers in errors stay right. Questions to a person would wait forever.
const EARS: &str = "<script>(()=>{const s=(k,m)=>{try{fetch('/.ramharness-look',{method:'POST',body:k+' '+m})}catch(e){}};\
const at=(f,l)=>f?' ('+String(f).split('/').pop()+(l?', line '+l:'')+')':'';\
addEventListener('error',e=>{const t=e.target;if(t&&t!==window&&(t.src||t.href))s('file',t.src||t.href);else s('error',(e.message||'error')+at(e.filename,e.lineno))},true);\
addEventListener('unhandledrejection',e=>s('error','Unhandled rejection: '+(e.reason&&e.reason.message||e.reason)));\
const c=console.error;console.error=(...a)=>{s('error',a.map(String).join(' '));c.apply(console,a)};\
window.alert=()=>{};window.confirm=()=>true;window.prompt=()=>null})()</script>";

/// Says whether the agent may read a file.
pub type MayRead = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// What the browser showed.
#[derive(Debug, Default)]
pub struct Look {
    /// What went wrong, in words for the model.
    pub problems: Vec<String>,
    /// The page needs something from the web, which it did not get here: what
    /// else went wrong may only follow from that.
    pub web: Vec<String>,
    /// Whether anything moved; `None` when the page has no animation.
    pub moved: Option<bool>,
    pub empty: bool,
    /// The page as a PNG.
    pub picture: Vec<u8>,
}

impl Look {
    /// The look in a few words, for the result of an edit.
    pub fn words(&self) -> String {
        if !self.web.is_empty() {
            return format!(
                "[ramharness] Opened in a browser without the internet, so {} did not load and the page could not be checked.",
                self.web.join(", ")
            );
        }
        let mut wrong = self.problems.clone();
        if self.empty {
            wrong.push("Nothing can be seen on it.".to_string());
        } else if self.moved == Some(false) {
            wrong.push(
                "It has animation code, but nothing visible moved in its first seconds, before any click."
                    .to_string(),
            );
        }
        if wrong.is_empty() {
            let moves = if self.moved == Some(true) {
                ", and it moves"
            } else {
                ""
            };
            return format!("[ramharness] Opened in a browser: no script errors{moves}.");
        }
        format!(
            "[ramharness] Opened in a browser:\n- {}",
            wrong.join("\n- ")
        )
    }
}

/// Whether `file` is by its name a web page.
pub fn is_page(file: &str) -> bool {
    file.rsplit_once('.').is_some_and(|(_, ending)| {
        ending.eq_ignore_ascii_case("html") || ending.eq_ignore_ascii_case("htm")
    })
}

/// Whether `text` is a whole page that a browser can open as it is, not a
/// template or the entry of a project that is built first.
fn stands_alone(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.contains("<html") || lower.contains("<!doctype html"))
        && !["{%", "<%", "<?php", "%public_url%"]
            .iter()
            .any(|mark| lower.contains(mark))
        && ![".ts\"", ".tsx\"", ".jsx\"", ".vue\"", ".svelte\""]
            .iter()
            .any(|source| lower.contains(source))
}

/// Whether the page means to move without a click.
fn animates(text: &str) -> bool {
    [
        "requestAnimationFrame",
        "@keyframes",
        "setInterval",
        "<animate",
        ".animate(",
    ]
    .iter()
    .any(|sign| text.contains(sign))
}

/// The browser on this computer, when there is one the page can be opened in.
pub fn browser() -> Option<PathBuf> {
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            if std::env::var(OFF_ENV).is_ok_and(|value| value == "0") {
                return None;
            }
            find_browser()
        })
        .clone()
}

/// The browser on this computer, whatever it is for.
#[cfg(windows)]
pub fn find_browser() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
        .flat_map(|root| {
            [
                "Microsoft/Edge/Application/msedge.exe",
                "Google/Chrome/Application/chrome.exe",
                "BraveSoftware/Brave-Browser/Application/brave.exe",
            ]
            .map(|tail| root.join(tail))
        })
        .find(|path| path.is_file())
}

#[cfg(target_os = "macos")]
pub fn find_browser() -> Option<PathBuf> {
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn find_browser() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "brave-browser",
    ];
    std::env::split_paths(&path)
        .flat_map(|dir| names.map(|name| dir.join(name)))
        .find(|path| path.is_file())
}

/// Opens `file`, which lies under `root`, and says what the browser showed.
/// `None` when it is no whole page, there is no browser, or it took too long.
pub async fn look(root: &Path, file: &Path, may_read: MayRead) -> Option<Look> {
    let browser = browser()?;
    let text = std::fs::read_to_string(file).ok()?;
    if text.len() > MAX_PAGE_BYTES || !stands_alone(&text) {
        return None;
    }
    let inside = file.strip_prefix(root).ok()?;
    let address = inside
        .components()
        .map(|part| escaped(&part.as_os_str().to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/");
    let reports = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let mut proxy = tokio::task::JoinSet::new();
    proxy.spawn(serve(
        listener,
        root.to_path_buf(),
        may_read,
        reports.clone(),
    ));
    let place = tempfile::tempdir().ok()?;
    let shoot = |after: u32| shot(&browser, place.path(), port, &address, after);
    let pictures = tokio::time::timeout(PATIENCE, async {
        if animates(&text) {
            let (early, late) = tokio::join!(shoot(EARLY), shoot(LATE));
            (early, late)
        } else {
            (None, shoot(LATE).await)
        }
    })
    .await;
    proxy.abort_all();
    let (early, late) = pictures.ok()?;
    let picture = late?;
    let shown = image::load_from_memory(&picture).ok()?.to_rgb8();
    let moved = early.and_then(|early| {
        let early = image::load_from_memory(&early).ok()?.to_rgb8();
        (early.dimensions() == shown.dimensions()).then(|| differs(&early, &shown))
    });
    let mut look = Look {
        moved,
        empty: is_empty(&shown),
        picture,
        ..Look::default()
    };
    let reports = reports
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    for report in reports {
        sort_in(&mut look, &report);
    }
    Some(look)
}

/// Puts one report of the page where it belongs.
fn sort_in(look: &mut Look, report: &str) {
    let own = format!("http://{HOST}/");
    let (kind, text) = report.split_once(' ').unwrap_or(("error", report));
    let text: String = text.trim().chars().take(300).collect();
    if kind == "file" && !text.starts_with(&own) {
        if text.starts_with("http") {
            let host = text.split('/').nth(2).unwrap_or(&text).to_string();
            if !look.web.contains(&host) {
                look.web.push(host);
            }
        }
        return;
    }
    let problem = if kind == "file" {
        format!("Not found: {}", text.trim_start_matches(&own))
    } else {
        text
    };
    if !look.problems.contains(&problem) && look.problems.len() < MAX_PROBLEMS {
        look.problems.push(problem);
    }
}

/// One picture of the page, `after` milliseconds of its own time.
async fn shot(
    browser: &Path,
    place: &Path,
    port: u16,
    address: &str,
    after: u32,
) -> Option<Vec<u8>> {
    let picture = place.join(format!("{after}.png"));
    let mut command = tokio::process::Command::new(browser);
    command
        .args([
            "--headless=new",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-sync",
            "--disable-background-networking",
            "--mute-audio",
            "--hide-scrollbars",
            "--enable-unsafe-swiftshader",
            "--window-size=1280,800",
            // Everything goes to the proxy, also what names this computer.
            "--proxy-bypass-list=<-loopback>",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ])
        .arg(format!("--proxy-server=http://127.0.0.1:{port}"))
        .arg(format!("--virtual-time-budget={after}"))
        .arg(format!(
            "--user-data-dir={}",
            place.join(after.to_string()).display()
        ))
        .arg(format!("--screenshot={}", picture.display()))
        .arg(format!("http://{HOST}/{address}"))
        .env_clear()
        .envs(ram_tools::policy::host_environment())
        .current_dir(place)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command.status().await.ok()?;
    std::fs::read(picture).ok()
}

/// Whether two pictures of the page differ by more than a blinking cursor.
fn differs(one: &image::RgbImage, other: &image::RgbImage) -> bool {
    let changed = one
        .pixels()
        .zip(other.pixels())
        .filter(|(a, b)| apart(**a, **b) > 24)
        .count();
    changed > 40
}

/// Whether the page is one colour all over.
fn is_empty(picture: &image::RgbImage) -> bool {
    let Some(first) = picture.pixels().next() else {
        return true;
    };
    picture
        .pixels()
        .filter(|pixel| apart(*first, **pixel) > 12)
        .count()
        < 40
}

fn apart(a: image::Rgb<u8>, b: image::Rgb<u8>) -> u32 {
    a.0.iter()
        .zip(b.0.iter())
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum()
}

async fn serve(
    listener: TcpListener,
    root: PathBuf,
    may_read: MayRead,
    reports: Arc<Mutex<Vec<String>>>,
) {
    let mut open = tokio::task::JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        let (root, may_read, reports) = (root.clone(), may_read.clone(), reports.clone());
        open.spawn(async move {
            let _ = answer(stream, &root, &may_read, &reports).await;
        });
        while open.try_join_next().is_some() {}
    }
}

/// Answers one request the browser makes of its proxy.
async fn answer(
    mut stream: TcpStream,
    root: &Path,
    may_read: &MayRead,
    reports: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut request = Vec::new();
    let mut part = [0u8; 4096];
    let head = loop {
        let read = stream.read(&mut part).await?;
        request.extend_from_slice(&part[..read]);
        if let Some(end) = request.windows(4).position(|four| four == b"\r\n\r\n") {
            break end;
        }
        if read == 0 || request.len() > 64 * 1024 {
            return Ok(());
        }
    };
    let words = String::from_utf8_lossy(&request[..head]).into_owned();
    let target = words.split(' ').nth(1).unwrap_or_default();
    // `GET http://page.invalid/a.html HTTP/1.1`; anything else is not ours.
    let Some(path) = target
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_prefix(HOST))
        .filter(|path| path.starts_with('/'))
    else {
        return reply(&mut stream, "403 Forbidden", "text/plain", b"").await;
    };
    if path == REPORTS {
        let length: usize = words
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())?
            })
            .unwrap_or(0)
            .min(16 * 1024);
        while request.len() < head + 4 + length {
            let read = stream.read(&mut part).await?;
            if read == 0 {
                break;
            }
            request.extend_from_slice(&part[..read]);
        }
        let report = String::from_utf8_lossy(&request[head + 4..]).into_owned();
        {
            let mut reports = reports
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if reports.len() < 50 {
                reports.push(report);
            }
        }
        return reply(&mut stream, "204 No Content", "text/plain", b"").await;
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let file = dunce::canonicalize(root.join(plain(path).trim_start_matches('/')))
        .ok()
        .filter(|file| file.starts_with(root) && file.is_file() && may_read(file));
    let Some((file, bytes)) = file.and_then(|file| {
        let bytes = std::fs::read(&file).ok()?;
        Some((file, bytes))
    }) else {
        // A browser asks for the icon by itself; that is no fault of the page.
        return reply(&mut stream, "404 Not Found", "text/plain", b"").await;
    };
    let kind = kind_of(&file);
    if kind.starts_with("text/html") {
        let bytes = with_ears(&String::from_utf8_lossy(&bytes));
        return reply(&mut stream, "200 OK", kind, bytes.as_bytes()).await;
    }
    reply(&mut stream, "200 OK", kind, &bytes).await
}

/// The page with [`EARS`] before its first script, after a doctype.
fn with_ears(page: &str) -> String {
    let lower = page.to_ascii_lowercase();
    let after = |tag: &str| {
        let start = lower.find(tag)?;
        Some(start + lower[start..].find('>')? + 1)
    };
    let at = after("<head")
        .or_else(|| after("<html"))
        .or_else(|| after("<!doctype"))
        .unwrap_or(0);
    format!("{}{EARS}{}", &page[..at], &page[at..])
}

async fn reply(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await
}

fn kind_of(file: &Path) -> &'static str {
    let ending = file
        .extension()
        .map(|ending| ending.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ending.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" | "webmanifest" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "txt" | "md" | "csv" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// `text` as a part of an address.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The path an address stands for.
fn plain(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = (bytes[at] == b'%')
            .then(|| path.get(at + 1..at + 3))
            .flatten()
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        out.push(byte.unwrap_or(bytes[at]));
        at += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    async fn seen(files: &[(&str, &str)], page: &str) -> Option<Look> {
        let dir = tempfile::tempdir().expect("dir");
        let root = dunce::canonicalize(dir.path()).expect("root");
        for (name, text) in files {
            std::fs::write(root.join(name), text).expect("file");
        }
        look(
            &root,
            &root.join(page),
            Arc::new(|file: &Path| !file.ends_with("secret.js")),
        )
        .await
    }

    #[test]
    fn only_whole_pages_are_opened() {
        assert!(stands_alone("<!DOCTYPE html><p>hi"));
        for other in [
            "<p>a part</p>",
            "<html>{% block body %}",
            "<html><script type=module src=\"/src/main.tsx\"></script>",
        ] {
            assert!(!stands_alone(other), "{other}");
        }
        assert!(is_page("a/B.HTML") && !is_page("a.htmlx") && !is_page("html"));
    }

    #[test]
    fn addresses_come_back_as_paths() {
        assert_eq!(plain(&escaped("a b/ü%.html")), "a b/ü%.html");
        assert_eq!(plain("/a%2"), "/a%2");
    }

    #[test]
    fn the_first_line_stays_the_first_line() {
        let page = with_ears("<!doctype html>\n<html>\n<head lang=x><title>a</title>");
        assert!(page.starts_with("<!doctype html>\n<html>\n<head lang=x><script>"));
        assert_eq!(page.lines().count(), 3);
    }

    #[test]
    fn a_look_is_told_in_few_words() {
        let mut look = Look::default();
        assert_eq!(
            look.words(),
            "[ramharness] Opened in a browser: no script errors."
        );
        look.moved = Some(false);
        sort_in(&mut look, "error x is not defined (a.html, line 3)");
        sort_in(&mut look, "error x is not defined (a.html, line 3)");
        sort_in(&mut look, "file http://page.invalid/b.js");
        assert_eq!(look.problems.len(), 2);
        assert!(
            look.words().contains("- Not found: b.js\n"),
            "{}",
            look.words()
        );
        sort_in(&mut look, "file https://cdn.example/three.js");
        assert!(look.words().contains("cdn.example did not load"));
    }

    /// Needs a browser; without one there is nothing to test.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_browser_finds_what_is_wrong() {
        if browser().is_none() {
            return;
        }
        let still = "<!doctype html>\n<html><head><style>@keyframes a{to{opacity:1}}</style></head><body><h1>Hello there</h1>\n<script src=\"gone.js\"></script><script src=\"secret.js\"></script>\n<script>nothing.here()</script></body></html>";
        let Some(look) = seen(&[("a b.html", still), ("secret.js", "1")], "a b.html").await else {
            // A computer that is too busy, or one whose browser will not start.
            return;
        };
        let words = look.words();
        assert!(words.contains("Not found: gone.js"), "{words}");
        assert!(words.contains("Not found: secret.js"), "{words}");
        assert!(words.contains("nothing is not defined"), "{words}");
        assert!(words.contains("line 4)"), "{words}");
        assert!(words.contains("nothing visible moved"), "{words}");
        assert!(!look.empty && !look.picture.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_reaches_nothing_but_its_own_files() {
        if browser().is_none() {
            return;
        }
        let other = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let port = other.local_addr().expect("address").port();
        let page = format!(
            "<!doctype html><html><body><b>Hi</b><div id=x style=\"position:absolute;background:red;width:90px;height:90px\"></div><script>\nfetch('http://127.0.0.1:{port}/').then(()=>console.error('REACHED')).catch(()=>console.error('kept'));\nlet n=0;setInterval(()=>{{x.style.left=(n+=9)+'px'}},50)</script></body></html>"
        );
        let Some(look) = seen(&[("a.html", &page)], "a.html").await else {
            return;
        };
        assert_eq!(look.moved, Some(true));
        // The proxy refuses, and nobody knocked at the other port.
        let knocked = tokio::time::timeout(Duration::from_millis(50), other.accept()).await;
        assert!(knocked.is_err());
    }
}
