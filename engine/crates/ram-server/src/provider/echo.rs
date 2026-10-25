//! Deterministic offline provider.
//!
//! It echoes the prompt back in small chunks. Tests and examples use it to
//! exercise streaming, NDJSON consumption and resume without a network or a
//! key, and because the output is a pure function of the prompt a resumed
//! session is easy to assert on.

use std::time::Duration;

use ram_core::CoreError;
use ram_core::ProviderFuture;
use ram_core::TokenUsage;
use ram_core::TurnEvent;
use ram_core::TurnEventSender;
use ram_core::TurnOutcome;
use ram_core::TurnProvider;
use ram_core::TurnRequest;
use tokio_util::sync::CancellationToken;

/// Chunk size in characters; small enough that a script sees several deltas.
const CHUNK_CHARS: usize = 8;

/// The offline echo provider.
#[derive(Debug, Clone, Copy, Default)]
pub struct EchoProvider;

impl EchoProvider {
    pub fn new() -> Self {
        Self
    }

    /// The reply this provider produces for one request.
    pub fn reply(prompt: &str) -> String {
        format!("echo: {prompt}")
    }
}

impl TurnProvider for EchoProvider {
    fn name(&self) -> &str {
        "echo"
    }

    fn run_turn(
        &self,
        request: TurnRequest,
        events: TurnEventSender,
        cancel: CancellationToken,
    ) -> ProviderFuture {
        Box::pin(async move {
            let reply = Self::reply(&request.prompt);
            let item_id = "msg-1".to_string();
            send(
                &events,
                &cancel,
                TurnEvent::ItemStarted {
                    item_id: item_id.clone(),
                    item_type: "message".to_string(),
                },
            )
            .await?;

            let characters: Vec<char> = reply.chars().collect();
            for chunk in characters.chunks(CHUNK_CHARS) {
                // A cancellation check between chunks keeps the provider
                // cooperative without an extra timer.
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                send(
                    &events,
                    &cancel,
                    TurnEvent::ItemDelta {
                        item_id: item_id.clone(),
                        delta: chunk.iter().collect(),
                    },
                )
                .await?;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }

            send(
                &events,
                &cancel,
                TurnEvent::ItemCompleted {
                    item_id,
                    text: reply.clone(),
                },
            )
            .await?;

            Ok(TurnOutcome {
                usage: TokenUsage {
                    input_tokens: token_count(&request.prompt),
                    output_tokens: token_count(&reply),
                },
                message: reply,
            })
        })
    }
}

async fn send(
    events: &TurnEventSender,
    cancel: &CancellationToken,
    event: TurnEvent,
) -> Result<(), CoreError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        sent = events.send(event) => sent.map_err(|_| CoreError::Provider("turn event channel closed".to_string())),
    }
}

fn token_count(text: &str) -> u64 {
    u64::try_from(text.split_whitespace().count()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_reply_is_a_pure_function_of_the_prompt() {
        assert_eq!(EchoProvider::reply("hello"), "echo: hello");
        assert_eq!(EchoProvider::reply("hello"), EchoProvider::reply("hello"));
    }

    #[test]
    fn token_counts_are_word_counts() {
        assert_eq!(token_count("one two three"), 3);
        assert_eq!(token_count(""), 0);
    }
}
