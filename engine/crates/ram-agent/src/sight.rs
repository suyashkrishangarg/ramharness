//! Whether a model takes pictures, asked once (ADR 0092).
//!
//! A name rarely says so, and a provider's list often does not either. A model nobody knows about
//! gets one small picture and a question that only somebody who sees it can answer. The answer is
//! kept for this `provider:model`. An endpoint that cannot be reached leaves it open.

use crate::model::ChatMessage;
use crate::model::ModelClient;
use crate::model::ModelRequest;
use crate::model::StreamTarget;
use base64::Engine as _;
use ram_core::CoreError;
use serde_json::Map;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The file in the user's folder that keeps the answers.
pub const FILE_NAME: &str = "models-that-see.json";

const PATIENCE: Duration = Duration::from_secs(20);

const QUESTION: &str = "Which colour fills the left half of this picture, and which the right half? \
                        Answer with two words.";

/// Green on the left, yellow on the right: not what somebody who sees nothing says first.
fn picture() -> Option<String> {
    let halves = image::RgbImage::from_fn(64, 64, |x, _| {
        image::Rgb(if x < 32 { [0, 160, 0] } else { [255, 230, 0] })
    });
    let mut png = std::io::Cursor::new(Vec::new());
    halves.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    Some(format!("data:image/png;base64,{data}"))
}

fn saw_it(reply: &str) -> bool {
    let reply = reply.to_lowercase();
    matches!((reply.rfind("green"), reply.rfind("yellow")), (Some(left), Some(right)) if left < right)
}

/// Whether an error is about the request, not about the connection, the load or the key.
fn refused(error: &str) -> bool {
    ["400", "415", "422"].iter().any(|code| {
        error
            .split(|c: char| !c.is_ascii_digit())
            .any(|number| number == *code)
    })
}

fn kept(store: &Path) -> Map<String, Value> {
    std::fs::read_to_string(store)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// What is known about the model, or what it shows when asked. `None` when it could not be asked.
pub async fn sees(
    store: &Path,
    client: &dyn ModelClient,
    cancel: &CancellationToken,
) -> Option<bool> {
    let model = crate::route::label(client);
    if let Some(known) = kept(store).get(&model).and_then(Value::as_bool) {
        return Some(known);
    }
    let mut question = ChatMessage::user(QUESTION);
    question.images = vec![picture()?];
    let request = ModelRequest {
        messages: vec![question],
        tools: Vec::new(),
        sampling: crate::sampling::Sampling::default(),
    };
    // Nobody reads along, but somebody has to take what is streamed.
    let (events, mut streamed) = tokio::sync::mpsc::channel(64);
    let drain = tokio::spawn(async move { while streamed.recv().await.is_some() {} });
    let stop = cancel.child_token();
    let call = client.complete(
        request,
        StreamTarget {
            events,
            item_id: "sight".to_string(),
        },
        stop.clone(),
    );
    let answer = tokio::time::timeout(PATIENCE, call).await;
    stop.cancel();
    drain.abort();
    let sees = match answer {
        Ok(Ok(reply)) => saw_it(&reply.text),
        Ok(Err(CoreError::Provider(error))) if refused(&error) => false,
        _ => return None,
    };
    let mut all = kept(store);
    all.insert(model, Value::Bool(sees));
    if let Some(folder) = store.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Err(err) = std::fs::write(store, format!("{:#}\n", Value::Object(all))) {
        ram_events::notice!("{} not written: {err}", store.display());
    }
    Some(sees)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelFuture;
    use crate::model::ModelReply;
    use pretty_assertions::assert_eq;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    struct Says(Result<&'static str, &'static str>, AtomicUsize);

    impl ModelClient for Says {
        fn name(&self) -> &str {
            "somewhere"
        }
        fn model(&self) -> &str {
            "unknown-1"
        }
        fn complete(
            &self,
            request: ModelRequest,
            _: StreamTarget,
            _: CancellationToken,
        ) -> ModelFuture {
            assert_eq!(request.messages[0].images.len(), 1);
            self.1.fetch_add(1, Ordering::SeqCst);
            let said = self.0;
            Box::pin(async move {
                said.map(|text| ModelReply {
                    text: text.to_string(),
                    ..ModelReply::default()
                })
                .map_err(|err| CoreError::Provider(err.to_string()))
            })
        }
    }

    #[tokio::test]
    async fn a_model_is_asked_once_and_only_a_clear_answer_is_kept() {
        let cancel = CancellationToken::new();
        for (said, sees, calls) in [
            (Ok("Green, yellow."), Some(true), 1),
            (Ok("Red, blue."), Some(false), 1),
            (Ok("I cannot see pictures."), Some(false), 1),
            (Err("HTTP 400: only text is supported"), Some(false), 1),
            (Err("HTTP 429: slow down"), None, 2),
            (Err("HTTP 401: wrong key"), None, 2),
        ] {
            let dir = tempfile::tempdir().expect("dir");
            let store = dir.path().join("new").join(FILE_NAME);
            let client = Says(said, AtomicUsize::new(0));
            assert_eq!(
                super::sees(&store, &client, &cancel).await,
                sees,
                "{said:?}"
            );
            assert_eq!(
                super::sees(&store, &client, &cancel).await,
                sees,
                "{said:?}"
            );
            assert_eq!(client.1.load(Ordering::SeqCst), calls, "{said:?}");
        }
    }
}
