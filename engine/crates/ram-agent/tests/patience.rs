//! What counts as a lost answer: silence before it begins, not a provider that
//! says it is still queueing the request, nor one that holds a tool call back.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ram_agent::model::ChatMessage;
use ram_agent::model::ModelClient;
use ram_agent::model::ModelReply;
use ram_agent::model::ModelRequest;
use ram_agent::model::StreamTarget;
use ram_agent::openai::BROKEN_OFF;
use ram_agent::openai::OpenAiChatClient;
use ram_agent::patience::Patience;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

const HELLO: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
/// The connection closes here, without a word.
const CLOSED: &str = "closed";
const ROLE: &str = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n";

/// Sends `lines`, each after its wait in milliseconds. The first request gets
/// no more than that; a second one is answered at once.
async fn reply_to(
    lines: Vec<(u64, &'static str)>,
) -> (Result<ModelReply, ram_core::CoreError>, usize) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("address: {err}"));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            let lines = if first {
                lines.clone()
            } else {
                vec![(0, HELLO)]
            };
            tokio::spawn(async move {
                let mut buffer = [0; 8192];
                let _ = socket.read(&mut buffer).await;
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                let _ = socket.write_all(head.as_bytes()).await;
                for (wait, line) in lines {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    if line == CLOSED || socket.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                }
                if first {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
        }
    });
    let client = OpenAiChatClient::new("test", format!("http://{address}/v1"), "m", None)
        .with_patience(Patience {
            start: Duration::from_millis(400),
            within: Duration::from_millis(1500),
            queued: Duration::from_millis(2500),
        });
    let (events, _kept) = tokio::sync::mpsc::channel(64);
    let request = ModelRequest {
        messages: vec![ChatMessage::user("hi")],
        tools: Vec::new(),
        sampling: Default::default(),
    };
    let target = StreamTarget {
        events,
        item_id: "a".to_string(),
    };
    let reply = client.complete(request, target, Default::default()).await;
    (reply, asked.load(Ordering::SeqCst))
}

async fn answered(lines: Vec<(u64, &'static str)>) -> (bool, usize) {
    let (reply, asked) = reply_to(lines).await;
    (reply.is_ok_and(|reply| reply.text == "hello"), asked)
}

#[tokio::test]
async fn only_a_lost_answer_is_asked_for_again() {
    let queued = std::iter::repeat_n((150, ": waiting\n\n"), 6)
        .chain([(0, HELLO)])
        .collect();
    let held_back = vec![(0, ROLE), (900, HELLO)];
    let lost = vec![(0, "")];
    let for_ever = std::iter::repeat_n((150, ": waiting\n\n"), 40).collect();
    let cut_off = vec![(0, ROLE), (50, CLOSED)];
    let (queued, held_back, lost, for_ever, cut_off) = tokio::join!(
        answered(queued),
        answered(held_back),
        answered(lost),
        answered(for_ever),
        answered(cut_off)
    );
    assert_eq!(queued, (true, 1), "a queue that says so");
    assert_eq!(held_back, (true, 1), "a tool call held back");
    assert_eq!(lost, (true, 2), "nothing at all");
    assert_eq!(for_ever, (true, 2), "a queue without an end");
    assert_eq!(cut_off, (true, 2), "closed before the answer began");
}

#[tokio::test]
async fn an_answer_that_broke_off_keeps_what_was_said() {
    const HALF: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hel\"}}]}\n\n";
    const WHOLE: &str =
        "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\n";
    for (lines, text, reason) in [
        (vec![(0, HALF), (50, CLOSED)], "hel", BROKEN_OFF),
        (vec![(0, HALF), (0, "data: {\"cho\n\n")], "hel", BROKEN_OFF),
        (vec![(0, HALF)], "hel", BROKEN_OFF),
        // It was finished; only the end mark is missing.
        (vec![(0, WHOLE), (50, CLOSED)], "hello", "stop"),
    ] {
        let (reply, asked) = reply_to(lines).await;
        let reply = reply.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(reply.text, text);
        assert_eq!(reply.finish_reason.as_deref(), Some(reason));
        assert_eq!(asked, 1, "what was shown is not asked for again");
    }
}

/// A provider whose picture service is down: every request with a picture
/// fails, any other is answered.
#[tokio::test]
async fn pictures_a_provider_cannot_take_are_left_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("address: {err}"));
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = vec![0; 65536];
            let mut got = 0;
            // The head and the body may come apart.
            while !String::from_utf8_lossy(&buffer[..got]).contains("\"messages\"") {
                match socket.read(&mut buffer[got..]).await {
                    Ok(more) if more > 0 => got += more,
                    _ => break,
                }
            }
            let body = String::from_utf8_lossy(&buffer[..got]).into_owned();
            let picture = body.contains("image_url");
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((picture, body.contains("left out")));
            let answer = if picture {
                "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 4\r\nconnection: close\r\n\r\ndown".to_string()
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{HELLO}"
                )
            };
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    let client = OpenAiChatClient::new("test", format!("http://{address}/v1"), "m", None);
    for _ in 0..2 {
        let (events, _kept) = tokio::sync::mpsc::channel(64);
        let mut message = ChatMessage::user("look");
        message.images = vec!["data:image/png;base64,AAAA".to_string()];
        let request = ModelRequest {
            messages: vec![message],
            tools: Vec::new(),
            sampling: Default::default(),
        };
        let target = StreamTarget {
            events,
            item_id: "a".to_string(),
        };
        let reply = client.complete(request, target, Default::default()).await;
        assert_eq!(reply.unwrap_or_else(|err| panic!("{err}")).text, "hello");
    }
    let asked = asked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // Two tries with the picture, one without, and the next step knows.
    assert_eq!(
        asked,
        [(true, false), (true, false), (false, true), (false, true)]
    );
}
