//! The session actor's runtime must host providers that use network I/O.
//!
//! `ramharness run --provider nim` used to panic with "A Tokio 1.x context was
//! found, but IO is disabled" because the actor built a current-thread runtime
//! with `enable_time()` only. The provider is polled on that runtime, so every
//! `reqwest` connection failed before the first byte reached NIM. This test
//! uses the same facility directly: binding a `TcpListener` inside a turn is
//! enough to prove the I/O driver is enabled, without a network or a key.

use pretty_assertions::assert_eq;
use ram_core::CoreError;
use ram_core::ProviderFuture;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TokenUsage;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use ram_core::TurnStatus;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct NetworkProvider;

impl TurnProvider for NetworkProvider {
    fn name(&self) -> &str {
        "network"
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        _cancel: CancellationToken,
    ) -> ProviderFuture {
        Box::pin(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|err| CoreError::Provider(format!("bind: {err}")))?;
            let addr = listener
                .local_addr()
                .map_err(|err| CoreError::Provider(format!("local_addr: {err}")))?;
            let item_id = format!("item-{}", request.turn_id);
            events
                .send(TurnEvent::ItemStarted {
                    item_id: item_id.clone(),
                    item_type: "message".to_string(),
                })
                .await
                .map_err(|_| CoreError::Cancelled)?;
            let text = format!("bound {addr}");
            events
                .send(TurnEvent::ItemCompleted {
                    item_id,
                    text: text.clone(),
                })
                .await
                .map_err(|_| CoreError::Cancelled)?;
            Ok(TurnOutcome {
                message: text,
                usage: TokenUsage::default(),
            })
        })
    }
}

#[tokio::test]
async fn a_provider_can_bind_a_socket_on_the_actor_runtime() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config =
        SessionConfig::new(dir.path(), Arc::new(NetworkProvider)).with_session_id("network-test");
    let session = SessionActor::spawn(config).expect("spawn");
    let turn = session.prompt("bind").await.expect("prompt");
    let summary = turn.wait().await.expect("turn summary");
    assert_eq!(summary.status, TurnStatus::Completed);
    assert!(
        summary.message.starts_with("bound 127.0.0.1:"),
        "unexpected reply: {}",
        summary.message
    );
    session.shutdown().await.expect("shutdown");
}
