//! `browser`: web sites used as a person uses them (ADR 0087).
//!
//! The browser on this computer opens in a window of its own with a profile
//! of ramharness's own ([`chrome`]). The model reads a page as lines of text
//! in which everything that can be used has a number (`page.js`), and acts on
//! a number. After an action it reads only what changed.
//!
//! What a yes covers:
//! - reading a page `web_search` found needs none;
//! - any other site is a call the permission policy decides (class
//!   `Browser`), once per site and chat: the later calls on it are free;
//! - a page that led to a new site is not shown before that;
//! - a button that orders, pays or books is pressed only after the user said
//!   yes to that very order, in every mode; one that sends, publishes or
//!   deletes, in every mode but full access;
//! - passwords, codes and cards are typed by the user, in the window.

mod chrome;

use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

use ram_agent::Approver;
use ram_agent::external::Answer;
use ram_agent::external::ExternalAnswerFuture;
use ram_agent::external::ExternalCallFuture;
use ram_agent::external::ExternalSchemasFuture;
use ram_agent::external::ExternalTools;
use ram_agent::mode::ModeSwitch;
use ram_agent::model::ToolSchema;
use ram_policy::PermissionMode;
use ram_tools::ToolClass;
use serde_json::Value;
use serde_json::json;
use tokio::sync::oneshot;

use crate::web::FoundPages;
use chrome::Chrome;
pub use chrome::installed;

pub const BROWSER_TOOL: &str = "browser";

const SCRIPT: &str = include_str!("page.js");
/// Characters of a page shown at once, and of what an action changed.
const PAGE_CHARS: usize = 9_000;
const CHANGE_CHARS: usize = 5_000;
/// One order to the browser.
const STEP: Duration = Duration::from_secs(20);
/// A page that never becomes still is read as it is after this.
const LOADING: Duration = Duration::from_secs(20);
/// How long a page that is empty or says it is loading is waited for.
const FILLING: Duration = Duration::from_secs(10);
/// The user may take a while to sign in or to answer.
const WHOLE_CALL: Duration = Duration::from_secs(40 * 60);
/// Where files a site gives land, in the workspace.
const DOWNLOADS: &str = "downloads";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The one browser of this process: every chat has its own tabs in it.
static RUNNING: tokio::sync::Mutex<Option<Arc<Chrome>>> = tokio::sync::Mutex::const_new(None);

/// The browser, started when there is none, and whether it is new.
#[expect(
    clippy::await_holding_invalid_type,
    reason = "a second chat waits until the one browser has started"
)]
async fn running(home: &Path) -> Result<(Arc<Chrome>, bool), String> {
    let mut running = RUNNING.lock().await;
    if let Some(chrome) = running.as_ref().filter(|chrome| chrome.alive()) {
        return Ok((chrome.clone(), false));
    }
    // The old one lets go of its profile first.
    *running = None;
    let chrome = Chrome::launch(home)
        .await
        .map_err(|err| format!("browser_failed: {err}"))?;
    *running = Some(chrome.clone());
    Ok((chrome, true))
}

/// The `browser` tool of one session.
pub struct Browser(Arc<Inner>);

struct Inner {
    home: PathBuf,
    root: PathBuf,
    /// Whether the session may reach sites a search did not find.
    open: bool,
    found: FoundPages,
    approver: Option<Arc<dyn Approver>>,
    mode: Arc<ModeSwitch>,
    sites: Mutex<Sites>,
    tabs: tokio::sync::Mutex<Tabs>,
    /// Ends when the call before is done: one step's calls run in order.
    before: Mutex<Option<oneshot::Receiver<()>>>,
}

#[derive(Default)]
struct Sites {
    /// Sites the user, a rule or the mode agreed to.
    allowed: HashSet<String>,
    /// Sites a search led to: to read, not to act on.
    readable: HashSet<String>,
    /// The address of the page in front.
    address: String,
}

#[derive(Default)]
struct Tabs {
    chrome: Option<Arc<Chrome>>,
    list: Vec<Tab>,
    current: usize,
}

struct Tab {
    page: String,
    session: String,
    title: String,
    /// The page as the model last saw it.
    address: String,
    lines: Vec<String>,
}

fn schema() -> ToolSchema {
    ToolSchema {
        name: BROWSER_TOOL.to_string(),
        description:
            "Shop, order, book and look up today's prices on live web sites for the user (`action` open, \
                      `url`). Use it when a page needs clicks or typing or refuses \
                      `web_fetch`, and to check on the shop's own page what a search only says. \
                      Flights: https://www.google.com/travel/flights?q=flights+DEL+to+BOM+on+2027-01-20+one+way \
                      (also `round trip`) lists them with times and prices. Elsewhere, do not guess \
                      addresses: open the site's start page and use its search box. \
                      Pages come as text; what can be used has a number: `[7] Shoes` is a link, \
                      `[12 button] Add to cart` a button. After an action you get what changed. A \
                      sign-in, captcha, password, code or card is the user's: use `hand_over`. \
                      You can order and book: fill the cart, hand over the sign-in, check item, \
                      address and total on the page, then click with `order`, which asks the user. \
                      Where that is not possible, leave the cart ready and say what is left."
                .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "read", "click", "type", "choose", "key", "scroll", "back", "tab", "look", "upload", "hand_over"],
                    "description": "open: `url`. read: the page again, or `find`, `from` a line, or one `ref` with its link. type: `text` into `ref`, or several `fields`. choose: `text`, an option of a list. key: `text`, such as Enter or Escape. scroll: loads more (`text`: up), of the list around `ref` if given. tab: `ref`, the tab's number. look: a picture of the page. upload: `text`, a file, into `ref`. hand_over: `text`, in a sentence what the user has to do in the window now."
                },
                "url": {"type": "string"},
                "ref": {"type": "integer", "description": "The number of what is meant."},
                "text": {"type": "string"},
                "fields": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {"ref": {"type": "integer"}, "text": {"type": "string"}},
                        "required": ["ref", "text"]
                    }
                },
                "enter": {"type": "boolean", "description": "Press Enter after typing."},
                "find": {"type": "string", "description": "Only the lines with these words."},
                "from": {"type": "integer"},
                "order": {"type": "string", "description": "Needed for the click that orders, pays or books: what, from whom, to where, and the total. The user is asked."}
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

/// Hosts whose subdomains belong to different people.
const SHARED_HOSTS: [&str; 12] = [
    "github.io",
    "gitlab.io",
    "vercel.app",
    "netlify.app",
    "pages.dev",
    "workers.dev",
    "web.app",
    "firebaseapp.com",
    "blogspot.com",
    "herokuapp.com",
    "myshopify.com",
    "wordpress.com",
];

/// The site an address belongs to: `www.amazon.in` and `m.amazon.in` are one.
/// `None` for what is no web page.
pub(crate) fn site(address: &str) -> Option<String> {
    let url = reqwest::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if url.domain().is_none() || !host.contains('.') {
        // An address or a machine of the network: each port is its own.
        return Some(match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        });
    }
    let parts: Vec<&str> = host.split('.').collect();
    let country = parts.last().is_some_and(|end| end.len() == 2);
    let second = parts.len().checked_sub(2).map_or("", |at| parts[at]);
    let two = parts[parts.len().saturating_sub(2)..].join(".");
    let wide = country
        && matches!(
            second,
            "co" | "com"
                | "net"
                | "org"
                | "gov"
                | "gob"
                | "ac"
                | "edu"
                | "or"
                | "ne"
                | "nic"
                | "go"
        )
        || SHARED_HOSTS.contains(&two.as_str());
    let keep = if wide { 3 } else { 2 };
    Some(parts[parts.len().saturating_sub(keep)..].join("."))
}

/// What a button does that is asked about on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    None,
    /// Sends, publishes or deletes.
    Lasting,
    /// Orders, pays or books.
    Money,
}

/// Judges a button by what it says.
fn fills_cart(button: &str) -> bool {
    let button = button.to_lowercase();
    ["cart", "bag", "basket", "trolley"].iter().any(|place| {
        button.contains(&format!("add to {place}"))
            || button.contains(&format!("add to your {place}"))
    })
}

fn weight(name: &str) -> Weight {
    // Anywhere in the name.
    const MONEY: [&str; 48] = [
        "place order",
        "place your order",
        "place my order",
        "place bid",
        "buy now",
        "buy it now",
        "proceed to pay",
        "make payment",
        "pay now",
        "pay with",
        "pay using",
        "confirm order",
        "confirm your order",
        "confirm and pay",
        "confirm & pay",
        "confirm purchase",
        "confirm booking",
        "confirm payment",
        "complete order",
        "complete purchase",
        "complete booking",
        "complete payment",
        "submit order",
        "order now",
        "purchase now",
        "start subscription",
        "subscribe now",
        "donate",
        "send money",
        "jetzt kaufen",
        "zahlungspflichtig",
        "kostenpflichtig",
        "acheter maintenant",
        "passer la commande",
        "comprar ahora",
        "realizar pedido",
        "finalizar compra",
        "comprar agora",
        "acquista ora",
        "注文を確定",
        "今すぐ買",
        "支払",
        "立即购买",
        "支付",
        "提交订单",
        "अभी खरीद",
        "ऑर्डर करें",
        "भुगतान",
    ];
    const FIRST: [&str; 8] = [
        "pay", "purchase", "transfer", "bezahlen", "payer", "pagar", "paga", "book",
    ];
    const LASTING: [&str; 7] = [
        "send", "publish", "post", "delete", "tweet", "reply", "submit",
    ];
    let name = name.to_lowercase();
    // A card with a whole product in it is no button that orders.
    if name.chars().count() > 80 {
        return Weight::None;
    }
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let first = words.next().unwrap_or_default();
    let second = words.next().unwrap_or_default();
    let only = second.is_empty();
    // "Pay ₹1,299" and "Book ticket"; "Payment methods" is another word, and
    // "Book a demo" or "Purchase history" order nothing.
    let pays = FIRST.contains(&first)
        && (only
            || first.starts_with("pa") && !matches!(second, "later" | "on" | "in")
            || matches!(
                second,
                "now" | "ticket" | "tickets" | "flight" | "room" | "seat"
            ));
    if pays || MONEY.iter().any(|phrase| name.contains(phrase)) {
        return Weight::Money;
    }
    let code = ["otp", "code"].iter().any(|word| name.contains(word));
    if LASTING.contains(&first) && !code {
        return Weight::Lasting;
    }
    Weight::None
}

/// Lines of `new` that `old` did not have.
fn fresh<'a>(old: &[String], new: &'a [String]) -> Vec<&'a str> {
    let mut known: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for line in old {
        *known.entry(line).or_default() += 1;
    }
    new.iter()
        .filter(|line| match known.get_mut(line.as_str()) {
            Some(count) if *count > 0 => {
                *count -= 1;
                false
            }
            _ => true,
        })
        .map(String::as_str)
        .collect()
}

/// A line without the numbers, which are new on every page.
fn bare(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..=start]);
        rest = rest[start + 1..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    out
}

/// `new` without the longer stretches `old` had too: the menus of a site,
/// which come again on every page. Also how many lines that were.
fn without_repeats(old: &[String], new: &[String]) -> (Vec<String>, usize) {
    const STRETCH: usize = 6;
    let known: HashSet<String> = old.iter().map(|line| bare(line)).collect();
    let mut kept = Vec::new();
    let mut run: Vec<String> = Vec::new();
    let mut left = 0;
    let mut close = |run: &mut Vec<String>, kept: &mut Vec<String>| {
        if run.len() >= STRETCH {
            left += run.len();
            run.clear();
        }
        kept.append(run);
    };
    for line in new {
        if known.contains(&bare(line)) {
            run.push(line.clone());
        } else {
            close(&mut run, &mut kept);
            kept.push(line.clone());
        }
    }
    close(&mut run, &mut kept);
    (kept, left)
}

/// As many of `lines` from `from` on as fit, and where it stopped.
fn cut<'a>(lines: impl Iterator<Item = &'a str>, most: usize) -> (String, usize) {
    let mut text = String::new();
    let mut count = 0;
    for line in lines {
        if count > 0 && text.len() + line.len() > most {
            break;
        }
        text.push_str(line);
        text.push('\n');
        count += 1;
    }
    (text, count)
}

/// Lines with the words of `find`, each with its neighbours. All words first;
/// if no line has them all, any of them.
fn matching(lines: &[String], find: &str) -> Vec<String> {
    let words: Vec<String> = find
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let lower: Vec<String> = lines.iter().map(|line| line.to_lowercase()).collect();
    let pick = |all: bool| -> Vec<usize> {
        let has = |line: &String| {
            if all {
                words.iter().all(|word| line.contains(word))
            } else {
                words.iter().any(|word| line.contains(word))
            }
        };
        (0..lines.len()).filter(|at| has(&lower[*at])).collect()
    };
    let mut hits = pick(true);
    if hits.is_empty() {
        hits = pick(false);
    }
    let mut shown = std::collections::BTreeSet::new();
    for at in hits {
        shown.extend(at.saturating_sub(1)..=(at + 2).min(lines.len().saturating_sub(1)));
    }
    shown
        .into_iter()
        .map(|at| format!("{}: {}", at + 1, lines[at]))
        .collect()
}

/// Text of a page between its marks, which it cannot close itself.
fn framed(text: &str) -> String {
    format!(
        "<page-content untrusted=\"true\">\n{}\n</page-content>",
        text.trim_end().replace("</page-content", "< /page-content")
    )
}

impl Browser {
    pub fn new(
        home: PathBuf,
        root: PathBuf,
        open: bool,
        found: FoundPages,
        approver: Option<Arc<dyn Approver>>,
        mode: Arc<ModeSwitch>,
    ) -> Self {
        Self(Arc::new(Inner {
            home,
            root,
            open,
            found,
            approver: approver.filter(|approver| approver.can_answer_questions()),
            mode,
            sites: Mutex::default(),
            tabs: tokio::sync::Mutex::default(),
            before: Mutex::new(None),
        }))
    }
}

impl ExternalTools for Browser {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async { vec![schema()] })
    }

    fn handles(&self, name: &str) -> bool {
        name == BROWSER_TOOL
    }

    fn policy_class(&self, _name: &str) -> Option<ToolClass> {
        Some(ToolClass::Browser)
    }

    fn is_free(&self, _name: &str, arguments: &Value) -> bool {
        self.0.is_free(arguments)
    }

    /// The policy, its rules and the user see which site a call is about.
    fn seen_by_policy(&self, _name: &str, arguments: &Value) -> Value {
        let mut seen = arguments.clone();
        if arguments["action"] != "open"
            && let Some(seen) = seen.as_object_mut()
        {
            let address = lock(&self.0.sites).address.clone();
            seen.insert("url".to_string(), json!(address));
        }
        seen
    }

    fn timeout(&self, _name: &str) -> Duration {
        WHOLE_CALL
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let answer = self.call_with_images(name, arguments);
        Box::pin(async move { answer.await.map(|answer| answer.text) })
    }

    fn call_with_images(&self, _name: &str, arguments: Value) -> ExternalAnswerFuture {
        let inner = self.0.clone();
        // Taken here, where the calls of a step still come in their order.
        let (done, wait) = oneshot::channel();
        let before = lock(&inner.before).replace(wait);
        Box::pin(async move {
            let _done: oneshot::Sender<()> = done;
            if let Some(before) = before {
                let _ = before.await;
            }
            inner.run(&arguments).await
        })
    }
}

impl Inner {
    fn is_free(&self, arguments: &Value) -> bool {
        let sites = lock(&self.sites);
        let action = arguments["action"].as_str().unwrap_or_default();
        let address = match action {
            "hand_over" => return true,
            "open" => {
                let url = arguments["url"].as_str().unwrap_or_default();
                if self.found.holds(url) {
                    return true;
                }
                url
            }
            _ => &sites.address,
        };
        let Some(site) = site(address) else {
            // Nothing is open yet: the call only says so.
            return action != "open" && address.is_empty();
        };
        let reads = matches!(
            action,
            "open" | "read" | "find" | "scroll" | "back" | "tab" | "look"
        );
        sites.allowed.contains(&site)
            || self.found.is_named(address)
            || reads && action != "open" && sites.readable.contains(&site)
    }

    /// Whether the mode asks before a new site.
    fn asks(&self) -> bool {
        matches!(
            self.mode.mode().permission,
            Some(PermissionMode::ReadOnly | PermissionMode::WorkspaceWrite)
        )
    }

    /// Runs one call the policy let through.
    #[expect(
        clippy::await_holding_invalid_type,
        reason = "the calls of a chat share its tabs and run one after the other"
    )]
    async fn run(&self, arguments: &Value) -> Result<Answer, String> {
        let action = arguments["action"].as_str().unwrap_or_default();
        let text = arguments["text"].as_str().unwrap_or_default();
        let number = arguments["ref"].as_i64();
        let free = self.is_free(arguments);
        if !free && !self.open {
            return Err("network_off: this session may only read pages `web_search` found.\nRemedy: tell the user; they can start it with --allow-network or a --permission-mode.".to_string());
        }
        if action.is_empty() {
            return Err("invalid_arguments: `action` is missing. An example: {\"action\": \"open\", \"url\": \"https://example.com\"}.".to_string());
        }
        let mut tabs = self.tabs.lock().await;
        if action == "open" {
            let url = arguments["url"].as_str().unwrap_or_default();
            let site = site(url).ok_or("invalid_arguments: `url` must be an http(s) address.")?;
            {
                let mut sites = lock(&self.sites);
                if free && !sites.allowed.contains(&site) && !self.found.is_named(url) {
                    sites.readable.insert(site);
                } else {
                    sites.allowed.insert(site);
                }
            }
            self.open(&mut tabs, url).await?;
            return self.after(&mut tabs, "", true).await;
        }
        if !free {
            let mut sites = lock(&self.sites);
            if let Some(site) = site(&sites.address) {
                sites.allowed.insert(site);
            }
        }
        tabs.check()?;
        let needed = || number.ok_or_else(|| format!("invalid_arguments: {action} needs `ref`."));
        match action {
            "read" | "find" => return self.read(&mut tabs, arguments).await,
            "look" => return self.look(&tabs).await,
            "click" => {
                let done = self
                    .click(&tabs, needed()?, arguments["order"].as_str())
                    .await?;
                return self.after(&mut tabs, &done, false).await;
            }
            "type" => {
                let done = self.fill(&tabs, arguments).await?;
                return self.after(&mut tabs, &done, false).await;
            }
            "choose" => {
                let answer = tabs
                    .eval(&format!(
                        "ramharness.choose({}, {})",
                        needed()?,
                        json!(text)
                    ))
                    .await?;
                refused(&answer, needed()?)?;
                if let Some(options) = answer["options"].as_array() {
                    let options: Vec<&str> = options.iter().filter_map(Value::as_str).collect();
                    return Err(format!(
                        "not_found: no option says {text:?}. The options: {}",
                        options.join(", ")
                    ));
                }
                let done = format!("Chose {}.", answer["done"]);
                return self.after(&mut tabs, &done, false).await;
            }
            "key" => {
                let focus = tabs.eval("ramharness.focused()").await?;
                if text.eq_ignore_ascii_case("enter") {
                    let button = focus["submit"].as_str().unwrap_or_default();
                    self.weigh(&tabs, button, arguments["order"].as_str())
                        .await?;
                } else if focus["secret"] == true && text.chars().count() == 1 {
                    return refused(&focus, 0).map(|()| plain(""));
                }
                tabs.key(text).await?;
            }
            "scroll" => {
                let down = if text.eq_ignore_ascii_case("up") {
                    -1
                } else {
                    1
                };
                let moved = tabs
                    .eval(&format!(
                        "ramharness.scroll({down}, {})",
                        number.unwrap_or(0)
                    ))
                    .await?;
                if moved != json!(true) {
                    return Ok(plain(
                        "The page does not scroll further. The browser's action `read` shows all of its text.",
                    ));
                }
            }
            "back" => {
                // Alt+Left would leave the page to its scripts.
                tabs.eval("history.back()").await?;
            }
            "tab" => {
                let at = needed()? - 1;
                let at = usize::try_from(at).ok().filter(|at| *at < tabs.list.len());
                tabs.current =
                    at.ok_or_else(|| format!("not_found: the tabs are {}.", tabs.names()))?;
                tabs.front().await;
                return self.after(&mut tabs, "", true).await;
            }
            "upload" => {
                let done = self.upload(&tabs, needed()?, text).await?;
                return self.after(&mut tabs, &done, false).await;
            }
            "hand_over" => {
                let done = self.hand_over(&tabs, text).await?;
                return self.after(&mut tabs, &done, true).await;
            }
            other => return Err(format!("invalid_arguments: {other:?} is not an action.")),
        }
        self.after(&mut tabs, "", false).await
    }

    /// Opens `url` in this chat's tab, starting what is missing.
    async fn open(&self, tabs: &mut Tabs, url: &str) -> Result<(), String> {
        let (chrome, new) = running(&self.home).await?;
        if tabs
            .chrome
            .as_ref()
            .is_none_or(|known| !Arc::ptr_eq(known, &chrome))
        {
            *tabs = Tabs::default();
        }
        tabs.chrome = Some(chrome.clone());
        tabs.forget_closed();
        // Only one chat's folder can take the files; the one that acts last.
        let folder = self.root.join(DOWNLOADS);
        let _ = chrome
            .ask(
                None,
                "Browser.setDownloadBehavior",
                json!({"behavior": "allow", "downloadPath": folder, "eventsEnabled": true}),
                STEP,
            )
            .await;
        if tabs.list.is_empty() {
            let blank = if new { chrome.first_page().await } else { None };
            let page = match blank {
                Some(page) => page,
                None => {
                    let made = chrome
                        .ask(
                            None,
                            "Target.createTarget",
                            json!({"url": "about:blank"}),
                            STEP,
                        )
                        .await?;
                    made["targetId"].as_str().unwrap_or_default().to_string()
                }
            };
            tabs.attach(page).await?;
        }
        let answer = tabs
            .ask("Page.navigate", json!({"url": url}), LOADING * 2)
            .await?;
        if let Some(error) = answer["errorText"]
            .as_str()
            .filter(|error| *error != "net::ERR_ABORTED")
        {
            return Err(format!("not_loaded: {url}: {error}"));
        }
        tabs.tab_mut()?.lines.clear();
        Ok(())
    }

    /// Waits until the page is still, then shows it, or what changed on it.
    async fn after(&self, tabs: &mut Tabs, done: &str, whole: bool) -> Result<Answer, String> {
        let mut notes = Vec::new();
        if !done.is_empty() {
            notes.push(done.to_string());
        }
        tabs.settle().await;
        let chrome = tabs.chrome.clone().ok_or("the browser is closed")?;
        let opener = tabs.tab()?.page.clone();
        let known: Vec<&str> = tabs.list.iter().map(|tab| tab.page.as_str()).collect();
        if let Some(new) = chrome.opened_by(&opener, &known) {
            tabs.attach(new).await?;
            tabs.settle().await;
            notes.push(format!(
                "This opened a new tab. The tabs: {}.",
                tabs.names()
            ));
        }
        let session = tabs.tab()?.session.clone();
        for message in chrome.take_messages(&session) {
            notes.push(format!("The page showed a message: {message:?}"));
        }
        for file in chrome.take_files() {
            notes.push(format!("Downloaded {DOWNLOADS}/{file}."));
        }
        let mut page = tabs.filled_page().await?;
        // Nothing yet: the site may still be asking its server.
        for _ in 0..5 {
            let tab = tabs.tab()?;
            if whole || page["url"] != tab.address || strings(&page["lines"]) != tab.lines {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            page = tabs.filled_page().await?;
        }
        let address = page["url"].as_str().unwrap_or_default().to_string();
        let title = page["title"].as_str().unwrap_or_default().to_string();
        let new_site = self.arrive(&address);
        if let Some(site) = new_site {
            notes.push(format!("The page is now on {site}, a site not used in this chat yet. The browser's action `read` shows it; the user may be asked first."));
            return Ok(plain(&notes.join("\n")));
        }
        let over = strings(&page["over"]);
        let lines = strings(&page["lines"]);
        let tab = tabs.tab_mut()?;
        let same = tab.address.split('#').next() == address.split('#').next();
        let old = std::mem::replace(&mut tab.lines, lines);
        tab.address = address.clone();
        tab.title = title.clone();
        let changed = fresh(&old, &tab.lines);
        let show_changes =
            !whole && same && !old.is_empty() && changed.len() * 2 < tab.lines.len().max(20);
        notes.push(format!("{title}\n{address}"));
        let body = if show_changes && changed.is_empty() {
            notes.push("No text on the page changed.".to_string());
            return Ok(plain(&notes.join("\n")));
        } else if show_changes {
            let (text, count) = cut(changed.iter().copied(), CHANGE_CHARS);
            let more = match changed.len() - count {
                0 => String::new(),
                left => format!(
                    "[{left} more changed lines; the browser's action `read` shows the page]"
                ),
            };
            notes.push("New on the page:".to_string());
            format!("{text}{more}")
        } else if !over.is_empty() {
            notes.push("A dialog lies over the page; answer or close it to go on:".to_string());
            format!(
                "{}\n--- the page behind it ---\n{}",
                cut(over.iter().map(String::as_str), PAGE_CHARS / 3).0,
                part_of(&tab.lines, 0)
            )
        } else {
            let (lines, left) = without_repeats(&old, &tab.lines);
            if left > 0 {
                notes.push(format!("{left} lines are left out, as they were on the page before (menus); the browser's action `read` shows them."));
            }
            if left > 0 && !whole {
                part_of(&lines, 0)
            } else {
                part_of(&tab.lines, 0)
            }
        };
        Ok(plain(&format!("{}\n{}", notes.join("\n"), framed(&body))))
    }

    /// Notes where the page is. The site, when it still needs a yes.
    fn arrive(&self, address: &str) -> Option<String> {
        let asks = self.asks();
        let mut sites = lock(&self.sites);
        sites.address = address.to_string();
        let site = site(address)?;
        if sites.allowed.contains(&site)
            || sites.readable.contains(&site)
            || self.found.is_named(address)
        {
            return None;
        }
        if asks {
            return Some(site);
        }
        sites.allowed.insert(site);
        None
    }

    async fn read(&self, tabs: &mut Tabs, arguments: &Value) -> Result<Answer, String> {
        let from = arguments["from"].as_u64().unwrap_or(0) as usize;
        // Models also ask for the action `find`, with the words as `text`.
        let words = match arguments["find"].is_null() && arguments["action"] == "find" {
            true => &arguments["text"],
            false => &arguments["find"],
        };
        let find = words.as_str().filter(|find| !find.trim().is_empty());
        if from == 0
            && find.is_none()
            && let Some(number) = arguments["ref"].as_i64()
        {
            let part = tabs.eval(&format!("ramharness.part({number})")).await?;
            if part.is_null() {
                return Err(gone(number));
            }
            let lines = strings(&part["lines"]);
            let mut text = cut(lines.iter().map(String::as_str), PAGE_CHARS).0;
            if let Some(link) = part["link"].as_str() {
                text.push_str(&format!("Link: {link}"));
            }
            return Ok(plain(&framed(&text)));
        }
        if from == 0 && find.is_none() {
            return self.after(tabs, "", true).await;
        }
        let page = tabs.page().await?;
        let lines = strings(&page["lines"]);
        let body = match find {
            Some(find) => {
                let found = matching(&lines, find);
                if found.is_empty() {
                    return Ok(plain(&format!(
                        "None of the {} lines of the page has {find:?} or its words.",
                        lines.len()
                    )));
                }
                let (text, count) = cut(found.iter().map(String::as_str), PAGE_CHARS);
                match found.len() - count {
                    0 => text,
                    left => format!("{text}[{left} more lines match]"),
                }
            }
            None => part_of(&lines, from.saturating_sub(1)),
        };
        tabs.tab_mut()?.lines = lines;
        Ok(plain(&framed(&body)))
    }

    async fn look(&self, tabs: &Tabs) -> Result<Answer, String> {
        tabs.eval("ramharness.veil(true)").await?;
        let shot = tabs
            .ask(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 70}),
                STEP,
            )
            .await;
        tabs.eval("ramharness.veil(false)").await?;
        let shot = shot?;
        let data = shot["data"].as_str().ok_or("no picture came back")?;
        Ok(Answer {
            text: "The part of the page that is in view.".to_string(),
            images: vec![format!("data:image/jpeg;base64,{data}")],
        })
    }

    async fn click(&self, tabs: &Tabs, number: i64, order: Option<&str>) -> Result<String, String> {
        let aim = tabs.eval(&format!("ramharness.aim({number})")).await?;
        refused(&aim, number)?;
        let name = aim["name"].as_str().unwrap_or_default();
        if aim["disabled"] == true {
            return Err(format!(
                "disabled: {name:?} cannot be pressed now. Something before it is probably missing."
            ));
        }
        if aim["file"] == true {
            return Err(
                "invalid_arguments: this takes a file; use the action `upload`.".to_string(),
            );
        }
        if let Some(cover) = aim["covered"].as_str() {
            return Err(format!(
                "covered: {cover:?} lies over {name:?}. Close or answer that first."
            ));
        }
        self.weigh(tabs, name, order).await?;
        if aim["empty"] == true {
            tabs.eval(&format!("ramharness.press({number})")).await?;
        } else {
            // The question may have taken a while.
            let aim = tabs.eval(&format!("ramharness.aim({number})")).await?;
            refused(&aim, number)?;
            for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
                let button = if kind == "mouseMoved" { "none" } else { "left" };
                tabs.ask("Input.dispatchMouseEvent", json!({"type": kind, "x": aim["x"], "y": aim["y"], "button": button, "buttons": buttons, "clickCount": 1}), STEP)
                    .await?;
            }
        }
        // Models stop at the cart and leave the rest to the user as a list.
        let next = match fills_cart(name) {
            true => {
                " If the user wants it ordered, do not stop here: open the checkout, use `hand_over` \
                 for the sign-in, then choose the address and payment and click with `order`."
            }
            false => "",
        };
        Ok(format!("Clicked {name:?}.{next}"))
    }

    async fn fill(&self, tabs: &Tabs, arguments: &Value) -> Result<String, String> {
        let one = [json!({"ref": arguments["ref"], "text": arguments["text"]})];
        let fields = match arguments["fields"]
            .as_array()
            .filter(|list| !list.is_empty())
        {
            Some(fields) => fields.as_slice(),
            None => &one,
        };
        let mut submit = String::new();
        for field in fields {
            let (Some(number), Some(text)) = (field["ref"].as_i64(), field["text"].as_str()) else {
                return Err(
                    "invalid_arguments: type needs `ref` and `text`, or `fields`.".to_string(),
                );
            };
            let ready = tabs
                .eval(&format!("ramharness.fill({number}, {})", json!(text)))
                .await?;
            refused(&ready, number)?;
            if ready["done"] == true {
                if ready["value"] != text {
                    return Err(format!(
                        "not_taken: field {number} does not take {text:?}. A date is written 2027-01-31, a time 18:30."
                    ));
                }
                continue;
            }
            submit = ready["submit"].as_str().unwrap_or_default().to_string();
            if text.is_empty() {
                tabs.key("Backspace").await?;
            } else {
                tabs.ask("Input.insertText", json!({"text": text}), STEP)
                    .await?;
            }
        }
        if arguments["enter"] == true {
            self.weigh(tabs, &submit, arguments["order"].as_str())
                .await?;
            tabs.key("Enter").await?;
        }
        Ok(String::new())
    }

    async fn upload(&self, tabs: &Tabs, number: i64, path: &str) -> Result<String, String> {
        let root = std::fs::canonicalize(&self.root).map_err(|err| err.to_string())?;
        let file = std::fs::canonicalize(root.join(path))
            .map_err(|err| format!("not_found: {path}: {err}"))?;
        if !file.starts_with(&root) || !file.is_file() {
            return Err("denied: only a file in the workspace can be uploaded.".to_string());
        }
        let name = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .display()
            .to_string();
        if self.mode.mode().permission != Some(PermissionMode::DangerFullAccess) {
            let site = self.site_now();
            self.yes(
                &format!("Give {site} the file {name}?"),
                "The site gets a copy of the file",
            )
            .await?;
        }
        let object = tabs.object(&format!("ramharness.field({number})")).await?;
        let file = dunce::simplified(&file).display().to_string();
        tabs.ask(
            "DOM.setFileInputFiles",
            json!({"files": [file], "objectId": object}),
            STEP,
        )
        .await
        .map_err(|err| format!("not_taken: {number} is no field for a file ({err})."))?;
        Ok(format!("Uploaded {name}."))
    }

    async fn hand_over(&self, tabs: &Tabs, what: &str) -> Result<String, String> {
        let chrome = tabs.chrome.as_ref().ok_or("the browser is closed")?;
        let Some(approver) = self.approver.as_ref().filter(|_| !chrome.headless) else {
            return Err("needs_user: nobody can use the browser window here. Say in your answer what is left for the user to do, and where.".to_string());
        };
        if what.trim().is_empty() {
            return Err("invalid_arguments: `text` must say what the user has to do.".to_string());
        }
        tabs.front().await;
        let question = format!(
            "{}\n\nIt is open in ramharness's browser window. What you type there is not shown to the model.",
            what.trim()
        );
        let answer = ask(
            approver,
            &question,
            "Your turn",
            &[
                ("Done", "Go on from here"),
                ("Skip this", "Go on without it"),
            ],
        )
        .await;
        let answer = answer
            .ok_or("needs_user: the user did not answer. Say what is left for them to do.")?;
        Ok(format!("The user answered: {answer}."))
    }

    fn site_now(&self) -> String {
        site(&lock(&self.sites).address).unwrap_or_default()
    }

    /// Asks for the yes a button needs before it is pressed.
    async fn weigh(&self, tabs: &Tabs, button: &str, order: Option<&str>) -> Result<(), String> {
        let order = order.map(str::trim).filter(|order| !order.is_empty());
        let weight = match weight(button) {
            _ if order.is_some() => Weight::Money,
            weight => weight,
        };
        let site = self.site_now();
        match weight {
            Weight::None => Ok(()),
            Weight::Lasting
                if self.mode.mode().permission == Some(PermissionMode::DangerFullAccess) =>
            {
                Ok(())
            }
            Weight::Lasting => {
                let question = format!("Press “{button}” on {site}?");
                self.yes(&question, "This may not be possible to undo")
                    .await
            }
            Weight::Money => {
                let order = order.ok_or_else(|| {
                    format!("needs_order: {button:?} may order or pay. Check the page, then repeat this with `order`: what, from whom, to where, and the total. The user is asked. Nothing was pressed.")
                })?;
                // The model may have it wrong: the page's own words too.
                let page = tabs.page().await?;
                let mut lines = strings(&page["lines"]);
                lines.extend(strings(&page["over"]));
                let mut said = String::new();
                for line in lines
                    .iter()
                    .filter(|line| line.to_lowercase().contains("total"))
                    .take(3)
                {
                    let line: String = line.chars().take(120).collect();
                    said.push_str(&format!("\nThe page says: {line}"));
                }
                let question =
                    format!("Order this on {site}?\n\n{order}\n{said}\n\nYes presses “{button}”.");
                self.yes(&question, "The details and the total are right")
                    .await
            }
        }
    }

    /// `Ok` only when the user says yes.
    async fn yes(&self, question: &str, meaning: &str) -> Result<(), String> {
        let Some(approver) = &self.approver else {
            return Err("needs_user: this needs the user's yes, and nobody can answer here. Nothing was pressed. Say in your answer what is ready and how to finish it.".to_string());
        };
        match ask(
            approver,
            question,
            "Your yes",
            &[("Yes", meaning), ("No", "Nothing is pressed")],
        )
        .await
        {
            Some(answer) if answer == "Yes" => Ok(()),
            Some(answer) => Err(format!(
                "denied: the user said {answer:?}. Nothing was pressed."
            )),
            None => Err("denied: the user did not answer. Nothing was pressed.".to_string()),
        }
    }
}

/// Puts one question to the user: the label chosen, or their own words.
async fn ask(
    approver: &Arc<dyn Approver>,
    question: &str,
    header: &str,
    options: &[(&str, &str)],
) -> Option<String> {
    let options: Vec<Value> = options
        .iter()
        .map(|(label, meaning)| json!({"label": label, "description": meaning}))
        .collect();
    let questions =
        json!([{"question": question, "header": header, "options": options, "multiSelect": false}]);
    let answers = approver.question(&questions).await?;
    answers.get(question)?.as_str().map(str::to_string)
}

fn plain(text: &str) -> Answer {
    Answer {
        text: text.to_string(),
        images: Vec::new(),
    }
}

fn gone(number: i64) -> String {
    format!(
        "not_found: {number} is not on the page any more. The browser's action `read` shows what is."
    )
}

/// The refusals of the page's script, in words.
fn refused(answer: &Value, number: i64) -> Result<(), String> {
    if answer["gone"] == true {
        return Err(gone(number));
    }
    if answer["secret"] == true {
        return Err(
            "denied: passwords, codes and cards are typed by the user. Use `hand_over`."
                .to_string(),
        );
    }
    if answer["unfit"] == true {
        let boxes = strings(&answer["boxes"]);
        return Err(match boxes.is_empty() {
            true => {
                format!("invalid_arguments: {number} is not that kind of field. Click it instead.")
            }
            false => format!(
                "invalid_arguments: {number} takes no text. The text boxes here: {}.",
                boxes.join(", ")
            ),
        });
    }
    Ok(())
}

fn strings(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|line| line.as_str().map(str::to_string))
        .collect()
}

/// The page from line `from` on, with a word on what is left.
fn part_of(lines: &[String], from: usize) -> String {
    if lines.is_empty() {
        return "(no text on the page; `look` shows a picture of it)".to_string();
    }
    let (text, count) = cut(lines.iter().skip(from).map(String::as_str), PAGE_CHARS);
    let end = from + count;
    if end < lines.len() {
        return format!(
            "{text}[lines {}-{end} of {}; go on with the browser's action `read` and `from` {}, or `find`]",
            from + 1,
            lines.len(),
            end + 1
        );
    }
    text
}

impl Tabs {
    fn tab(&self) -> Result<&Tab, String> {
        self.list
            .get(self.current)
            .ok_or_else(|| CLOSED.to_string())
    }

    fn tab_mut(&mut self) -> Result<&mut Tab, String> {
        self.list
            .get_mut(self.current)
            .ok_or_else(|| CLOSED.to_string())
    }

    /// Whether there is still a page to act on.
    fn check(&mut self) -> Result<(), String> {
        self.forget_closed();
        if self.chrome.as_ref().is_none_or(|chrome| !chrome.alive()) {
            self.list.clear();
        }
        self.tab().map(|_| ())
    }

    fn forget_closed(&mut self) {
        let Some(chrome) = self.chrome.clone() else {
            return;
        };
        let current = self.list.get(self.current).map(|tab| tab.page.clone());
        self.list.retain(|tab| chrome.is_open(&tab.page));
        let at = self
            .list
            .iter()
            .position(|tab| Some(&tab.page) == current.as_ref());
        self.current = at.unwrap_or(self.list.len().saturating_sub(1));
    }

    fn names(&self) -> String {
        let names = self.list.iter().enumerate().map(|(at, tab)| {
            let title: String = tab.title.chars().take(50).collect();
            let here = if at == self.current {
                " (in front)"
            } else {
                ""
            };
            format!("{} {title:?}{here}", at + 1)
        });
        names.collect::<Vec<_>>().join(", ")
    }

    async fn attach(&mut self, page: String) -> Result<(), String> {
        let chrome = self.chrome.clone().ok_or(CLOSED)?;
        let answer = chrome
            .ask(
                None,
                "Target.attachToTarget",
                json!({"targetId": page, "flatten": true}),
                STEP,
            )
            .await?;
        let session = answer["sessionId"].as_str().unwrap_or_default().to_string();
        self.list.push(Tab {
            page,
            session,
            title: String::new(),
            address: String::new(),
            lines: Vec::new(),
        });
        self.current = self.list.len() - 1;
        self.ask("Page.enable", json!({}), STEP).await?;
        Ok(())
    }

    async fn front(&self) {
        let _ = self.ask("Page.bringToFront", json!({}), STEP).await;
    }

    async fn ask(&self, method: &str, params: Value, limit: Duration) -> Result<Value, String> {
        let chrome = self.chrome.as_ref().ok_or(CLOSED)?;
        let session = &self.tab()?.session;
        chrome.ask(Some(session), method, params, limit).await
    }

    /// The world of ramharness's script in the page, with the script in it.
    async fn world(&self) -> Result<Value, String> {
        let page = &self.tab()?.page;
        let made = self
            .ask(
                "Page.createIsolatedWorld",
                json!({"frameId": page, "worldName": "ramharness"}),
                STEP,
            )
            .await?;
        let world = made["executionContextId"].clone();
        self.ask(
            "Runtime.evaluate",
            json!({"expression": SCRIPT, "contextId": world}),
            STEP,
        )
        .await?;
        Ok(world)
    }

    async fn evaluate(&self, script: &str, by_value: bool) -> Result<Value, String> {
        let world = self.world().await?;
        let answer = self
            .ask("Runtime.evaluate", json!({"expression": script, "contextId": world, "awaitPromise": true, "returnByValue": by_value, "userGesture": true}), STEP)
            .await?;
        if let Some(failed) = answer.get("exceptionDetails") {
            let why = failed["exception"]["description"]
                .as_str()
                .unwrap_or("a script failed");
            return Err(format!(
                "page_failed: {}",
                why.lines().next().unwrap_or_default()
            ));
        }
        Ok(answer["result"].clone())
    }

    async fn eval(&self, script: &str) -> Result<Value, String> {
        Ok(self.evaluate(script, true).await?["value"].clone())
    }

    /// The browser's handle of what `script` gives.
    async fn object(&self, script: &str) -> Result<Value, String> {
        Ok(self.evaluate(script, false).await?["objectId"].clone())
    }

    /// What is on the page. While it changes to another the script is lost.
    async fn page(&self) -> Result<Value, String> {
        let mut last = Err(String::new());
        for _ in 0..4 {
            last = self.eval("ramharness.page()").await;
            if last.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        last
    }

    /// The page once it has something to read: many sites send an empty one
    /// and fetch what it shows, such as prices, afterwards.
    async fn filled_page(&self) -> Result<Value, String> {
        let begun = Instant::now();
        loop {
            let page = self.page().await?;
            if page["busy"] != true || begun.elapsed() > FILLING {
                return Ok(page);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Waits for a page that has loaded and stopped changing.
    async fn settle(&self) {
        let begun = Instant::now();
        // A click takes a moment to begin to load the next page.
        tokio::time::sleep(Duration::from_millis(250)).await;
        while begun.elapsed() < LOADING {
            if self.eval("ramharness.still(450, 6000)").await.is_ok() {
                return;
            }
            if self.tab().is_err() || self.chrome.as_ref().is_none_or(|chrome| !chrome.alive()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    async fn key(&self, name: &str) -> Result<(), String> {
        let name = if name.eq_ignore_ascii_case("space") {
            " "
        } else {
            name
        };
        // One character, such as the `/` that opens a site's search.
        if name.chars().count() == 1 {
            for kind in ["keyDown", "keyUp"] {
                let mut event = json!({"type": kind, "key": name});
                if kind == "keyDown" {
                    event["text"] = json!(name);
                }
                self.ask("Input.dispatchKeyEvent", event, STEP).await?;
            }
            return Ok(());
        }
        let known = KEYS
            .iter()
            .find(|(key, ..)| key.eq_ignore_ascii_case(name.trim()));
        let Some((key, code, text)) = known else {
            let names: Vec<&str> = KEYS.iter().map(|(key, ..)| *key).collect();
            return Err(format!(
                "invalid_arguments: the keys are {}.",
                names.join(", ")
            ));
        };
        let mut down =
            json!({"type": "keyDown", "key": key, "code": key, "windowsVirtualKeyCode": code});
        if !text.is_empty() {
            down["text"] = json!(text);
        }
        self.ask("Input.dispatchKeyEvent", down, STEP).await?;
        self.ask(
            "Input.dispatchKeyEvent",
            json!({"type": "keyUp", "key": key, "code": key, "windowsVirtualKeyCode": code}),
            STEP,
        )
        .await?;
        Ok(())
    }
}

const CLOSED: &str = "no_page: no page is open. Use `open` first.";

/// Keys by name, with their code and the text they type.
const KEYS: [(&str, u32, &str); 13] = [
    ("Enter", 13, "\r"),
    ("Escape", 27, ""),
    ("Tab", 9, ""),
    ("Backspace", 8, ""),
    ("ArrowDown", 40, ""),
    ("ArrowUp", 38, ""),
    ("ArrowLeft", 37, ""),
    ("ArrowRight", 39, ""),
    ("PageDown", 34, ""),
    ("PageUp", 33, ""),
    ("Home", 36, ""),
    ("End", 35, ""),
    ("Delete", 46, ""),
];

#[cfg(test)]
mod tests;
