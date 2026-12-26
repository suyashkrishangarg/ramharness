//! `session/title`: a short name for a chat, asked of a model.

use std::sync::Arc;
use std::time::Duration;

use ram_agent::ChatMessage;
use ram_agent::ModelClient;
use ram_agent::ModelRequest;
use ram_agent::model::StreamTarget;
use ram_agent::sampling::Sampling;
use ram_core::TurnMessage;
use ram_core::TurnRole;
use tokio_util::sync::CancellationToken;

/// Characters of each side of the conversation the model is shown.
const SHOWN: usize = 1200;
/// Longest name kept, in characters.
const LONGEST: usize = 60;
/// Nobody waits for a name; a slow model is given up on.
const PATIENCE: Duration = Duration::from_secs(60);

const INSTRUCTIONS: &str = "Name this chat for a list of chats. Reply with the name only: 2 to 6 words that say what it is about, in the language of the user's message, in sentence case, with no quotes and no full stop at the end.";

/// Asks `client` for a name for a chat that starts with `messages`. `None`
/// when the model gives nothing usable.
pub(crate) async fn name(client: Arc<dyn ModelClient>, messages: &[TurnMessage]) -> Option<String> {
    let said = |role: TurnRole| {
        messages
            .iter()
            .find(|message| {
                message.role == role && !message.note && !message.text.trim().is_empty()
            })
            .map(|message| message.text.chars().take(SHOWN).collect::<String>())
    };
    let mut chat = format!("The user wrote:\n{}", said(TurnRole::User)?);
    if let Some(reply) = said(TurnRole::Assistant) {
        chat.push_str(&format!("\n\nThe reply begins:\n{reply}"));
    }
    let quick = serde_json::json!({"effort": "off"});
    let sampling = quick
        .as_object()
        .and_then(|settings| Sampling::parse(settings).ok())
        .unwrap_or_default();
    let (events, mut unread) = tokio::sync::mpsc::channel(16);
    tokio::spawn(async move { while unread.recv().await.is_some() {} });
    let cancel = CancellationToken::new();
    let call = client.complete(
        ModelRequest {
            messages: vec![ChatMessage::system(INSTRUCTIONS), ChatMessage::user(chat)],
            tools: Vec::new(),
            sampling,
        },
        StreamTarget {
            events,
            item_id: "title".to_string(),
        },
        cancel.clone(),
    );
    match tokio::time::timeout(PATIENCE, call).await {
        Ok(reply) => clean(&reply.ok()?.text),
        Err(_) => {
            cancel.cancel();
            None
        }
    }
}

/// The name in a model's reply, without what models put around one.
fn clean(reply: &str) -> Option<String> {
    let line = reply.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .trim_start_matches(['#', '*', ' '])
        .trim_start_matches("Title:")
        .trim_matches(|c: char| c.is_whitespace() || "\"'`*“”‘’".contains(c))
        .trim_end_matches('.');
    // Some models say it twice in one breath.
    let line = match line.split_at_checked(line.len() / 2) {
        Some((once, again)) if !once.is_empty() && once == again => once,
        _ => line,
    };
    let length = line.chars().count();
    (1..=LONGEST).contains(&length).then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_name_is_taken_out_of_its_wrapping() {
        let name = |text: &str| clean(text);
        assert_eq!(
            name("\n**Fix the login page.**\n").as_deref(),
            Some("Fix the login page")
        );
        assert_eq!(
            name("Title: \"Prix des billets\"").as_deref(),
            Some("Prix des billets")
        );
        assert_eq!(
            name("Order a bookOrder a book").as_deref(),
            Some("Order a book")
        );
        assert_eq!(name(""), None);
        assert_eq!(name(&"word ".repeat(30)), None);
    }
}
