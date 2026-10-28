//! C2.5 acceptance: the token ledger's reported totals equal the provider's
//! usage exactly, with no rounding or estimation in the billing path.

mod support;

use pretty_assertions::assert_eq;
use ram_context::TokenLedger;
use ram_context::TokenUsage;
use ram_core::SequentialTurnIds;
use ram_core::SessionActor;
use ram_core::SessionConfig;
use ram_core::TurnStatus;
use std::sync::Arc;
use support::FakeProvider;
use support::TurnScript;

#[tokio::test]
async fn the_token_ledger_matches_provider_usage_exactly() {
    let directory = tempfile::tempdir().expect("directory");
    let provider = FakeProvider::new(vec![
        TurnScript::reply("one").with_usage(17, 5),
        TurnScript::reply("two").with_usage(23, 11),
    ]);
    let config = SessionConfig::new(directory.path(), Arc::new(provider))
        .with_session_id("ledger")
        .with_turn_ids(Arc::new(SequentialTurnIds::starting_at(1)));
    let session = SessionActor::spawn(config).expect("spawn");

    let first = session
        .prompt("first")
        .await
        .expect("first prompt")
        .wait()
        .await
        .expect("first turn");
    let second = session
        .prompt("second")
        .await
        .expect("second prompt")
        .wait()
        .await
        .expect("second turn");
    session.shutdown().await.expect("shutdown");

    assert_eq!(first.status, TurnStatus::Completed);
    assert_eq!(second.status, TurnStatus::Completed);

    let mut ledger = TokenLedger::new(8192);
    ledger.record_usage(TokenUsage::new(
        first.usage.input_tokens,
        first.usage.output_tokens,
    ));
    ledger.record_usage(TokenUsage::new(
        second.usage.input_tokens,
        second.usage.output_tokens,
    ));

    assert_eq!(ledger.turns(), 2);
    assert_eq!(ledger.total_input(), 40);
    assert_eq!(ledger.total_output(), 16);
    assert_eq!(
        ledger.total_input(),
        first.usage.input_tokens + second.usage.input_tokens
    );
    assert_eq!(
        ledger.total_output(),
        first.usage.output_tokens + second.usage.output_tokens
    );
    assert_eq!(ledger.last_input(), second.usage.input_tokens);
    assert_eq!(ledger.last_output(), second.usage.output_tokens);
}
