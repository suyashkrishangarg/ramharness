//! Pages that build themselves with JavaScript, for `web_fetch`.
//!
//! Such a page arrives almost empty. Jina Reader (`r.jina.ai`) opens it in a
//! browser and gives its text back; it needs no key, and `JINA_API_KEY`
//! raises its limit. Only the page's address is sent, and only when anyone
//! may know it: never one on this computer or a private network, and never
//! one that carries a password or a token ([`may_be_shared`]).
//! `RAMHARNESS_READER=off` turns this off.
//!
//! It is not a way past a refusal. A page that answers 401, 403 or 429 stays
//! an error, and a captcha is not taken for the page.

use std::net::IpAddr;
use std::net::SocketAddr;

use serde_json::Value;
use serde_json::json;

use crate::provider::keys;

const READER_URL: &str = "https://r.jina.ai/";
/// A page with less text than this and a script is taken for unfinished.
const FEW_CHARS: usize = 400;

/// What a browser made of a page.
pub struct Read {
    pub title: Option<String>,
    pub text: String,
}

/// Whether the text of a page seems to be missing until its scripts run.
pub fn is_unfinished(html: &str, text: &str) -> bool {
    text.chars().count() < FEW_CHARS && html.to_ascii_lowercase().contains("<script")
}

/// Whether the address may be sent to another service. `reached` is the
/// machine that answered for it, which shows a private one behind any name.
pub fn may_be_shared(url: &reqwest::Url, reached: Option<SocketAddr>) -> bool {
    const SECRETS: [&str; 9] = [
        "token",
        "key=",
        "sig",
        "auth",
        "secret",
        "passw",
        "session",
        "code=",
        "credential",
    ];
    let named = url
        .host_str()
        .is_some_and(|host| host.trim_end_matches('.').contains('.'));
    let rest = format!(
        "{}#{}",
        url.query().unwrap_or_default(),
        url.fragment().unwrap_or_default()
    )
    .to_ascii_lowercase();
    url.scheme() == "https"
        && named
        && url.username().is_empty()
        && url.password().is_none()
        && !SECRETS.iter().any(|word| rest.contains(word))
        && reached.is_some_and(|address| is_public(address.ip()))
}

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            let [first, second, ..] = v4.octets();
            let shared = first == 100 && (64..128).contains(&second);
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || shared)
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            let local = first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80;
            !(v6.is_loopback() || v6.is_unspecified() || local)
        }
    }
}

/// Opens `page` in Jina's browser. `None` when that is turned off, does not
/// work or brings nothing: what `web_fetch` has then stands.
pub async fn read(client: &reqwest::Client, page: &reqwest::Url) -> Option<Read> {
    if std::env::var("RAMHARNESS_READER").is_ok_and(|value| value.trim() == "off") {
        return None;
    }
    // The credential store may take a moment.
    let key = tokio::task::spawn_blocking(|| keys::read("JINA_API_KEY"))
        .await
        .ok()
        .flatten();
    let key = ram_agent::keys::split(&key.unwrap_or_default());
    read_at(client, READER_URL, key.first().map(String::as_str), page).await
}

async fn read_at(
    client: &reqwest::Client,
    reader: &str,
    key: Option<&str>,
    page: &reqwest::Url,
) -> Option<Read> {
    let mut request = client
        .post(reader)
        .header("Accept", "application/json")
        // Without these it may give a copy from before the scripts ran.
        .header("X-Engine", "browser")
        .header("X-No-Cache", "true")
        .header("X-Retain-Images", "none")
        .json(&json!({"url": page.as_str()}));
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.ok()?.error_for_status().ok()?;
    from_answer(&response.json().await.ok()?)
}

fn from_answer(answer: &Value) -> Option<Read> {
    let part = |name: &str| answer.pointer(name).and_then(Value::as_str).map(str::trim);
    let warning = part("/data/warning").unwrap_or_default();
    if warning.to_ascii_lowercase().contains("captcha") {
        return None;
    }
    Some(Read {
        title: part("/data/title")
            .filter(|title| !title.is_empty())
            .map(str::to_string),
        text: part("/data/content")?.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(url: &str, reached: &str) -> bool {
        let url = reqwest::Url::parse(url).expect("a url");
        may_be_shared(&url, Some(reached.parse().expect("an address")))
    }

    #[test]
    fn only_an_address_anyone_may_know_is_shared() {
        let public = "93.184.216.34:443";
        assert!(shared("https://example.com/docs?page=2#start", public));
        assert!(shared("https://example.com/", "[2606:2800:220:1::1]:443"));
        for url in [
            "http://example.com/",
            "https://wiki/",
            "https://me:pass@example.com/",
            "https://example.com/file?X-Amz-Signature=abc",
            "https://example.com/?access_token=abc",
            "https://example.com/#id_token=abc",
        ] {
            assert!(!shared(url, public), "{url}");
        }
        for reached in [
            "127.0.0.1:443",
            "10.1.2.3:443",
            "192.168.1.4:443",
            "169.254.1.1:443",
            "100.100.1.1:443",
            "[::1]:443",
            "[fd00::1]:443",
            "[fe80::1]:443",
            "[::ffff:10.0.0.1]:443",
        ] {
            assert!(!shared("https://wiki.example.com/", reached), "{reached}");
        }
        let url = reqwest::Url::parse("https://example.com/").expect("a url");
        assert!(!may_be_shared(&url, None));
    }

    #[test]
    fn a_short_page_with_a_script_is_unfinished() {
        assert!(is_unfinished("<div id=root></div><SCRIPT src=a>", "App"));
        assert!(!is_unfinished("<p>Hello</p>", "Hello"));
        assert!(!is_unfinished("<script>", &"word ".repeat(100)));
    }

    #[test]
    fn a_captcha_is_not_the_page() {
        let answer = |warning: Value| json!({"code": 200, "data": {"title": " ", "content": " Text ", "warning": warning}});
        let read = from_answer(&answer(Value::Null)).expect("read");
        assert_eq!((read.title, read.text.as_str()), (None, "Text"));
        assert!(from_answer(&answer(json!("This page maybe requiring CAPTCHA"))).is_none());
        assert!(from_answer(&json!({"code": 402, "data": null})).is_none());
    }

    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn live_page_that_needs_scripts() {
        use ram_agent::external::ExternalTools;
        let text = crate::web::WebFetch::new(true)
            .call(
                crate::web::WEB_FETCH_TOOL,
                json!({"url": "https://quotes.toscrape.com/js/"}),
            )
            .await
            .expect("read");
        assert!(
            text.contains("Albert Einstein") && text.contains("Jina Reader"),
            "{text}"
        );
    }
}
