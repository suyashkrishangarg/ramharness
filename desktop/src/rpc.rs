//! Lightweight newline-delimited JSON-RPC 2.0 client over `ramharness serve --stdio`.
//!
//! Uses only `std::process` and `std::thread` so the GUI stays tiny and responsive
//! without pulling an async runtime into the desktop process.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::sync::mpsc::channel;
use std::thread;

use serde_json::Value;
use serde_json::json;

#[derive(Debug, Clone)]
pub enum BackendMsg {
    Ready {
        session_id: String,
        model: String,
        mode: String,
    },
    Sessions(Vec<SessionSummary>),
    Event(Value),
    TurnDone {
        error: Option<String>,
    },
    Approval {
        id: String,
        tool: String,
        summary: String,
        reason: String,
    },
    Question {
        id: String,
        questions: Vec<Value>,
    },
    Notice(String),
    Error(String),
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_id: String,
    pub updated_at: String,
    pub event_count: u64,
}

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub exe: String,
    pub workspace: String,
    pub provider: String,
    pub model: String,
    pub permission_mode: String,
    pub plan: bool,
    pub allow_network: bool,
}

pub struct BackendClient {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: AtomicU64,
    pub rx: Receiver<BackendMsg>,
}

impl BackendClient {
    pub fn spawn(config: &LaunchConfig, repaint: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let mut cmd = Command::new(&config.exe);
        cmd.arg("serve")
            .arg("--stdio")
            .arg("--workspace")
            .arg(&config.workspace);
        if !config.provider.trim().is_empty() {
            cmd.arg("--provider").arg(config.provider.trim());
        }
        if !config.model.trim().is_empty() {
            cmd.arg("--model").arg(config.model.trim());
        }
        if !config.permission_mode.trim().is_empty() {
            cmd.arg("--permission-mode")
                .arg(config.permission_mode.trim());
        }
        if config.plan {
            cmd.arg("--plan");
        }
        if config.allow_network {
            cmd.arg("--allow-network");
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|err| {
            format!(
                "Could not start `{}`: {err}. Make sure ramharness is built or on PATH.",
                config.exe
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open backend stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to open backend stdout".to_string())?;

        let (tx, rx) = channel::<BackendMsg>();
        let repaint = Arc::new(repaint);
        let reader_tx = tx.clone();
        let reader_repaint = repaint.clone();
        thread::spawn(move || read_loop(stdout, reader_tx, reader_repaint));

        let client = Self {
            child,
            stdin: Arc::new(Mutex::new(stdin)),
            next_id: AtomicU64::new(1),
            rx,
        };
        client.send_request("initialize", json!({}))?;
        client.send_request("session/start", json!({}))?;
        client.send_request("session/list", json!({}))?;
        Ok(client)
    }

    pub fn send_request(&self, method: &str, params: Value) -> Result<u64, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut line = serde_json::to_string(&frame).map_err(|err| err.to_string())?;
        line.push('\n');
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| "backend stdin lock poisoned".to_string())?;
        guard
            .write_all(line.as_bytes())
            .and_then(|()| guard.flush())
            .map_err(|err| format!("Failed writing to ramharness: {err}"))?;
        Ok(id)
    }

    pub fn prompt(&self, session_id: &str, text: &str) -> Result<u64, String> {
        self.send_request(
            "session/prompt",
            json!({ "session_id": session_id, "prompt": text }),
        )
    }

    pub fn steer(&self, session_id: &str, message: &str) -> Result<u64, String> {
        self.send_request(
            "session/steer",
            json!({ "session_id": session_id, "message": message }),
        )
    }

    pub fn cancel(&self, session_id: &str) -> Result<u64, String> {
        self.send_request("session/cancel", json!({ "session_id": session_id }))
    }

    pub fn set_mode(&self, session_id: &str, permission_mode: &str, plan: bool) -> Result<u64, String> {
        self.send_request(
            "session/mode",
            json!({ "session_id": session_id, "permission_mode": permission_mode, "plan": plan }),
        )
    }

    pub fn switch_model(&self, session_id: &str, model: &str) -> Result<u64, String> {
        self.send_request(
            "session/model",
            json!({ "session_id": session_id, "model": model, "confirm": true }),
        )
    }

    pub fn resolve_approval(&self, approval_id: &str, allow: bool) -> Result<u64, String> {
        self.send_request(
            "approval/resolve",
            json!({ "approval_id": approval_id, "decision": if allow { "allow" } else { "deny" } }),
        )
    }

    pub fn answer_question(&self, approval_id: &str, answers: Value) -> Result<u64, String> {
        self.send_request(
            "approval/resolve",
            json!({
                "approval_id": approval_id,
                "decision": "allow",
                "edited_arguments": answers,
            }),
        )
    }

    pub fn resume_session(&self, session_id: &str) -> Result<u64, String> {
        self.send_request("session/resume", json!({ "session_id": session_id }))
    }

    pub fn list_sessions(&self) -> Result<u64, String> {
        self.send_request("session/list", json!({}))
    }
}

impl Drop for BackendClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_loop<R: std::io::Read>(
    stdout: R,
    tx: Sender<BackendMsg>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(method) = value["method"].as_str() {
            let params = &value["params"];
            match method {
                "event" => {
                    let _ = tx.send(BackendMsg::Event(params["event"].clone()));
                }
                "approval/request" => {
                    let _ = tx.send(BackendMsg::Approval {
                        id: params["approval_id"].as_str().unwrap_or_default().to_string(),
                        tool: params["tool"].as_str().unwrap_or("tool").to_string(),
                        summary: params["summary"].as_str().unwrap_or_default().to_string(),
                        reason: params["reason"].as_str().unwrap_or_default().to_string(),
                    });
                }
                "ask/question" => {
                    let list = params["questions"].as_array().cloned().unwrap_or_default();
                    let _ = tx.send(BackendMsg::Question {
                        id: params["approval_id"].as_str().unwrap_or_default().to_string(),
                        questions: list,
                    });
                }
                _ => {}
            }
            repaint();
            continue;
        }

        if let Some(error) = value.get("error").filter(|v| !v.is_null()) {
            let msg = error["message"]
                .as_str()
                .unwrap_or("request failed")
                .to_string();
            let _ = tx.send(BackendMsg::Error(msg));
            let _ = tx.send(BackendMsg::TurnDone {
                error: Some("request failed".to_string()),
            });
            repaint();
            continue;
        }

        if let Some(result) = value.get("result") {
            if let Some(session_id) = result["session_id"].as_str() {
                if result.get("outcome").is_some() || result.get("message").is_some() {
                    let err = result["error"].as_str().map(str::to_string);
                    let _ = tx.send(BackendMsg::TurnDone { error: err });
                } else {
                    let _ = tx.send(BackendMsg::Ready {
                        session_id: session_id.to_string(),
                        model: result["model"].as_str().unwrap_or_default().to_string(),
                        mode: result["permission_mode"]
                            .as_str()
                            .unwrap_or("workspace-write")
                            .to_string(),
                    });
                }
            } else if let Some(list) = result["sessions"].as_array() {
                let sessions = list
                    .iter()
                    .filter_map(|s| {
                        Some(SessionSummary {
                            session_id: s["session_id"].as_str()?.to_string(),
                            updated_at: s["status"].as_str().unwrap_or_default().to_string(),
                            event_count: s["event_count"].as_u64().unwrap_or(0),
                        })
                    })
                    .collect();
                let _ = tx.send(BackendMsg::Sessions(sessions));
            } else if let Some(model) = result["model"].as_str() {
                let _ = tx.send(BackendMsg::Notice(format!("Switched model to {model}")));
            }
            repaint();
        }
    }
    let _ = tx.send(BackendMsg::Disconnected);
    repaint();
}

/// Finds the default `ramharness` executable path (sibling/target build or PATH).
pub fn default_exe() -> String {
    let candidates = [
        "ramharness.exe",
        "../engine/target/release/ramharness.exe",
        "../engine/target/debug/ramharness.exe",
        "engine/target/release/ramharness.exe",
        "engine/target/debug/ramharness.exe",
    ];
    for candidate in candidates {
        if Path::new(candidate).is_file() {
            return candidate.to_string();
        }
    }
    "ramharness".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn live_session_round_trips_echo_prompt_over_stdio() {
        let exe = Path::new("../engine/target/debug/ramharness.exe");
        if !exe.is_file() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let config = LaunchConfig {
            exe: exe.display().to_string(),
            workspace: temp.path().display().to_string(),
            provider: "echo".to_string(),
            model: String::new(),
            permission_mode: "workspace-write".to_string(),
            plan: false,
            allow_network: false,
        };
        let client = BackendClient::spawn(&config, || {}).expect("spawn backend");
        let mut session_id = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline && session_id.is_none() {
            if let Ok(BackendMsg::Ready { session_id: sid, .. }) =
                client.rx.recv_timeout(Duration::from_millis(200))
            {
                session_id = Some(sid);
            }
        }
        let sid = session_id.expect("session ready");
        client.prompt(&sid, "hello desktop").expect("send prompt");
        let mut got_done = false;
        let mut saw_event = false;
        while std::time::Instant::now() < deadline && !got_done {
            match client.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(BackendMsg::Event(_)) => saw_event = true,
                Ok(BackendMsg::TurnDone { error }) => {
                    assert!(error.is_none(), "unexpected error: {error:?}");
                    got_done = true;
                }
                _ => {}
            }
        }
        assert!(saw_event, "expected at least one streamed session event");
        assert!(got_done, "expected turn completion");
    }
}
