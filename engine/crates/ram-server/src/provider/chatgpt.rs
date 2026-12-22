//! Signing in with ChatGPT, so a person's own plan pays for the model
//! (ADR 0062). It follows OpenAI's flow for open-source programs that run on
//! the user's computer:
//! <https://developers.openai.com/siwc/token-sharing-open-source>.
//!
//! The browser does the sign-in. We get a client id of our own per account,
//! an hour's access token and a refresh token that changes with each use.
//! They are kept in `~/.ramharness/secrets`, which the model's file tools and
//! the sandbox refuse, sealed to the Windows user as connector sign-ins are.

use std::fs::File;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ram_agent::responses::MANAGE_USAGE;
use ram_agent::responses::TokenError;
use ram_agent::responses::TokenFuture;
use ram_agent::responses::TokenSource;
use ram_mcp::protect;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;

/// The provider's name in routes.
pub const NAME: &str = "chatgpt";
/// Another address for the sign-in service, for tests.
pub const AUTH_URL_ENV: &str = "RAMHARNESS_CHATGPT_AUTH_URL";
const AUTH_URL: &str = "https://auth.openai.com";
/// What the tokens are for. It names the service, so tests keep it.
const RESOURCE: &str = "https://api.openai.com/v1";
/// Stands for "a new client" in a first sign-in; never saved.
const NEW_CLIENT: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const CALLBACK: &str = "/auth/callback";
/// How long the browser may take.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// A token is renewed this long before it runs out.
const EARLY: u64 = 180;
/// Answers that mean a refresh token is of no more use.
const SPENT: &[&str] = &[
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

/// One ChatGPT account (in one workspace) and our client in it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Account {
    client_id: String,
    subject: String,
    email: String,
    scopes: Vec<String>,
    id_token: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    /// Unix seconds.
    expires_at: u64,
    earliest_refresh_at: Option<u64>,
}

impl Account {
    fn signed_in(&self) -> bool {
        self.refresh_token.is_some() || self.fresh(0)
    }

    fn may_use_plan(&self) -> bool {
        self.scopes.iter().any(|scope| scope == PLAN_SCOPE)
    }

    /// Whether the access token is good for `more` seconds.
    fn fresh(&self, more: u64) -> bool {
        self.access_token.is_some() && self.expires_at > now() + more
    }

    fn forget_tokens(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.expires_at = 0;
    }

    /// Takes a token answer; a refresh leaves out what did not change.
    fn take(&mut self, answer: &Value) {
        let text = |key: &str| answer[key].as_str().map(str::to_string);
        self.access_token = text("access_token");
        self.expires_at = now() + answer["expires_in"].as_u64().unwrap_or(3600);
        self.earliest_refresh_at = answer["earliest_refresh_at"].as_u64();
        self.refresh_token = text("refresh_token").or(self.refresh_token.take());
        self.id_token = text("id_token").or(self.id_token.take());
        if let Some(scope) = answer["scope"].as_str() {
            self.scopes = scope.split_whitespace().map(str::to_string).collect();
        }
    }
}

/// Everything kept in the file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Names this computer to OpenAI. Made once; says nothing about anyone.
    host_id: String,
    /// The client id of the account in use.
    active: Option<String>,
    accounts: Vec<Account>,
}

impl Saved {
    fn active(&self) -> Option<&Account> {
        let id = self.active.as_ref()?;
        self.accounts.iter().find(|a| a.client_id == *id)
    }

    fn account(&mut self, id: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.client_id == id)
    }
}

/// How a sign-in ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub email: String,
    /// False when the person signed in but did not allow the plan's use.
    pub plan: bool,
}

/// The sign-ins of one home folder.
#[derive(Debug, Clone)]
pub struct ChatGpt {
    path: PathBuf,
    auth: String,
}

impl ChatGpt {
    pub fn new(home: &Path) -> Self {
        let auth = std::env::var(AUTH_URL_ENV)
            .ok()
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| AUTH_URL.to_string());
        Self::at(home, &auth)
    }

    /// With the sign-in service at `auth`.
    pub fn at(home: &Path, auth: &str) -> Self {
        Self {
            path: home
                .join(".ramharness")
                .join("secrets")
                .join("chatgpt.json"),
            auth: auth.trim_end_matches('/').to_string(),
        }
    }

    fn read(&self) -> Result<Saved, String> {
        let wrong = |err: &dyn std::fmt::Display| format!("{}: {err}", self.path.display());
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::default()),
            Err(err) => return Err(wrong(&err)),
        };
        let file: Value = serde_json::from_str(&text).map_err(|err| wrong(&err))?;
        match file["sealed"].as_str() {
            Some(sealed) => {
                let bytes = protect::from_hex(sealed).ok_or_else(|| wrong(&"not readable"))?;
                let plain = protect::unseal(&bytes).map_err(|err| wrong(&err))?;
                serde_json::from_slice(&plain).map_err(|err| wrong(&err))
            }
            None => serde_json::from_value(file).map_err(|err| wrong(&err)),
        }
    }

    fn write(&self, saved: &Saved) -> Result<(), String> {
        let wrong = |err: &dyn std::fmt::Display| format!("{}: {err}", self.path.display());
        let plain = serde_json::to_vec(saved).map_err(|err| wrong(&err))?;
        let bytes = if protect::SEALS {
            let sealed = protect::seal(&plain).map_err(|err| wrong(&err))?;
            json!({ "sealed": protect::to_hex(&sealed) })
                .to_string()
                .into_bytes()
        } else {
            plain
        };
        let temp = self.path.with_extension("tmp");
        ram_mcp::auth::write_private(&temp, &bytes).map_err(|err| wrong(&err))?;
        std::fs::rename(&temp, &self.path).map_err(|err| wrong(&err))
    }

    /// Held while the file is read and changed: a refresh token works once,
    /// so two sessions must not both use it.
    async fn lock(&self) -> Result<File, String> {
        let path = self.path.with_extension("lock");
        tokio::task::spawn_blocking(move || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let file = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path)?;
            file.lock()?;
            Ok(file)
        })
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err: std::io::Error| format!("locking the ChatGPT sign-in: {err}"))
    }

    /// Whether a plan can be used now.
    pub fn ready(&self) -> bool {
        self.read().is_ok_and(|saved| {
            saved
                .active()
                .is_some_and(|account| account.signed_in() && account.may_use_plan())
        })
    }

    /// For clients: who is signed in. No token is in it.
    pub fn status(&self) -> Result<Value, String> {
        let saved = self.read()?;
        let say = |account: &Account| {
            json!({
                "id": account.client_id,
                "email": account.email,
                "signed_in": account.signed_in(),
                "plan": account.may_use_plan(),
                "active": saved.active.as_ref() == Some(&account.client_id),
            })
        };
        Ok(json!({
            "ready": self.ready(),
            "accounts": saved.accounts.iter().map(say).collect::<Vec<_>>(),
            "manage_usage": MANAGE_USAGE,
        }))
    }

    /// Changes to another signed-in account, by id or email.
    pub async fn choose(&self, who: &str) -> Result<String, String> {
        let _lock = self.lock().await?;
        let mut saved = self.read()?;
        let mut fits = saved
            .accounts
            .iter()
            .filter(|a| a.client_id == who || a.email.eq_ignore_ascii_case(who));
        let account = fits
            .next()
            .ok_or_else(|| format!("no ChatGPT account {who} was signed in here"))?;
        if fits.next().is_some() {
            return Err(format!(
                "{who} is signed in to more than one workspace; use the id that \
                 `ramharness chatgpt status` shows"
            ));
        }
        if !account.signed_in() {
            return Err(format!(
                "{} is signed out; sign in again with `ramharness chatgpt login`",
                account.email
            ));
        }
        let (id, email) = (account.client_id.clone(), account.email.clone());
        saved.active = Some(id);
        self.write(&saved)?;
        Ok(email)
    }

    /// Signs in through the browser, which `open` sends to an address. A
    /// known account signs in again as itself; `new` adds another.
    pub async fn login(&self, new: bool, open: &(dyn Fn(&str) + Sync)) -> Result<SignedIn, String> {
        // This computer's name is kept before its first use.
        let (host_id, known) = {
            let _lock = self.lock().await?;
            let mut saved = self.read()?;
            if saved.host_id.is_empty() {
                saved.host_id = format!("urn:uuid:{}", uuid::Uuid::new_v4());
                self.write(&saved)?;
            }
            let known = saved.active().or(saved.accounts.last()).cloned();
            (saved.host_id, known.filter(|_| !new))
        };
        // OpenAI may refuse a first code. It asks for one fresh sign-in, with
        // the client id it gave.
        let mut issued = None;
        let mut again = true;
        let granted = loop {
            match self
                .authorize(&host_id, known.as_ref(), issued.as_deref(), open)
                .await?
            {
                Ok(granted) => break granted,
                Err((client_id, _)) if again => {
                    again = false;
                    issued = Some(client_id);
                }
                Err((_, reason)) => {
                    return Err(format!(
                        "OpenAI signed you in but refused the use of your plan ({reason}). It \
                         allows this for ChatGPT Plus and Pro. On another plan, use an API key."
                    ));
                }
            }
        };
        let Granted {
            client_id,
            nonce,
            discovery,
            answer,
        } = granted;
        let id_token = answer["id_token"]
            .as_str()
            .ok_or("ChatGPT sent no identity")?;
        let person = self
            .identity(id_token, &client_id, &nonce, &discovery)
            .await?;
        if known
            .as_ref()
            .is_some_and(|account| account.subject != person.sub)
        {
            return Err(
                "that was another ChatGPT account. To add it, use `ramharness \
                        chatgpt login --new`."
                    .to_string(),
            );
        }

        let mut account = Account {
            client_id: client_id.clone(),
            subject: person.sub,
            email: person.email.unwrap_or_default(),
            // An answer without scopes granted what was asked (RFC 6749).
            scopes: SCOPES.split(' ').map(str::to_string).collect(),
            ..Account::default()
        };
        account.take(&answer);
        let done = SignedIn {
            email: account.email.clone(),
            plan: account.may_use_plan(),
        };
        let _lock = self.lock().await?;
        let mut saved = self.read()?;
        saved.accounts.retain(|a| a.client_id != client_id);
        saved.accounts.push(account);
        saved.active = Some(client_id);
        self.write(&saved)?;
        Ok(done)
    }

    /// One trip through the browser, and its code changed for tokens. The
    /// inner error is a refused code: the client id it was for, and why.
    async fn authorize(
        &self,
        host_id: &str,
        known: Option<&Account>,
        issued: Option<&str>,
        open: &(dyn Fn(&str) + Sync),
    ) -> Result<Result<Granted, (String, String)>, String> {
        let listener = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|err| format!("could not open a port for the sign-in: {err}"))?;
        let port = listener
            .server_addr()
            .to_ip()
            .map(|addr| addr.port())
            .ok_or("the sign-in has no port")?;
        let redirect = format!("http://127.0.0.1:{port}{CALLBACK}");
        let (state, nonce) = (random(), random());
        let verifier = format!("{}{}", random(), random());
        let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));

        let mut address = url::Url::parse(&format!("{}/api/accounts/authorize", self.auth))
            .map_err(|err| format!("the sign-in address: {err}"))?;
        {
            let mut query = address.query_pairs_mut();
            query
                .append_pair("ext_agent_host_id", host_id)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &redirect)
                .append_pair("scope", SCOPES)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &state)
                .append_pair("nonce", &nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &challenge);
            match (known, issued) {
                (None, Some(id)) => {
                    query.append_pair("client_id", id);
                }
                (None, None) => {
                    query
                        .append_pair("client_id", NEW_CLIENT)
                        .append_pair("agent_name_hint", "ramharness");
                }
                (Some(account), _) => {
                    query
                        .append_pair("client_id", &account.client_id)
                        .append_pair("login_hint", &account.email);
                    if let Some(token) = &account.id_token {
                        query.append_pair("id_token_hint", token);
                    }
                    // They said no before and now ask for it.
                    if !account.may_use_plan() {
                        query.append_pair("prompt", "consent");
                    }
                }
            }
        }
        open(address.as_str());

        let expected = state.clone();
        let back = tokio::task::spawn_blocking(move || wait(&listener, &expected))
            .await
            .map_err(|err| format!("the sign-in stopped: {err}"))??;
        let asked = known.map(|account| account.client_id.as_str()).or(issued);
        let client_id = match (asked, back.client_id) {
            (Some(asked), Some(id)) if id != asked => {
                return Err("ChatGPT answered for another account. To add one, use \
                            `ramharness chatgpt login --new`."
                    .to_string());
            }
            (Some(asked), _) => asked.to_string(),
            (None, Some(id)) if id != NEW_CLIENT => id,
            (None, _) => return Err("ChatGPT did not finish the sign-in; try again".to_string()),
        };
        let discovery = self.discovery().await?;
        let issuer = discovery["issuer"].as_str().unwrap_or(AUTH_URL);
        if back.issuer.is_some_and(|said| said != issuer) {
            return Err("the answer did not come from ChatGPT's sign-in".to_string());
        }
        let answer = self
            .tokens(&[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", &back.code),
                ("code_verifier", &verifier),
                ("redirect_uri", &redirect),
                ("resource", RESOURCE),
            ])
            .await;
        Ok(match answer {
            Ok(answer) => Ok(Granted {
                client_id,
                nonce,
                discovery,
                answer,
            }),
            Err(Refusal::Spent(reason)) => Err((client_id, reason)),
            Err(Refusal::Other(reason)) => return Err(format!("the sign-in failed: {reason}")),
        })
    }

    /// Signs the account in use out, here and at OpenAI. Its client id stays,
    /// for the next time. The answer is a warning when OpenAI did not confirm.
    pub async fn logout(&self) -> Result<Option<String>, String> {
        let _lock = self.lock().await?;
        let mut saved = self.read()?;
        let id = saved
            .active()
            .filter(|account| account.signed_in())
            .map(|account| account.client_id.clone())
            .ok_or("no ChatGPT account is signed in")?;
        let next = saved
            .accounts
            .iter()
            .find(|a| a.client_id != id && a.signed_in())
            .map(|a| a.client_id.clone());
        let Some(account) = saved.account(&id) else {
            return Ok(None);
        };
        let told = match account.refresh_token.clone() {
            Some(token) => self.revoke(&token, &id).await,
            None => Ok(()),
        };
        account.forget_tokens();
        account.id_token = None;
        // With no other account, this one stays chosen, signed out.
        saved.active = next.or(Some(id));
        self.write(&saved)?;
        Ok(told.err().map(|reason| {
            format!(
                "Signed out on this computer, but OpenAI did not confirm it ({reason}). You can \
                 disconnect ramharness in ChatGPT's settings."
            )
        }))
    }

    async fn revoke(&self, token: &str, client_id: &str) -> Result<(), String> {
        let form = [
            ("token", token),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id),
        ];
        let mut reason = String::new();
        for wait in [0, 1, 3] {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let discovery = match self.discovery().await {
                Ok(discovery) => discovery,
                Err(err) => {
                    reason = err;
                    continue;
                }
            };
            let Some(address) = discovery["revocation_endpoint"].as_str() else {
                return Err("it named no address for that".to_string());
            };
            match http()?.post(address).form(&form).send().await {
                Ok(answer) if answer.status().is_success() => return Ok(()),
                Ok(answer) if answer.status().is_server_error() => {
                    reason = format!("HTTP {}", answer.status().as_u16());
                }
                Ok(answer) => return Err(format!("HTTP {}", answer.status().as_u16())),
                Err(err) => reason = err.without_url().to_string(),
            }
        }
        Err(reason)
    }

    /// The access token of the account in use, renewed when it is about to
    /// run out or is the one just `refused`.
    async fn access(&self, refused: Option<String>) -> Result<String, TokenError> {
        let sign_in = |why: &str| {
            TokenError::SignIn(format!(
                "{why}\nRemedy: choose Continue with ChatGPT in Settings, or run `ramharness \
                 chatgpt login`."
            ))
        };
        let good = |account: &Account| {
            let held_back = account.earliest_refresh_at.is_some_and(|at| at > now());
            let fresh = account.fresh(if held_back { 0 } else { EARLY });
            (fresh && account.access_token != refused)
                .then(|| account.access_token.clone())
                .flatten()
        };
        let current = |saved: &Saved| {
            let account = saved
                .active()
                .filter(|account| account.signed_in())
                .ok_or_else(|| sign_in("You are not signed in to ChatGPT."))?;
            if !account.may_use_plan() {
                return Err(sign_in("ramharness may not use your ChatGPT plan yet."));
            }
            Ok(account.clone())
        };
        let account = current(&self.read().map_err(TokenError::Temporary)?)?;
        if let Some(token) = good(&account) {
            return Ok(token);
        }
        // Another session may have renewed it while this one waited.
        let _lock = self.lock().await.map_err(TokenError::Temporary)?;
        let mut saved = self.read().map_err(TokenError::Temporary)?;
        let mut account = current(&saved)?;
        if let Some(token) = good(&account) {
            return Ok(token);
        }
        let Some(refresh) = account.refresh_token.clone() else {
            return Err(sign_in("Your ChatGPT sign-in has run out."));
        };
        let answer = self
            .tokens(&[
                ("grant_type", "refresh_token"),
                ("client_id", &account.client_id),
                ("refresh_token", &refresh),
                ("resource", RESOURCE),
            ])
            .await;
        let result = match answer {
            Ok(answer) => {
                account.take(&answer);
                account.access_token.clone().ok_or_else(|| {
                    TokenError::Temporary("ChatGPT's sign-in sent no token".to_string())
                })
            }
            Err(Refusal::Spent(_)) => {
                account.forget_tokens();
                Err(sign_in("Your ChatGPT sign-in has run out."))
            }
            // Nothing changed; keep what is saved.
            Err(Refusal::Other(reason)) => {
                return Err(TokenError::Temporary(format!(
                    "ChatGPT's sign-in could not be renewed: {reason}"
                )));
            }
        };
        if let Some(slot) = saved.account(&account.client_id.clone()) {
            *slot = account;
        }
        self.write(&saved).map_err(TokenError::Temporary)?;
        result
    }

    async fn tokens(&self, form: &[(&str, &str)]) -> Result<Value, Refusal> {
        let other = |err: &dyn std::fmt::Display| Refusal::Other(err.to_string());
        let answer = http()
            .map_err(Refusal::Other)?
            .post(format!("{}/api/accounts/oauth/token", self.auth))
            .form(form)
            .send()
            .await
            .map_err(|err| other(&err.without_url()))?;
        let status = answer.status();
        let body = answer
            .text()
            .await
            .map_err(|err| other(&err.without_url()))?;
        let said: Value = serde_json::from_str(&body).unwrap_or_default();
        if status.is_success() {
            return Ok(said);
        }
        // `error` is a word (OAuth) or an object with a `code`.
        let code = said["error"]
            .as_str()
            .or_else(|| said["error"]["code"].as_str())
            .unwrap_or_default();
        let detail = said["error_description"]
            .as_str()
            .or_else(|| said["error"]["message"].as_str())
            .unwrap_or_default();
        let text = format!("HTTP {} {code} {detail}", status.as_u16());
        let text = text.trim().to_string();
        Err(if SPENT.contains(&code) {
            Refusal::Spent(text)
        } else {
            Refusal::Other(text)
        })
    }

    async fn discovery(&self) -> Result<Value, String> {
        json_at(&format!("{}/.well-known/openid-configuration", self.auth)).await
    }

    /// Checks who signed in: the signature, who issued it, that it is for our
    /// client and answers this attempt.
    async fn identity(
        &self,
        token: &str,
        client_id: &str,
        nonce: &str,
        discovery: &Value,
    ) -> Result<Person, String> {
        let bad = |err: &dyn std::fmt::Display| format!("the identity ChatGPT sent: {err}");
        let header = jsonwebtoken::decode_header(token).map_err(|err| bad(&err))?;
        let keys = discovery["jwks_uri"]
            .as_str()
            .ok_or_else(|| bad(&"no keys to check it with"))?;
        let keys: jsonwebtoken::jwk::JwkSet =
            serde_json::from_value(json_at(keys).await?).map_err(|err| bad(&err))?;
        let key = header
            .kid
            .as_deref()
            .and_then(|id| keys.find(id))
            .ok_or_else(|| bad(&"it is signed with an unknown key"))?;
        let key = jsonwebtoken::DecodingKey::from_jwk(key).map_err(|err| bad(&err))?;
        let mut rules = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
        rules.set_audience(&[client_id]);
        rules.set_issuer(&[discovery["issuer"].as_str().unwrap_or(AUTH_URL)]);
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let person = jsonwebtoken::decode::<Person>(token, &key, &rules)
            .map_err(|err| bad(&err))?
            .claims;
        if person.nonce.as_deref() != Some(nonce) {
            return Err(bad(&"it answers another sign-in"));
        }
        Ok(person)
    }
}

impl TokenSource for ChatGpt {
    fn token(&self, refused: Option<String>) -> TokenFuture {
        let this = self.clone();
        Box::pin(async move { this.access(refused).await })
    }
}

/// The token for a request outside a turn, such as the list of models.
pub(super) fn token(home: &Path) -> impl Future<Output = Result<String, String>> {
    let chatgpt = ChatGpt::new(home);
    async move {
        chatgpt.access(None).await.map_err(|err| match err {
            TokenError::SignIn(reason) | TokenError::Temporary(reason) => reason,
        })
    }
}

/// What a finished authorization gave.
struct Granted {
    client_id: String,
    nonce: String,
    discovery: Value,
    answer: Value,
}

enum Refusal {
    /// The refresh token (or code) is of no more use.
    Spent(String),
    Other(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Spent(text) | Self::Other(text)) = self;
        formatter.write_str(text)
    }
}

/// What an ID token says that we use.
#[derive(Deserialize)]
struct Person {
    sub: String,
    email: Option<String>,
    nonce: Option<String>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// 244 random bits, as 64 hex digits.
fn random() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|err| err.to_string())
}

async fn json_at(address: &str) -> Result<Value, String> {
    let wrong = |err: reqwest::Error| {
        format!(
            "ChatGPT's sign-in could not be reached: {}",
            err.without_url()
        )
    };
    http()?
        .get(address)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(wrong)?
        .json()
        .await
        .map_err(wrong)
}

struct Callback {
    code: String,
    client_id: Option<String>,
    issuer: Option<String>,
}

/// Waits for the browser to come back with `state`. Anything else that calls
/// the port is turned away and does not end the wait.
fn wait(listener: &tiny_http::Server, state: &str) -> Result<Callback, String> {
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("no sign-in within five minutes".to_string());
        }
        let Ok(Some(request)) = listener.recv_timeout(left) else {
            continue;
        };
        let Some(result) = read_callback(request.url(), state) else {
            let _ = request.respond(tiny_http::Response::empty(404));
            continue;
        };
        let page = match &result {
            Ok(_) => "You can close this tab and go back to ramharness.",
            Err(_) => "The sign-in did not finish. ramharness says why.",
        };
        let _ = request.respond(tiny_http::Response::from_string(page));
        return result;
    }
}

fn read_callback(target: &str, state: &str) -> Option<Result<Callback, String>> {
    let address = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let get = |key: &str| {
        address
            .query_pairs()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    };
    if address.path() != CALLBACK || get("state").as_deref() != Some(state) {
        return None;
    }
    Some(match (get("error"), get("code")) {
        (Some(error), _) if error == "access_denied" => Err(
            "the sign-in ended without permission to use your plan. If you did not \
                 say no yourself, the plan may not include this: OpenAI allows it for ChatGPT \
                 Plus and Pro."
                .to_string(),
        ),
        (Some(error), _) => {
            let detail = get("error_description").unwrap_or_default();
            Err(format!("ChatGPT refused the sign-in: {error} {detail}")
                .trim()
                .to_string())
        }
        (None, Some(code)) => Ok(Callback {
            code,
            client_id: get("client_id"),
            issuer: get("iss"),
        }),
        (None, None) => Err("ChatGPT sent no code".to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_browsers_own_answer_ends_the_wait() {
        assert!(read_callback("/auth/callback?code=a&state=other", "s").is_none());
        assert!(read_callback("/callback?code=a&state=s", "s").is_none());
        assert!(read_callback("/favicon.ico", "s").is_none());
        let back = read_callback("/auth/callback?code=a%2Bb&state=s&client_id=oaiapp_1", "s")
            .expect("ours")
            .expect("signed in");
        assert_eq!(back.code, "a+b");
        assert_eq!(back.client_id.as_deref(), Some("oaiapp_1"));
        let no = read_callback("/auth/callback?error=access_denied&state=s", "s").expect("ours");
        assert!(no.err().expect("refused").contains("without permission"));
    }
}
