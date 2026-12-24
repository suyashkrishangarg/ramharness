//! Signing in with ChatGPT and using the plan, against a stand-in for
//! OpenAI's sign-in and API (ADR 0062). Nothing here leaves the computer.

#![allow(clippy::expect_used)] // a failed setup should panic

use std::collections::HashMap;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use pretty_assertions::assert_eq;
use ram_agent::responses::TokenError;
use ram_agent::responses::TokenSource;
use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;
use ram_server::provider::chatgpt::ChatGpt;
use serde_json::Value;
use serde_json::json;

/// Signs the stand-in's identities; used nowhere else.
const KEY: &[u8] = include_bytes!("data/chatgpt-stand-in.der");
const KEY_N: &str = "rgp_-vDYTD8yfM9BvURmrtx_lZ3Z2BY19GPWocVJBj5W-fDJKgN0GK0siC2JFL8AFg0RGtK-557beXz72cCxfFJ9Bvv3wPkhroi57RA0A6TgeCc6K8j1NgDrrs1dABzT7ZPzgcTM3L2MifxBT0Q0h5GZTQShz92Lnzg5sYQLjvR56evG2pzaOu5NDtTkNAF_6CMcp-hw74dVeZV_iIaZgJ39OoJgGMhrk_o5oLttzR7vm4xT6M1g-G1ikyRC-B5witU-RF3C1GmsDZcSDTqcwvZGtCwaOrc34Du80qsAt4ANVuTVOafrb8Ryv2gUoxO-xqjU2HdRyAQgOCEjUAw1DQ";
const ALL: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

/// What the stand-in does and has seen.
#[derive(Default)]
struct World {
    /// Scopes it grants; empty for all.
    grants: String,
    /// Seconds an access token lasts.
    lasts: u64,
    /// The nonce of the sign-in under way.
    nonce: String,
    client: String,
    /// Answers to `/v1/responses`, in order; then a plain "ok".
    answers: Vec<(u16, String)>,
    /// How often a refresh token was used, and an error to give instead.
    refreshes: usize,
    refresh_error: Option<&'static str>,
    /// How many codes it refuses.
    refused_codes: usize,
    current_token: String,
    revoked: Vec<String>,
    /// Bodies sent to `/v1/responses`, with their token.
    asked: Vec<(String, Value)>,
    /// Their `session-id` headers.
    sessions: Vec<String>,
    /// Forms sent to the token address.
    forms: Vec<HashMap<String, String>>,
    /// Sign-in addresses the browser was sent to.
    opened: Vec<HashMap<String, String>>,
}

type Shared = Arc<Mutex<World>>;

fn events(list: &[Value]) -> String {
    list.iter()
        .map(|event| format!("event: x\ndata: {event}\n\n"))
        .collect()
}

fn ok_answer() -> String {
    events(&[
        json!({"type": "response.output_text.delta", "output_index": 0, "delta": "ok"}),
        json!({"type": "response.completed", "response":
            {"usage": {"input_tokens": 3, "output_tokens": 1}}}),
    ])
}

fn identity(issuer: &str, world: &World) -> String {
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some("k1".to_string());
    let claims = json!({
        "iss": issuer, "aud": world.client, "sub": format!("person-of-{}", world.client),
        "email": "someone@example.com", "nonce": world.nonce, "exp": 4_000_000_000u64,
    });
    jsonwebtoken::encode(
        &header,
        &claims,
        &jsonwebtoken::EncodingKey::from_rsa_der(KEY),
    )
    .expect("signed")
}

fn form(body: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect()
}

fn stand_in() -> (String, Shared) {
    let world = Shared::default();
    world.lock().expect("world").lasts = 3600;
    let server = tiny_http::Server::http("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", server.server_addr().to_ip().expect("ip"));
    let (shared, address) = (world.clone(), base.clone());
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let bearer = request
                .headers()
                .iter()
                .find(|header| header.field.equiv("Authorization"))
                .map(|header| header.value.as_str().replace("Bearer ", ""))
                .unwrap_or_default();
            let session = request
                .headers()
                .iter()
                .find(|header| header.field.equiv("session-id"))
                .map(|header| header.value.to_string());
            let mut world = shared.lock().expect("world");
            world.sessions.extend(session);
            let (code, text) = answer(&address, &mut world, request.url(), &body, bearer);
            let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(code));
        }
    });
    (base, world)
}

fn answer(base: &str, world: &mut World, path: &str, body: &str, bearer: String) -> (u16, String) {
    let said = match path {
        "/.well-known/openid-configuration" => json!({
            "issuer": base, "jwks_uri": format!("{base}/jwks"),
            "revocation_endpoint": format!("{base}/revoke"),
        }),
        "/jwks" => json!({"keys": [
            {"kty": "RSA", "alg": "RS256", "use": "sig", "kid": "k1", "n": KEY_N, "e": "AQAB"},
        ]}),
        "/api/accounts/oauth/token" => {
            let form = form(body);
            let renewing = form["grant_type"] == "refresh_token";
            world.forms.push(form);
            if renewing {
                world.refreshes += 1;
                if let Some(error) = world.refresh_error {
                    return (400, json!({"error": error}).to_string());
                }
            }
            if !renewing && world.refused_codes > 0 {
                world.refused_codes -= 1;
                return (400, json!({"error": "invalid_grant"}).to_string());
            }
            world.current_token = format!("access-{}", world.refreshes);
            let mut said = json!({
                "access_token": world.current_token, "token_type": "Bearer",
                "refresh_token": format!("refresh-{}", world.refreshes),
                "expires_in": world.lasts,
                "scope": if world.grants.is_empty() { ALL } else { &world.grants },
            });
            if !renewing {
                said["id_token"] = json!(identity(base, world));
            }
            said
        }
        "/revoke" => {
            world.revoked.push(form(body)["token"].clone());
            return (200, String::new());
        }
        "/v1/responses" => {
            world
                .asked
                .push((bearer, serde_json::from_str(body).expect("json")));
            return if world.answers.is_empty() {
                (200, ok_answer())
            } else {
                world.answers.remove(0)
            };
        }
        _ => return (404, String::new()),
    };
    (200, said.to_string())
}

/// A person who agrees in the browser. `client` is what a new sign-in gets.
fn browser(world: &Shared, client: &'static str) -> impl Fn(&str) + Sync + use<> {
    let world = world.clone();
    move |address: &str| {
        let query = form(address.split_once('?').expect("query").1);
        let mut world = world.lock().expect("world");
        world.nonce = query["nonce"].clone();
        let known = query["client_id"] != "dynamic_agent_client";
        world.client = if known {
            query["client_id"].clone()
        } else {
            client.to_string()
        };
        let back = query["redirect_uri"].clone();
        let mut target = format!("{back}?code=c&state={}", query["state"]);
        if !known {
            target.push_str(&format!("&client_id={client}"));
        }
        world.opened.push(query);
        std::thread::spawn(move || {
            // Somebody else's page tries the port first.
            get(&format!("{back}?code=evil&state=guess&client_id=evil"));
            get(&target);
        });
    }
}

fn get(address: &str) {
    let rest = address.trim_start_matches("http://");
    let (host, path) = rest.split_once('/').expect("path");
    let mut stream = std::net::TcpStream::connect(host).expect("connect");
    write!(
        stream,
        "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .expect("sent");
    let _ = stream.read_to_string(&mut String::new());
}

async fn signed_in(home: &Path, base: &str, world: &Shared) -> ChatGpt {
    let chatgpt = ChatGpt::at(home, base);
    let done = chatgpt
        .login(false, &browser(world, "oaiapp_1"))
        .await
        .expect("signed in");
    assert_eq!(done.email, "someone@example.com");
    assert!(done.plan);
    chatgpt
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_sign_in_registers_and_a_later_one_is_the_same_client() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    let chatgpt = signed_in(home.path(), &base, &world).await;
    assert!(chatgpt.ready());
    let status = chatgpt.status().expect("status");
    assert_eq!(status["accounts"][0]["id"], "oaiapp_1");
    assert!(!status.to_string().contains("access-"), "{status}");

    // Nothing in the file can be read by someone who copies it (Windows).
    let file = home.path().join(".ramharness/secrets/chatgpt.json");
    let text = std::fs::read_to_string(&file).expect("file");
    assert_eq!(text.contains("refresh-0"), !cfg!(windows));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).expect("file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    chatgpt
        .login(false, &browser(&world, "unused"))
        .await
        .expect("again");
    let world = world.lock().expect("world");
    let (first, second) = (&world.opened[0], &world.opened[1]);
    assert_eq!(first["client_id"], "dynamic_agent_client");
    assert_eq!(first["agent_name_hint"], "ramharness");
    assert_eq!(first["scope"], ALL);
    assert_eq!(first["resource"], "https://api.openai.com/v1");
    assert!(first["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert!(first["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert_eq!(second["client_id"], "oaiapp_1");
    assert_eq!(second["ext_agent_host_id"], first["ext_agent_host_id"]);
    assert_eq!(second["login_hint"], "someone@example.com");
    assert!(second.contains_key("id_token_hint"));
    assert!(!second.contains_key("agent_name_hint"));
    assert!(!second.contains_key("prompt"));
    assert_ne!(second["state"], first["state"]);
    // The code was exchanged with the verifier its challenge came from.
    let sent = &world.forms[0];
    assert_eq!(sent["code"], "c");
    assert_eq!(sent["client_id"], "oaiapp_1");
    use base64::Engine;
    use sha2::Digest;
    let digest = sha2::Sha256::digest(sent["code_verifier"].as_bytes());
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    assert_eq!(challenge, first["code_challenge"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_code_is_tried_once_more_with_the_client_it_was_for() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    world.lock().expect("world").refused_codes = 1;
    signed_in(home.path(), &base, &world).await;
    {
        let world = world.lock().expect("world");
        let (first, second) = (&world.opened[0], &world.opened[1]);
        assert_eq!(world.opened.len(), 2);
        assert_eq!(second["client_id"], "oaiapp_1");
        assert!(!second.contains_key("agent_name_hint"));
        for fresh in ["state", "nonce", "code_challenge"] {
            assert_ne!(first[fresh], second[fresh]);
        }
    }

    // Refused again: it stops, says which plans work, and keeps nothing.
    let home = tempfile::tempdir().expect("home");
    world.lock().expect("world").refused_codes = 9;
    let chatgpt = ChatGpt::at(home.path(), &base);
    let err = chatgpt
        .login(false, &browser(&world, "oaiapp_2"))
        .await
        .expect_err("refused");
    assert!(err.contains("Plus and Pro"), "{err}");
    assert!(err.contains("invalid_grant"), "{err}");
    assert_eq!(world.lock().expect("world").opened.len(), 4);
    assert_eq!(chatgpt.status().expect("status")["accounts"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_identity_for_another_sign_in_is_refused() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    let chatgpt = ChatGpt::at(home.path(), &base);
    let honest = browser(&world, "oaiapp_1");
    let replayed = |address: &str| {
        honest(address);
        world.lock().expect("world").nonce = "old".to_string();
    };
    let err = chatgpt.login(false, &replayed).await.expect_err("replay");
    assert!(err.contains("another sign-in"), "{err}");
    assert!(!chatgpt.ready());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_renewed_once_and_a_spent_one_asks_to_sign_in() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    world.lock().expect("world").lasts = 60; // nearly out from the start
    let chatgpt = signed_in(home.path(), &base, &world).await;
    world.lock().expect("world").lasts = 3600;
    let asked = (0..6).map(|_| {
        // Six sessions, as six programs would have it.
        let one = ChatGpt::at(home.path(), &base);
        async move { one.token(None).await }
    });
    for token in futures::future::join_all(asked).await {
        assert_eq!(token.expect("token"), "access-1");
    }
    assert_eq!(world.lock().expect("world").refreshes, 1);

    // A server that is away changes nothing; a spent token signs out.
    world.lock().expect("world").refresh_error = Some("server_error");
    let refused = Some("access-1".to_string());
    assert!(matches!(
        chatgpt.token(refused.clone()).await,
        Err(TokenError::Temporary(_))
    ));
    assert!(chatgpt.ready());
    world.lock().expect("world").refresh_error = Some("refresh_token_reused");
    assert!(matches!(
        chatgpt.token(refused).await,
        Err(TokenError::SignIn(text)) if text.contains("chatgpt login")
    ));
    assert!(!chatgpt.ready());
}

#[tokio::test(flavor = "multi_thread")]
async fn saying_no_to_the_plan_keeps_the_sign_in_and_can_be_changed() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    world.lock().expect("world").grants = "openid profile email".to_string();
    let chatgpt = ChatGpt::at(home.path(), &base);
    let done = chatgpt
        .login(false, &browser(&world, "oaiapp_1"))
        .await
        .expect("signed in");
    assert!(!done.plan);
    assert!(!chatgpt.ready());
    world.lock().expect("world").grants.clear();
    let done = chatgpt
        .login(false, &browser(&world, "unused"))
        .await
        .expect("signed in");
    assert!(done.plan);
    assert_eq!(world.lock().expect("world").opened[1]["prompt"], "consent");
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_kept_apart_and_signing_out_revokes() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    let chatgpt = signed_in(home.path(), &base, &world).await;
    chatgpt
        .login(true, &browser(&world, "oaiapp_2"))
        .await
        .expect("second");
    let active = || {
        let status = chatgpt.status().expect("status");
        let list = status["accounts"].as_array().expect("accounts").clone();
        assert_eq!(list.len(), 2);
        let one = list.iter().find(|a| a["active"] == true).expect("active");
        one["id"].as_str().expect("id").to_string()
    };
    assert_eq!(active(), "oaiapp_2");
    // One email, two workspaces: only the id tells them apart.
    assert!(chatgpt.choose("someone@example.com").await.is_err());
    chatgpt.choose("oaiapp_1").await.expect("changed");
    assert_eq!(active(), "oaiapp_1");
    assert_eq!(chatgpt.logout().await.expect("out"), None);
    assert_eq!(world.lock().expect("world").revoked, ["refresh-0"]);
    assert_eq!(active(), "oaiapp_2");
    assert!(chatgpt.choose("oaiapp_1").await.is_err());
    chatgpt.logout().await.expect("out");
    assert!(!chatgpt.ready());
    assert!(chatgpt.logout().await.is_err());
}

/// Runs `prompts` in one session whose plan is `chatgpt`, and gives its log.
/// Only this test sets the variables, so it holds every session check.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_works_on_the_plan() {
    let (base, world) = stand_in();
    let home = tempfile::tempdir().expect("home");
    let work = tempfile::tempdir().expect("work");
    std::fs::write(work.path().join("note.txt"), "hello from the file").expect("file");
    signed_in(home.path(), &base, &world).await;
    // SAFETY: no other test of this program reads the environment.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", home.path());
        std::env::set_var("RAMHARNESS_CHATGPT_AUTH_URL", &base);
        std::env::set_var("RAMHARNESS_CHATGPT_BASE_URL", format!("{base}/v1"));
    }
    let limit = "subscription_sharing_usage_limit_exceeded";
    world.lock().expect("world").answers = vec![
        // The token was withdrawn: renewed, and asked again.
        (401, json!({"detail": "no"}).to_string()),
        (
            200,
            events(&[
                json!({"type": "response.output_item.done", "output_index": 0, "item":
                    {"type": "reasoning", "summary": [], "encrypted_content": "sealed"}}),
                json!({"type": "response.output_item.done", "output_index": 1, "item":
                    {"type": "function_call", "call_id": "call_1", "name": "read",
                     "arguments": "{\"path\":\"note.txt\"}"}}),
                json!({"type": "response.completed", "response": {}}),
            ]),
        ),
        // It cannot read its thinking: asked again without.
        (
            400,
            json!({"error": {"code": "invalid_encrypted_content"}}).to_string(),
        ),
        (200, ok_answer()),
        // The limit, inside a stream that began well.
        (
            200,
            events(&[json!({"type": "response.failed", "response": {"error": {"code": limit}}})]),
        ),
    ];
    let spec = ProviderSpec::parse("chatgpt", Some("gpt-test")).expect("known");
    assert!(spec.is_configured());
    let config = ServerConfig::new(work.path().join("sessions"), work.path())
        .with_provider(spec)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    let call = |method: &'static str, params| server.handle(method, Some(params), &NullNotifier);
    call("session/start", json!({"session_id": "s"}))
        .await
        .expect("start");
    let turn = call(
        "session/prompt",
        json!({"session_id": "s", "prompt": "read it"}),
    )
    .await
    .expect("prompt");
    assert_eq!(turn["status"], "completed", "{turn}");
    let turn = call(
        "session/prompt",
        json!({"session_id": "s", "prompt": "more"}),
    )
    .await
    .expect("prompt");
    assert_eq!(turn["status"], "failed", "{turn}");
    {
        // Every request of the chat names the same conversation.
        let world = world.lock().expect("world");
        assert_eq!(world.sessions.len(), world.asked.len());
        for ((_, body), session) in world.asked.iter().zip(&world.sessions) {
            assert_eq!(body["prompt_cache_key"], json!(session));
            assert_eq!(session, &world.sessions[0]);
        }
    }
    assert!(
        turn.to_string()
            .contains("https://chatgpt.com/settings/usage"),
        "{turn}"
    );

    let world = world.lock().expect("world");
    let tokens: Vec<&str> = world
        .asked
        .iter()
        .map(|(token, _)| token.as_str())
        .collect();
    assert_eq!(
        tokens,
        ["access-0", "access-1", "access-1", "access-1", "access-1"]
    );
    let kinds = |at: usize| -> Vec<String> {
        let input = world.asked[at].1["input"].as_array().expect("input");
        let kind = |item: &Value| {
            let kind = item["type"].as_str().or(item["role"].as_str());
            kind.unwrap_or_default().to_string()
        };
        input.iter().map(kind).collect()
    };
    assert_eq!(world.asked[0].1["store"], false);
    assert!(world.asked[0].1.get("temperature").is_none());
    let sent = kinds(2);
    assert!(sent.ends_with(&[
        "reasoning".to_string(),
        "function_call".to_string(),
        "function_call_output".to_string(),
    ]));
    assert!(world.asked[2].1.to_string().contains("hello from the file"));
    assert!(!kinds(3).contains(&"reasoning".to_string()));
}
