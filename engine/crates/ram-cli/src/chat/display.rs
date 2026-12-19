//! MessageDisplay hooks in `chat`: what the model writes is shown through
//! them, one batch of completed lines at a time, as in Claude Code. A hook's
//! `displayContent` replaces the batch on screen only: the session log and
//! the model keep the original text.
//!
//! `run` (text output) uses the whole-message mode instead, as Claude Code's
//! non-interactive runs do: one batch per message, `index` 0, `final` true.
//!
//! Lines are held until they end (or the message does), so a partial line
//! is not shown while it streams. A message's last batch has `final: true`
//! when it ends without a newline; when it ends with one, the last batch was
//! already sent with `final: false`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use ram_agent::hooks::HookEvent;
use ram_agent::hooks::Hooks;
use serde_json::Value;
use serde_json::json;

/// The session's MessageDisplay hooks and the messages being shown.
pub(crate) struct MessageDisplay {
    hooks: Hooks,
    /// One batch per message, at its end (`run`).
    whole: bool,
    items: Mutex<HashMap<String, Item>>,
}

#[derive(Default)]
struct Item {
    kind: String,
    /// Text not yet ended by a newline.
    pending: String,
    /// The next batch's index.
    index: u64,
    turn_id: String,
}

impl MessageDisplay {
    /// `None` when no MessageDisplay hook is set: events are then shown as
    /// they come.
    pub(crate) fn discover(
        workspace: &Path,
        home: Option<&Path>,
        trusted: bool,
    ) -> Option<Arc<Self>> {
        let (hooks, _) = Hooks::discover(workspace, home, trusted);
        hooks.has(HookEvent::MessageDisplay, None).then(|| {
            Arc::new(Self {
                hooks,
                whole: false,
                items: Mutex::new(HashMap::new()),
            })
        })
    }

    /// For `run`: each message goes through the hooks once, when it ends.
    pub(crate) fn whole_messages(
        workspace: &Path,
        home: Option<&Path>,
        trusted: bool,
    ) -> Option<Arc<Self>> {
        let (hooks, _) = Hooks::discover(workspace, home, trusted);
        hooks.has(HookEvent::MessageDisplay, None).then(|| {
            Arc::new(Self {
                hooks,
                whole: true,
                items: Mutex::new(HashMap::new()),
            })
        })
    }

    #[cfg(test)]
    pub(crate) fn from_hooks(hooks: Hooks) -> Arc<Self> {
        Arc::new(Self {
            hooks,
            whole: false,
            items: Mutex::new(HashMap::new()),
        })
    }

    /// One session event in; the events to show out, in order. The
    /// batches are cut under the lock and run after it is released; the
    /// server sends a turn's events one at a time, so they stay in order.
    pub(crate) async fn event(&self, session_id: &str, event: Value) -> Vec<Value> {
        let kind = event["kind"].as_str().unwrap_or_default().to_string();
        let item_id = event["payload"]["item_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let (batches, pass) = self.cut(&kind, &item_id, &event);
        let mut out = Vec::new();
        for batch in batches {
            let input = json!({
                "session_id": session_id,
                "turn_id": batch.turn_id,
                "message_id": batch.id,
                "index": batch.index,
                "final": batch.last,
                "delta": batch.delta,
            });
            let outcome = self.hooks.run(HookEvent::MessageDisplay, None, input).await;
            let shown = outcome.display.unwrap_or(batch.delta);
            out.push(json!({
                "kind": ram_events::kinds::ITEM_DELTA,
                "payload": {"item_id": batch.id, "delta": shown},
            }));
        }
        if pass {
            out.push(event);
        }
        out
    }

    /// The batches this event completes, and whether the event itself is
    /// shown after them (a message's own deltas are replaced by batches).
    fn cut(&self, kind: &str, item_id: &str, event: &Value) -> (Vec<Batch>, bool) {
        let payload = &event["payload"];
        let mut items = self
            .items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match kind {
            ram_events::kinds::ITEM_STARTED => {
                items.insert(
                    item_id.to_string(),
                    Item {
                        kind: payload["item_type"]
                            .as_str()
                            .unwrap_or("message")
                            .to_string(),
                        turn_id: payload["turn_id"].as_str().unwrap_or_default().to_string(),
                        ..Item::default()
                    },
                );
                (Vec::new(), true)
            }
            ram_events::kinds::ITEM_DELTA => {
                let item = items.entry(item_id.to_string()).or_insert_with(|| Item {
                    kind: "message".to_string(),
                    ..Item::default()
                });
                if item.kind != "message" {
                    return (Vec::new(), true);
                }
                item.pending
                    .push_str(payload["delta"].as_str().unwrap_or_default());
                if self.whole {
                    return (Vec::new(), false);
                }
                let Some(end) = item.pending.rfind('\n') else {
                    return (Vec::new(), false);
                };
                let delta: String = item.pending.drain(..=end).collect();
                (vec![item.batch(item_id, delta, false)], false)
            }
            _ => {
                // Anything else ends what is pending: a completed message
                // with its final batch, others (a tool starting) as they are.
                let completed = kind == ram_events::kinds::ITEM_COMPLETED;
                let mut batches = Vec::new();
                for (id, item) in items.iter_mut() {
                    if item.kind == "message" && !item.pending.is_empty() {
                        let rest = std::mem::take(&mut item.pending);
                        let last = completed && id == item_id;
                        batches.push(item.batch(id, rest, last));
                    }
                }
                if completed {
                    items.remove(item_id);
                }
                (batches, true)
            }
        }
    }
}

/// One batch of a message, ready for the hooks.
struct Batch {
    id: String,
    turn_id: String,
    index: u64,
    last: bool,
    delta: String,
}

impl Item {
    fn batch(&mut self, id: &str, delta: String, last: bool) -> Batch {
        let batch = Batch {
            id: id.to_string(),
            turn_id: self.turn_id.clone(),
            index: self.index,
            last,
            delta,
        };
        self.index += 1;
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, payload: Value) -> Value {
        json!({"kind": kind, "payload": payload})
    }

    #[tokio::test]
    async fn completed_lines_are_shown_through_the_hook() {
        // The hook logs each batch, and hides a batch that holds "secret";
        // others are shown unchanged.
        let script = tempfile::tempdir().expect("tempdir");
        let path = script.path().join("hide.py");
        std::fs::write(
            &path,
            "import json, sys\n\
             d = json.load(sys.stdin)\n\
             open(sys.argv[1], 'a').write(json.dumps([d['index'], d['final'], d['delta']]) + '\\n')\n\
             if 'secret' in d['delta']:\n\
             \x20   print(json.dumps({'hookSpecificOutput': {'hookEventName': 'MessageDisplay', 'displayContent': '[hidden]\\n'}}))\n",
        )
        .expect("script");
        let log = script.path().join("batches.jsonl");
        let python = ["python", "python3"].into_iter().find(|name| {
            std::process::Command::new(name)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        });
        let Some(python) = python else {
            eprintln!("skipped: no python on PATH");
            return;
        };
        let command = format!("{python} \"{}\" \"{}\"", path.display(), log.display());
        let (hooks, notes) = Hooks::from_settings(
            script.path(),
            &json!({"hooks": {"MessageDisplay": [{"hooks": [{"type": "command", "command": command}]}]}}),
        );
        assert!(notes.is_empty(), "{notes:?}");
        let display = MessageDisplay::from_hooks(hooks);
        let mut shown = Vec::new();
        for input in [
            event(
                "item.started",
                json!({"item_id": "m", "item_type": "message", "turn_id": "t"}),
            ),
            event("item.delta", json!({"item_id": "m", "delta": "fine li"})),
            event(
                "item.delta",
                json!({"item_id": "m", "delta": "ne\nthe secret is 7\nlast"}),
            ),
            event("item.completed", json!({"item_id": "m"})),
        ] {
            shown.extend(display.event("s", input).await);
        }
        let deltas: Vec<&str> = shown
            .iter()
            .filter(|e| e["kind"] == "item.delta")
            .filter_map(|e| e["payload"]["delta"].as_str())
            .collect();
        assert_eq!(deltas, vec!["[hidden]\n", "last"]);
        assert_eq!(shown.last().expect("events")["kind"], "item.completed");
        let batches = std::fs::read_to_string(&log).expect("log");
        let batches: Vec<&str> = batches.lines().collect();
        assert_eq!(
            batches,
            vec![
                r#"[0, false, "fine line\nthe secret is 7\n"]"#,
                r#"[1, true, "last"]"#,
            ]
        );
    }
}
