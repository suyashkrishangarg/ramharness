//! OAuth for HTTP MCP servers (the MCP authorization spec): `ramharness mcp
//! login NAME` signs in once in the browser; sessions then send the token
//! and refresh it when it expires.
//!
//! rmcp does the protocol: discovery from the server's 401 challenge
//! (protected resource and authorization server metadata), dynamic client
//! registration, PKCE and the token exchange. This module keeps the tokens
//! in a file per server URL, sealed to the Windows user with DPAPI
//! (`protect`), and runs the loopback redirect.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use rmcp::ServiceExt;
use rmcp::transport::AuthClient;
use rmcp::transport::AuthError;
use rmcp::transport::AuthorizationManager;
use rmcp::transport::AuthorizationRequest;
use rmcp::transport::CredentialStore;
use rmcp::transport::StoredCredentials;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::auth::OAuthState;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;

/// How long `login` waits for the browser to come back.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

/// Tokens for one server URL, in `<dir>/<hash of the URL>.json`.
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
    url: String,
}

impl FileStore {
    pub fn new(dir: &Path, url: &str) -> Self {
        let digest = sha2::Sha256::digest(url.as_bytes());
        let name: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
        Self {
            path: dir.join(format!("{name}.json")),
            url: url.to_string(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether tokens were saved for this URL.
    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    fn error(&self, what: &str, err: impl std::fmt::Display) -> AuthError {
        AuthError::CredentialStoreError(format!("{what} {}: {err}", self.path.display()))
    }
}

#[async_trait]
impl CredentialStore for FileStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(self.error("reading", err)),
        };
        let mut value: Value = serde_json::from_str(&text).map_err(|e| self.error("parsing", e))?;
        // A file copied from another server's URL is not used.
        if value.get("url").and_then(Value::as_str) != Some(self.url.as_str()) {
            return Ok(None);
        }
        if let Some(sealed) = value.get("sealed").and_then(Value::as_str) {
            let bytes = crate::protect::from_hex(sealed)
                .ok_or_else(|| self.error("parsing", "the sealed tokens are not hex"))?;
            let plain = crate::protect::unseal(&bytes).map_err(|e| self.error("opening", e))?;
            return serde_json::from_slice(&plain)
                .map(Some)
                .map_err(|e| self.error("parsing", e));
        }
        // A file from before sealing: read it, and seal it now.
        let credentials: StoredCredentials = serde_json::from_value(
            value
                .get_mut("credentials")
                .map(Value::take)
                .unwrap_or(Value::Null),
        )
        .map_err(|e| self.error("parsing", e))?;
        if crate::protect::SEALS {
            self.save(credentials.clone()).await?;
        }
        Ok(Some(credentials))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| self.error("creating the folder of", e))?;
        }
        let document = if crate::protect::SEALS {
            let plain = serde_json::to_vec(&credentials).map_err(|e| self.error("writing", e))?;
            let sealed = crate::protect::seal(&plain).map_err(|e| self.error("sealing", e))?;
            json!({ "url": self.url, "sealed": crate::protect::to_hex(&sealed) })
        } else {
            json!({ "url": self.url, "credentials": credentials })
        };
        let text = serde_json::to_string_pretty(&document).map_err(|e| self.error("writing", e))?;
        let temp = self.path.with_extension("json.tmp");
        write_private(&temp, text.as_bytes()).map_err(|e| self.error("writing", e))?;
        std::fs::rename(&temp, &self.path).map_err(|e| self.error("writing", e))
    }

    async fn clear(&self) -> Result<(), AuthError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(self.error("removing", err)),
        }
    }
}

/// Writes a file only its owner can read: mode 0600 on Unix; on Windows the
/// user's profile folder already belongs to the user alone, and the secret
/// part is sealed with DPAPI.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path)?, bytes)
}

/// An HTTP client that sends the stored token and refreshes it, when this
/// URL has tokens; `None` otherwise.
pub(crate) async fn authorized_client(
    url: &str,
    dir: &Path,
) -> Result<Option<AuthClient<reqwest::Client>>, String> {
    let store = FileStore::new(dir, url);
    if !store.exists() {
        return Ok(None);
    }
    let mut manager = AuthorizationManager::new(url)
        .await
        .map_err(|err| format!("OAuth: {err}"))?;
    manager.set_credential_store(store);
    match manager.initialize_from_store().await {
        Ok(true) => Ok(Some(AuthClient::new(reqwest::Client::default(), manager))),
        Ok(false) => Ok(None),
        Err(err) => Err(format!("OAuth: {err}")),
    }
}

/// What `login` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    /// Tokens were saved at this path.
    SignedIn(PathBuf),
    /// The server answered without asking for authorization.
    NotNeeded,
}

/// Signs in to an HTTP server: discovers its authorization server, registers
/// this client, sends the user to `open(url)` and waits on a loopback port
/// for the redirect, then saves the tokens under `dir`.
pub async fn login(
    url: &str,
    dir: &Path,
    open: &(dyn Fn(&str) + Sync),
) -> Result<LoginOutcome, String> {
    // A server that needs authorization answers 401 with a challenge naming
    // its metadata; one that does not is already usable.
    let probe = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(url),
    );
    let challenge = match ().serve(probe).await {
        Ok(service) => {
            let _ = service.cancel().await;
            return Ok(LoginOutcome::NotNeeded);
        }
        Err(err) => match err.auth_challenge() {
            Some(challenge) => challenge.to_string(),
            None => return Err(format!("{url} did not answer: {err}")),
        },
    };

    let listener = tiny_http::Server::http("127.0.0.1:0")
        .map_err(|err| format!("could not open a port for the sign-in redirect: {err}"))?;
    let port = listener
        .server_addr()
        .to_ip()
        .map(|addr| addr.port())
        .ok_or("the redirect listener has no port")?;
    let redirect = format!("http://127.0.0.1:{port}/callback");

    let store = FileStore::new(dir, url);
    let mut manager = AuthorizationManager::new(url)
        .await
        .map_err(|err| format!("OAuth: {err}"))?;
    manager.set_credential_store(store.clone());
    let mut state = OAuthState::Unauthorized(manager);
    state
        .start_authorization(
            AuthorizationRequest::new(&redirect)
                .with_client_name("ramharness")
                .with_challenge(challenge),
        )
        .await
        .map_err(|err| format!("could not start the sign-in: {err}"))?;
    let authorize = state
        .get_authorization_url()
        .await
        .map_err(|err| format!("OAuth: {err}"))?;
    open(&authorize);

    let callback = tokio::task::spawn_blocking(move || wait_for_callback(&listener))
        .await
        .map_err(|err| format!("the redirect listener stopped: {err}"))??;
    state
        .handle_callback_with_issuer(&callback.code, &callback.state, callback.issuer.as_deref())
        .await
        .map_err(|err| format!("the token exchange failed: {err}"))?;
    if !store.exists() {
        return Err("the server sent no token".to_string());
    }
    Ok(LoginOutcome::SignedIn(store.path().to_path_buf()))
}

/// Forgets the tokens of `url`; true when there were some.
pub fn logout(url: &str, dir: &Path) -> std::io::Result<bool> {
    let store = FileStore::new(dir, url);
    match std::fs::remove_file(store.path()) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Callback {
    code: String,
    state: String,
    issuer: Option<String>,
}

/// Reads the redirect's query: the code and state, or the error the
/// authorization server sent instead.
fn parse_callback(target: &str) -> Option<Result<Callback, String>> {
    let parsed = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if parsed.path() != "/callback" {
        return None;
    }
    let get = |key: &str| {
        parsed
            .query_pairs()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    };
    if let Some(error) = get("error") {
        let detail = get("error_description").unwrap_or_default();
        return Some(Err(format!("the sign-in was refused: {error} {detail}")
            .trim()
            .to_string()));
    }
    Some(match (get("code"), get("state")) {
        (Some(code), Some(state)) => Ok(Callback {
            code,
            state,
            issuer: get("iss"),
        }),
        _ => Err("the redirect carried no code".to_string()),
    })
}

fn wait_for_callback(listener: &tiny_http::Server) -> Result<Callback, String> {
    let deadline = std::time::Instant::now() + LOGIN_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err("no sign-in within five minutes".to_string());
        }
        let Ok(Some(request)) = listener.recv_timeout(left) else {
            continue;
        };
        let Some(result) = parse_callback(request.url()) else {
            let _ = request.respond(tiny_http::Response::empty(404));
            continue;
        };
        let page = match &result {
            Ok(_) => "Signed in. You can close this tab and go back to ramharness.",
            Err(_) => "The sign-in did not complete. See ramharness for the reason.",
        };
        let _ = request.respond(tiny_http::Response::from_string(page));
        return result;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_redirect_gives_the_code_or_the_error() {
        assert_eq!(
            parse_callback("/callback?code=abc&state=xyz&iss=https%3A%2F%2Fas.example"),
            Some(Ok(Callback {
                code: "abc".to_string(),
                state: "xyz".to_string(),
                issuer: Some("https://as.example".to_string()),
            }))
        );
        assert!(matches!(
            parse_callback("/callback?error=access_denied&error_description=no"),
            Some(Err(text)) if text.contains("access_denied no")
        ));
        assert!(matches!(parse_callback("/callback?state=x"), Some(Err(_))));
        assert_eq!(parse_callback("/favicon.ico"), None);
    }

    #[tokio::test]
    async fn tokens_are_kept_per_url() {
        let dir = tempfile::tempdir().expect("dir");
        let store = FileStore::new(dir.path(), "https://a.example/mcp");
        assert!(store.load().await.expect("load").is_none());
        store
            .save(StoredCredentials::new(
                "client-1".to_string(),
                None,
                vec![],
                Some(7),
            ))
            .await
            .expect("save");
        let loaded = store.load().await.expect("load").expect("saved");
        assert_eq!(loaded.client_id, "client-1");
        let other = FileStore::new(dir.path(), "https://b.example/mcp");
        assert_ne!(other.path(), store.path());
        assert!(other.load().await.expect("load").is_none());
        // A file moved to another URL's name is not trusted.
        std::fs::copy(store.path(), other.path()).expect("copy");
        assert!(other.load().await.expect("load").is_none());
        assert!(logout("https://a.example/mcp", dir.path()).expect("logout"));
        assert!(!store.exists());
    }
}
