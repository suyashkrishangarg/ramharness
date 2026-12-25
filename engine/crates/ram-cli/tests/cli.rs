//! End-to-end tests for the `ramharness` binary.
//!
//! They run the real executable, so the contract they check is the one a script
//! sees: NDJSON on stdout, stable exit codes, and a JSON-RPC control plane on
//! stdio and on a Unix domain socket. The provider is always `echo`, so no test
//! needs a network or a key.

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::process::Child;
use std::process::ChildStdin;
use std::process::ChildStdout;
use std::process::Stdio;
use std::time::Duration;

fn ramharness() -> Command {
    assert_cmd::cargo::cargo_bin_cmd!("ramharness")
}

/// Parses every non-empty stdout line as one JSON object.
fn json_lines(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match serde_json::from_str(line) {
            Ok(value) => value,
            Err(err) => panic!("stdout line is not JSON: {err}\nline: {line}"),
        })
        .collect()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn run_json_emits_session_events_and_a_result() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args([
            "run",
            "hello",
            "--json",
            "--provider",
            "echo",
            "--session-id",
            "demo",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let lines = json_lines(&stdout(&output));
    assert_eq!(lines[0]["type"], "session");
    assert_eq!(lines[0]["session_id"], "demo");
    assert_eq!(lines[0]["resumed"], false);
    assert_eq!(lines[0]["provider"], "echo");

    let events: Vec<&Value> = lines
        .iter()
        .filter(|line| line["type"] == "event")
        .collect();
    assert!(events.len() >= 4, "expected a stream, got {events:?}");
    let kinds: Vec<&str> = events
        .iter()
        .filter_map(|line| line["event"]["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"turn.started"));
    assert!(kinds.contains(&"item.delta"));
    assert!(kinds.contains(&"item.completed"));
    assert_eq!(kinds.last().copied(), Some("turn.completed"));

    let result = lines.last().expect("result line");
    assert_eq!(result["type"], "result");
    assert_eq!(result["status"], "completed");
    assert_eq!(result["message"], "echo: hello");
}

#[test]
fn tool_flags_take_one_value_and_refuse_bad_entries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args([
            "run",
            "--allowed-tools",
            "Read,Bash(git log:*)",
            "--disallowed-tools",
            "apply_patch",
            "--max-steps",
            "5",
            "hello there",
            "--provider",
            "echo",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("hello there"),
        "{}",
        stdout(&output)
    );

    let bad = ramharness()
        .args([
            "run",
            "--allowed-tools",
            "Bash(ls",
            "hi",
            "--provider",
            "echo",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert!(!bad.status.success());
    assert!(stderr(&bad).contains("missing `)`"), "{}", stderr(&bad));
}

#[test]
fn run_without_json_prints_only_the_reply() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args(["run", "plain", "--provider", "echo"])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "echo: plain");
}

#[test]
fn resume_continues_the_same_durable_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let first = ramharness()
        .args([
            "run",
            "first",
            "--provider",
            "echo",
            "--json",
            "--session-id",
            "resumed",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("first run");
    assert!(first.status.success(), "stderr: {}", stderr(&first));
    let first_lines = json_lines(&stdout(&first));
    let first_last_seq = first_lines
        .iter()
        .filter_map(|line| line["event"]["seq"].as_u64())
        .max()
        .expect("a durable event");

    let second = ramharness()
        .args([
            "run",
            "second",
            "--provider",
            "echo",
            "--json",
            "--session-id",
            "resumed",
            "--resume",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("second run");
    assert!(second.status.success(), "stderr: {}", stderr(&second));
    let second_lines = json_lines(&stdout(&second));

    let session = &second_lines[0];
    assert_eq!(session["type"], "session");
    assert_eq!(session["resumed"], true);
    assert_eq!(session["turns"], 1);
    assert_eq!(session["messages"], 2);
    assert_eq!(session["recovery"]["unclean"], false);
    assert_eq!(session["notice"], Value::Null);

    let resumed_seq = second_lines
        .iter()
        .filter_map(|line| line["event"]["seq"].as_u64())
        .min()
        .expect("a resumed event");
    assert!(
        resumed_seq > first_last_seq,
        "resume reused a sequence number: {resumed_seq} <= {first_last_seq}"
    );
    assert_eq!(
        second_lines.last().expect("result")["message"],
        "echo: second"
    );
}

#[test]
fn log_and_resume_expose_crash_recovery() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut log, _) =
        ram_events::segment::SessionLog::open(temp.path(), "crashed", "agent").expect("open log");
    log.append(
        ram_events::kinds::SESSION_STARTED,
        json!({"agent_id": "agent"}),
    )
    .expect("session started");
    log.append(
        ram_events::kinds::TURN_STARTED,
        json!({"turn_id": "t1", "turn_index": 1, "prompt": "half done"}),
    )
    .expect("turn started");
    log.append(
        ram_events::kinds::TOOL_STARTED,
        json!({"call_id": "c1", "tool": "bash"}),
    )
    .expect("tool started");
    log.sync().expect("sync");
    drop(log);

    let logged = ramharness()
        .args(["log", "crashed", "--json"])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("log");
    assert!(logged.status.success(), "stderr: {}", stderr(&logged));
    let value: Value = serde_json::from_str(stdout(&logged).trim()).expect("one JSON object");
    assert_eq!(value["unclean"], true);
    assert_eq!(value["interrupted_turns"].as_array().map(Vec::len), Some(1));
    assert_eq!(value["interrupted_tools"].as_array().map(Vec::len), Some(1));

    let resumed = ramharness()
        .args([
            "run",
            "continue",
            "--provider",
            "echo",
            "--resume",
            "--session-id",
            "crashed",
            "--json",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("resume run");
    assert!(resumed.status.success(), "stderr: {}", stderr(&resumed));
    let lines = json_lines(&stdout(&resumed));
    let session = &lines[0];
    assert_eq!(session["type"], "session");
    assert_eq!(session["resumed"], true);
    assert_eq!(session["recovery"]["unclean"], true);
    assert_eq!(
        session["recovery"]["interrupted_turns"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert!(
        session["notice"]
            .as_str()
            .expect("notice")
            .contains("nothing was re-run")
    );
    assert_eq!(lines.last().expect("result")["message"], "echo: continue");
}

#[test]
fn resuming_an_unknown_session_exits_with_the_session_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args([
            "run",
            "hi",
            "--provider",
            "echo",
            "--resume",
            "--session-id",
            "absent",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(5), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("absent"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn an_unknown_provider_exits_with_the_provider_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args(["run", "hi", "--provider", "openai"])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(6), "stderr: {}", stderr(&output));
}

#[test]
fn version_json_names_the_protocol() {
    let output = ramharness()
        .args(["version", "--json"])
        .output()
        .expect("version");
    assert!(output.status.success());
    let value: Value = serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["name"], "ramharness");
    assert_eq!(value["protocol"], "ramharness");
    assert_eq!(value["schema_version"]["major"], 1);
    assert_eq!(value["server"]["name"], "ramharness");
}

#[test]
fn doctor_json_reports_paths_provider_and_shells() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .args(["doctor", "--json", "--provider", "echo"])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("doctor");
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let value: Value = serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["engine"]["protocol"], "ramharness");
    assert_eq!(value["provider"]["name"], "echo");
    assert_eq!(value["provider"]["configured"], true);
    assert_eq!(value["paths"]["root_writable"], true);
    assert!(value["sandbox"]["backends"].is_array());
    assert!(value["shells"].is_array());
}

#[test]
fn sessions_lists_what_run_recorded() {
    let temp = tempfile::tempdir().expect("tempdir");
    let run = ramharness()
        .args([
            "run",
            "listed",
            "--provider",
            "echo",
            "--session-id",
            "listed",
            "--json",
        ])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("run");
    assert!(run.status.success(), "stderr: {}", stderr(&run));

    let output = ramharness()
        .args(["sessions", "--json"])
        .arg("--root")
        .arg(temp.path())
        .output()
        .expect("sessions");
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let rows: Value = serde_json::from_str(stdout(&output).trim()).expect("one JSON array");
    let rows = rows.as_array().expect("an array");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["session_id"], "listed");
    assert_eq!(rows[0]["status"], "closed");
}

/// One `ramharness serve --stdio` child, addressed line by line.
struct StdioServer {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: std::io::Lines<BufReader<ChildStdout>>,
}

impl StdioServer {
    fn start(root: &Path) -> Self {
        Self::start_with(root, &[])
    }

    fn start_with(root: &Path, extra: &[&std::ffi::OsStr]) -> Self {
        let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin!("ramharness"))
            .args(["serve", "--stdio", "--provider", "echo"])
            .args(extra)
            .arg("--root")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|err| panic!("spawn ramharness serve: {err}"));
        let stdin = child.stdin.take();
        let stdout = match child.stdout.take() {
            Some(stdout) => BufReader::new(stdout).lines(),
            None => panic!("serve child has no stdout"),
        };
        Self {
            child,
            stdin,
            stdout,
        }
    }

    /// Sends one request and reads until its response arrives, returning the
    /// response and every notification that preceded it.
    fn call(&mut self, id: u64, method: &str, params: Option<Value>) -> (Value, Vec<Value>) {
        let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if let Some(params) = params {
            request["params"] = params;
        }
        let stdin = match self.stdin.as_mut() {
            Some(stdin) => stdin,
            None => panic!("serve stdin is closed"),
        };
        writeln!(stdin, "{request}").unwrap_or_else(|err| panic!("write request: {err}"));
        stdin
            .flush()
            .unwrap_or_else(|err| panic!("flush request: {err}"));

        let mut notifications = Vec::new();
        loop {
            let line = match self.stdout.next() {
                Some(Ok(line)) => line,
                Some(Err(err)) => panic!("read response: {err}"),
                None => panic!("serve exited before answering {method}"),
            };
            if line.trim().is_empty() {
                continue;
            }
            let value: Value = match serde_json::from_str(&line) {
                Ok(value) => value,
                Err(err) => panic!("serve wrote a non-JSON line: {err}\nline: {line}"),
            };
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return (value, notifications);
            }
            notifications.push(value);
        }
    }

    /// Closes stdin and waits for a clean exit.
    fn finish(mut self) -> i32 {
        drop(self.stdin.take());
        match self.child.wait() {
            Ok(status) => status.code().unwrap_or(-1),
            Err(err) => panic!("wait for serve: {err}"),
        }
    }
}

impl Drop for StdioServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serve_stdio_answers_json_rpc_and_streams_prompt_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut server = StdioServer::start(temp.path());

    let (init, _) = server.call(1, "initialize", None);
    assert_eq!(init["result"]["protocol"], "ramharness");
    assert_eq!(init["result"]["capabilities"]["event_streaming"], true);

    let (start, _) = server.call(2, "session/start", Some(json!({"session_id": "stdio"})));
    assert_eq!(start["result"]["session_id"], "stdio");

    let (prompt, notifications) = server.call(
        3,
        "session/prompt",
        Some(json!({"session_id": "stdio", "prompt": "hi"})),
    );
    assert_eq!(prompt["result"]["status"], "completed");
    assert_eq!(prompt["result"]["message"], "echo: hi");
    assert!(!notifications.is_empty(), "prompt must stream events");
    assert!(
        notifications.iter().all(|value| value["method"] == "event"),
        "unexpected notification: {notifications:?}"
    );
    let last_kind = notifications
        .last()
        .and_then(|value| value["params"]["event"]["kind"].as_str());
    assert_eq!(last_kind, Some("turn.completed"));

    let (end, _) = server.call(4, "session/end", Some(json!({"session_id": "stdio"})));
    assert_eq!(end["result"]["ended"], true);

    let (after, _) = server.call(
        5,
        "session/prompt",
        Some(json!({"session_id": "stdio", "prompt": "again"})),
    );
    assert_eq!(after["error"]["code"], -32004);
    assert_eq!(after["error"]["data"]["kind"], "session_not_found");

    assert_eq!(server.finish(), 0);
}

/// The prompt a workspace command expands to, after `serve` runs it.
fn expanded_workspace_command(trust: bool) -> String {
    let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("tempdir: {err}"));
    let workspace = temp.path().join("ws");
    let commands = workspace.join(".ramharness").join("commands");
    std::fs::create_dir_all(&commands).unwrap_or_else(|err| panic!("commands dir: {err}"));
    std::fs::write(commands.join("probe.md"), "Status: !`echo hi`\n")
        .unwrap_or_else(|err| panic!("command: {err}"));
    let mut extra: Vec<&std::ffi::OsStr> = vec!["--workspace".as_ref(), workspace.as_os_str()];
    if trust {
        extra.push("--trust-workspace".as_ref());
    }
    let mut server = StdioServer::start_with(&temp.path().join("root"), &extra);
    server.call(1, "initialize", None);
    server.call(2, "session/start", Some(json!({"session_id": "trust"})));
    let (prompt, _) = server.call(
        3,
        "session/prompt",
        Some(json!({"session_id": "trust", "prompt": "/probe"})),
    );
    assert_eq!(prompt["result"]["status"], "completed", "{prompt}");
    prompt["result"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn serve_runs_workspace_shell_only_with_trust_workspace() {
    let untrusted = expanded_workspace_command(false);
    assert!(
        untrusted.contains("the workspace is not trusted"),
        "{untrusted}"
    );
    let trusted = expanded_workspace_command(true);
    assert!(!trusted.contains("not trusted"), "{trusted}");
}

#[cfg(windows)]
type SocketStream = uds_windows::UnixStream;
#[cfg(unix)]
type SocketStream = std::os::unix::net::UnixStream;

fn connect_with_retry(path: &Path) -> SocketStream {
    let mut last = String::new();
    for _ in 0..100 {
        match SocketStream::connect(path) {
            Ok(stream) => return stream,
            Err(err) => {
                last = err.to_string();
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    panic!("could not connect to {}: {last}", path.display());
}

#[test]
fn serve_uds_answers_over_a_unix_domain_socket() {
    let temp = tempfile::tempdir().expect("tempdir");
    let socket = temp.path().join("ramharness.sock");
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin!("ramharness"))
        .args(["serve", "--uds"])
        .arg(&socket)
        .args(["--provider", "echo"])
        .arg("--root")
        .arg(temp.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap_or_else(|err| panic!("spawn ramharness serve --uds: {err}"));

    let stream = connect_with_retry(&socket);
    let mut writer = match stream.try_clone() {
        Ok(stream) => stream,
        Err(err) => panic!("clone socket: {err}"),
    };
    let mut reader = BufReader::new(stream);

    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "version"});
    writeln!(writer, "{request}").unwrap_or_else(|err| panic!("write request: {err}"));
    writer
        .flush()
        .unwrap_or_else(|err| panic!("flush request: {err}"));

    let mut line = String::new();
    reader
        .read_line(&mut line)
        .unwrap_or_else(|err| panic!("read response: {err}"));
    let response: Value = match serde_json::from_str(&line) {
        Ok(value) => value,
        Err(err) => panic!("socket wrote a non-JSON line: {err}\nline: {line}"),
    };
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"]["protocol"], "ramharness");

    drop(writer);
    drop(reader);
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn list_commands_show_what_a_run_would_load_without_secrets() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let skill = workspace.path().join(".claude/skills/build");
    std::fs::create_dir_all(&skill).expect("skill dir");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: build\ndescription: Build the project\n---\nbody\n",
    )
    .expect("skill");
    std::fs::write(
        workspace.path().join(".mcp.json"),
        json!({"mcpServers": {
            "notes": {"command": "python", "args": ["s.py"], "env": {"TOKEN": "env-secret-1"}},
            "remote": {"type": "http", "url": "https://example.test/mcp",
                       "headers": {"Authorization": "Bearer header-secret-2"}}
        }})
        .to_string(),
    )
    .expect("mcp");
    std::fs::create_dir_all(workspace.path().join(".ramharness")).expect("settings dir");
    std::fs::write(
        workspace.path().join(".ramharness/settings.json"),
        json!({"hooks": {"PreToolUse": [{"matcher": "shell", "hooks": [
            {"type": "command", "command": "echo pre", "timeout": 5}
        ]}]}, "permissions": {"deny": ["Bash(git push:*)"]}})
        .to_string(),
    )
    .expect("settings");

    let list = |command: &str| -> Value {
        let output = ramharness()
            .env("RAMHARNESS_USER_HOME", home.path())
            .args([command, "--json", "--workspace"])
            .arg(workspace.path())
            .output()
            .expect("run");
        assert!(output.status.success(), "{command}: {output:?}");
        let text = stdout(&output);
        assert!(
            !text.contains("secret"),
            "{command} printed a secret: {text}"
        );
        serde_json::from_str(&text).expect("json")
    };
    assert_eq!(list("skills")["skills"][0]["name"], "build");
    let mcp = list("mcp");
    assert_eq!(mcp["servers"][0]["env"], json!(["TOKEN"]));
    assert_eq!(mcp["servers"][0]["transport"], "stdio");
    assert_eq!(mcp["servers"][1]["url"], "https://example.test/mcp");
    assert_eq!(mcp["servers"][1]["transport"], "http");
    assert_eq!(mcp["servers"][1]["signed_in"], false);
    assert_eq!(mcp["servers"][1]["headers"], json!(["Authorization"]));
    let hooks = list("hooks");
    assert_eq!(hooks["hooks"][0]["event"], "PreToolUse");
    assert_eq!(hooks["hooks"][0]["matcher"], "shell");
    assert_eq!(hooks["hooks"][0]["timeout_secs"], 5);
    let permissions = list("permissions");
    assert_eq!(permissions["rules"][0]["decision"], "deny");
    assert_eq!(permissions["rules"][0]["tool"], "bash");
    assert_eq!(
        permissions["rules"][0]["command_prefix"],
        json!(["git", "push"])
    );
    assert_eq!(permissions["rules"][0]["source"], "project");
}

#[test]
fn mcp_add_and_remove_edit_the_home_file_only() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let run = |args: &[&str]| {
        ramharness()
            .env("RAMHARNESS_USER_HOME", home.path())
            .current_dir(workspace.path())
            .args(args)
            .output()
            .expect("run")
    };
    let added = run(&[
        "mcp", "add", "notes", "--env", "K=v", "--", "python", "s.py",
    ]);
    assert!(added.status.success(), "{added:?}");
    let remote = run(&[
        "mcp",
        "add",
        "docs",
        "--url",
        "https://example.test/mcp",
        "--header",
        "Authorization: Bearer ${RAM_CLI_TEST_UNSET_TOKEN}",
    ]);
    assert!(remote.status.success(), "{remote:?}");
    let refused = run(&["mcp", "add", "plain", "--url", "http://example.test/mcp"]);
    assert!(
        !refused.status.success(),
        "plain http to another host must be refused"
    );

    let file = home.path().join(".ramharness/mcp.json");
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("file")).expect("json");
    assert_eq!(config["mcpServers"]["notes"]["command"], "python");
    assert_eq!(config["mcpServers"]["notes"]["args"], json!(["s.py"]));
    assert_eq!(config["mcpServers"]["notes"]["env"]["K"], "v");
    assert_eq!(config["mcpServers"]["docs"]["type"], "http");
    assert_eq!(
        config["mcpServers"]["docs"]["headers"]["Authorization"],
        "Bearer ${RAM_CLI_TEST_UNSET_TOKEN}"
    );
    assert!(config["mcpServers"].get("plain").is_none());
    assert!(!workspace.path().join(".mcp.json").exists());

    assert!(run(&["mcp", "remove", "notes"]).status.success());
    assert!(!run(&["mcp", "remove", "notes"]).status.success());
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("file")).expect("json");
    assert!(config["mcpServers"].get("notes").is_none());
    assert!(config["mcpServers"].get("docs").is_some());
}

#[test]
fn connectors_are_listed_added_by_name_and_marked_added() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let run = |args: &[&str]| {
        ramharness()
            .env("RAMHARNESS_USER_HOME", home.path())
            .current_dir(workspace.path())
            .args(args)
            .output()
            .expect("run")
    };
    let listed = |run: &dyn Fn(&[&str]) -> std::process::Output| {
        let out = run(&["connectors", "--json"]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).expect("json")
    };
    let before = listed(&run);
    assert!(before.as_array().expect("array").len() >= 10);
    assert!(
        before
            .as_array()
            .expect("array")
            .iter()
            .all(|c| c["added"] == false)
    );

    let linear = run(&["connectors", "add", "linear"]);
    assert!(linear.status.success(), "{linear:?}");
    assert!(String::from_utf8_lossy(&linear.stdout).contains("ramharness mcp login linear"));
    let no_path = run(&["connectors", "add", "git"]);
    assert!(!no_path.status.success(), "git needs --path");
    let folder = workspace.path().to_string_lossy().into_owned();
    assert!(
        run(&["connectors", "add", "git", "--path", &folder])
            .status
            .success()
    );
    assert!(
        !run(&["connectors", "add", "no-such-connector"])
            .status
            .success()
    );

    let file = home.path().join(".ramharness/mcp.json");
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("file")).expect("json");
    assert_eq!(
        config["mcpServers"]["linear"]["url"],
        "https://mcp.linear.app/mcp"
    );
    assert_eq!(config["mcpServers"]["git"]["command"], "uvx");
    assert_eq!(config["mcpServers"]["git"]["args"][2], json!(folder));
    let after = listed(&run);
    let added: Vec<&str> = after
        .as_array()
        .expect("array")
        .iter()
        .filter(|c| c["added"] == true)
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(added, vec!["linear", "git"]);

    assert!(run(&["connectors", "remove", "git"]).status.success());
    let shown = run(&["connectors", "show", "notion"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains("https://mcp.notion.com/mcp"));
}

#[test]
fn a_slash_command_prompt_is_expanded_before_the_turn() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let sessions = tempfile::tempdir().expect("sessions");
    let dir = workspace.path().join(".claude/commands");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("greet.md"),
        "---\ndescription: Greet\n---\nSay hello to $ARGUMENTS.",
    )
    .expect("command");
    let output = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .current_dir(workspace.path())
        .args(["run", "--json", "--provider", "echo", "--root"])
        .arg(sessions.path())
        .arg("/greet the team")
        .output()
        .expect("run");
    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&stdout(&output));
    assert_eq!(
        lines.last().expect("result")["message"],
        "echo: Say hello to the team."
    );
    let listed = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["commands", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("list");
    let listed = stdout(&listed);
    let first: Vec<&str> = listed.lines().take(2).collect();
    assert_eq!(
        first,
        vec![
            "/greet  Greet",
            "/init  write or improve AGENTS.md for this project (built-in)"
        ]
    );
    assert!(listed.contains("/compact [focus]"));
}

#[test]
fn continue_resumes_the_last_session_of_the_workspace() {
    let root = tempfile::tempdir().expect("root");
    let workspace = tempfile::tempdir().expect("workspace");
    let run = |args: &[&str]| {
        ramharness()
            .current_dir(workspace.path())
            .args(["run", "--provider", "echo", "--json", "--root"])
            .arg(root.path())
            .args(args)
            .output()
            .expect("run")
    };
    let none = run(&["--continue", "hello"]);
    assert!(!none.status.success());
    assert!(
        stderr(&none).contains("no earlier `run` session"),
        "{}",
        stderr(&none)
    );

    let first = run(&["first", "--session-id", "kept"]);
    assert!(first.status.success(), "stderr: {}", stderr(&first));
    let second = run(&["--continue", "second"]);
    assert!(second.status.success(), "stderr: {}", stderr(&second));
    let lines = json_lines(&stdout(&second));
    assert_eq!(lines[0]["session_id"], "kept");
    assert_eq!(lines[0]["resumed"], true);
    assert_eq!(lines[0]["turns"], 1);
}

#[test]
fn agents_lists_the_workspace_agent_types() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let dir = workspace.path().join(".claude/agents");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("finder.md"),
        "---\ndescription: Finds files\ntools: Read, Glob\n---\nFind.",
    )
    .expect("agent");
    let listed = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["agents", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("list");
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(stdout(&listed).trim(), "finder  Finds files [Read, Glob]");
}

#[test]
fn plugins_from_home_and_plugin_dir_give_every_component() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let write = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    };
    let deploy = home.path().join(".ramharness/plugins/deploy");
    write(
        deploy.join(".claude-plugin/plugin.json"),
        r#"{"name": "deploy", "version": "1.0.0"}"#,
    );
    write(
        deploy.join("skills/check/SKILL.md"),
        "---\nname: check\ndescription: Checks a deploy.\n---\nRun ${CLAUDE_PLUGIN_ROOT}/check.sh",
    );
    write(deploy.join("commands/status.md"), "Show the deploy status.");
    write(
        deploy.join("agents/reviewer.md"),
        "---\ndescription: Reviews deploys.\n---\nReview.",
    );
    write(
        deploy.join("hooks/hooks.json"),
        r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}]}}"#,
    );
    write(
        deploy.join(".mcp.json"),
        r#"{"mcpServers": {"api": {"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/s.js"]}}}"#,
    );
    let extra = workspace.path().join("solo");
    write(
        extra.join("SKILL.md"),
        "---\nname: solo\ndescription: A one-skill plugin.\n---\nDo it.",
    );
    let listed = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .arg("--plugin-dir")
        .arg(&extra)
        .args(["plugins", "--json", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("list");
    assert!(listed.status.success(), "{}", stderr(&listed));
    let value: serde_json::Value = serde_json::from_str(&stdout(&listed)).expect("json");
    let plugins = value["plugins"].as_array().expect("plugins");
    assert_eq!(plugins.len(), 2, "{value}");
    assert_eq!(plugins[0]["id"], "solo@inline");
    assert_eq!(plugins[0]["skills"], serde_json::json!(["solo:solo"]));
    assert_eq!(plugins[1]["id"], "deploy@local");
    assert_eq!(plugins[1]["skills"], serde_json::json!(["deploy:check"]));
    assert_eq!(
        plugins[1]["commands"],
        serde_json::json!(["/deploy:status"])
    );
    assert_eq!(plugins[1]["agents"], serde_json::json!(["deploy:reviewer"]));
    assert_eq!(plugins[1]["hooks"], 1);
    assert_eq!(
        plugins[1]["mcp_servers"],
        serde_json::json!(["plugin_deploy_api"])
    );
    // The hooks list shows the plugin's hook; the MCP list its expanded server.
    let hooks = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["hooks", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("hooks");
    assert!(stdout(&hooks).contains("echo done"), "{}", stdout(&hooks));
    let mcp = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["mcp", "--json", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("mcp");
    let mcp_text = stdout(&mcp);
    assert!(mcp_text.contains("plugin_deploy_api"), "{mcp_text}");
    assert!(!mcp_text.contains("${CLAUDE_PLUGIN_ROOT}"), "{mcp_text}");
}

#[test]
fn plugin_options_are_listed_with_sensitive_values_hidden_and_mcp_gets_them() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let write = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    };
    let root = home.path().join(".ramharness/plugins/deployer");
    write(
        root.join(".claude-plugin/plugin.json"),
        &serde_json::json!({"name": "deployer",
            "userConfig": {
                "endpoint": {"type": "string", "title": "E", "description": "d", "default": "https://api.test"},
                "token": {"type": "string", "title": "T", "description": "d", "sensitive": true}
            },
            "mcpServers": {"api": {"command": "node", "args": ["s.js", "${user_config.endpoint}"],
                "env": {"TOKEN": "${user_config.token}"}}}})
        .to_string(),
    );
    write(
        home.path().join(".ramharness/settings.json"),
        r#"{"pluginConfigs": {"deployer@local": {"options": {"token": "tok-123"}}}}"#,
    );
    let listed = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["plugins", "--json", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("plugins");
    let text = stdout(&listed);
    assert!(listed.status.success(), "{}", stderr(&listed));
    let value: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        value["plugins"][0]["options"],
        serde_json::json!({"endpoint": "https://api.test", "token": "(set, sensitive)"})
    );
    assert!(!text.contains("tok-123"), "{text}");
    let mcp = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["mcp", "--json", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("mcp");
    let mcp_text = stdout(&mcp);
    assert!(mcp_text.contains("https://api.test"), "{mcp_text}");
    assert!(!mcp_text.contains("${user_config"), "{mcp_text}");
    assert!(!mcp_text.contains("tok-123"), "{mcp_text}");
}

#[test]
fn mcp_logout_forgets_tokens_and_login_needs_an_http_server() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let url = "https://mcp.example.test/mcp";
    std::fs::write(
        workspace.path().join(".mcp.json"),
        serde_json::json!({"mcpServers": {
            "remote": {"type": "http", "url": url},
            "local": {"command": "python", "args": ["s.py"]}
        }})
        .to_string(),
    )
    .expect("config");
    let run = |args: &[&str]| {
        ramharness()
            .env("RAMHARNESS_USER_HOME", home.path())
            .args(args)
            .arg("--workspace")
            .arg(workspace.path())
            .output()
            .expect("run")
    };
    let dir = home.path().join(".ramharness").join("mcp-auth");
    let store = ram_mcp::auth::FileStore::new(&dir, url);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(store.path(), "{}").expect("token file");
    let listed = run(&["mcp"]);
    assert!(
        stdout(&listed).contains("(http, signed in)"),
        "{}",
        stdout(&listed)
    );

    let out = run(&["mcp", "logout", "remote"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "Signed out of remote");
    assert!(!store.exists());
    assert_eq!(
        stdout(&run(&["mcp", "logout", "remote"])).trim(),
        "remote had no saved sign-in"
    );
    let stdio = run(&["mcp", "login", "local", "--no-browser"]);
    assert!(!stdio.status.success());
    assert!(
        stderr(&stdio).contains("stdio server"),
        "{}",
        stderr(&stdio)
    );
    let missing = run(&["mcp", "login", "nope"]);
    assert!(stderr(&missing).contains("no MCP server named nope"));
}

#[test]
fn output_styles_list_built_in_plugin_and_workspace_styles_and_the_choice() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let write = |path: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    };
    let plugin = home.path().join(".ramharness/plugins/styles");
    write(
        plugin.join(".claude-plugin/plugin.json"),
        r#"{"name": "styles"}"#,
    );
    write(
        plugin.join("output-styles/brief.md"),
        "---\nname: Brief\ndescription: Short replies\n---\nSee ${CLAUDE_PLUGIN_ROOT}.",
    );
    write(
        workspace.path().join(".claude/output-styles/review.md"),
        "---\ndescription: Review mode\nkeep-coding-instructions: true\n---\nReview first.",
    );
    write(
        workspace.path().join(".claude/settings.json"),
        r#"{"outputStyle": "brief"}"#,
    );
    let listed = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .args(["output-styles", "--json", "--workspace"])
        .arg(workspace.path())
        .output()
        .expect("list");
    assert!(listed.status.success(), "{}", stderr(&listed));
    let value: Value = serde_json::from_str(&stdout(&listed)).expect("json");
    let names: Vec<&str> = value["styles"]
        .as_array()
        .expect("styles")
        .iter()
        .filter_map(|style| style["name"].as_str())
        .collect();
    assert_eq!(
        names,
        ["default", "explanatory", "learning", "Brief", "review"]
    );
    assert_eq!(value["selected"], "Brief");
    assert_eq!(value["setting"], "brief");
    assert_eq!(value["styles"][4]["keep_coding_instructions"], true);
}

/// `--init-only` runs the Setup `init` hooks and the SessionStart `startup`
/// hooks, then exits without a prompt; `--maintenance` runs only the
/// `maintenance` Setup hooks before the prompt; Setup cannot stop a run.
#[test]
fn setup_hooks_run_for_init_only_and_maintenance() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("workspace");
    let hook = |matcher: &str, file: &str| {
        json!({"matcher": matcher, "hooks": [{"type": "command",
            "command": format!("echo ran> {file}")}]})
    };
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({"hooks": {
            "Setup": [hook("init", "init.txt"), hook("maintenance", "maintenance.txt"),
                      {"hooks": [{"type": "command", "command": "exit 2"}]}],
            "SessionStart": [hook("startup", "startup.txt")],
        }})
        .to_string(),
    )
    .expect("settings");
    let run = |extra: &[&str]| {
        ramharness()
            .env("RAMHARNESS_USER_HOME", &home)
            .args(["run", "--provider", "echo", "--no-checkpoints"])
            .args(extra)
            .arg("--workspace")
            .arg(&workspace)
            .arg("--root")
            .arg(temp.path().join("root"))
            .output()
            .expect("run")
    };

    let output = run(&["--init-only"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(workspace.join("init.txt").is_file());
    assert!(workspace.join("startup.txt").is_file());
    assert!(!workspace.join("maintenance.txt").exists());
    assert_eq!(stdout(&output).trim(), "", "no prompt, no turn");

    std::fs::remove_file(workspace.join("init.txt")).expect("remove");
    let output = run(&["--maintenance", "hello"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(workspace.join("maintenance.txt").is_file());
    assert!(!workspace.join("init.txt").exists());
    assert_eq!(stdout(&output).trim(), "echo: hello");

    let output = run(&[]);
    assert!(!output.status.success(), "run still needs a prompt");
}

/// A provider that refuses keys with "wrong" in them and complains about the
/// missing messages to the others.
fn provider_that_checks_keys() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap_or_else(|err| panic!("bind: {err}"));
    let address = server
        .server_addr()
        .to_ip()
        .unwrap_or_else(|| panic!("no IP listener"));
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let wrong = request.headers().iter().any(|header| {
                header.field.equiv("Authorization") && header.value.as_str().contains("wrong")
            });
            let (status, body) = if wrong {
                (401, "Incorrect API key")
            } else {
                (400, "messages is empty")
            };
            let answer = tiny_http::Response::from_string(body).with_status_code(status);
            let _ = request.respond(answer);
        }
    });
    format!("http://{address}/v1")
}

#[test]
fn a_key_that_its_provider_refuses_is_not_saved() {
    let home = tempfile::tempdir().expect("tempdir");
    let output = ramharness()
        .env("RAMHARNESS_USER_HOME", home.path())
        .env("RAMHARNESS_GEMINI_BASE_URL", provider_that_checks_keys())
        .env_remove("GEMINI_API_KEY")
        .args(["keys", "add", "gemini"])
        .write_stdin("a-wrong-key-dddd\n")
        .output()
        .expect("keys runs");
    assert!(!output.status.success());
    let said = stderr(&output);
    assert!(said.contains("gemini does not accept this key"), "{said}");
    assert!(!said.contains("a-wrong-key"), "{said}");
}

/// A made-up key in a home of its own, so the entry is not one a person uses.
#[cfg(windows)]
#[test]
fn a_saved_key_is_listed_by_its_end_and_removed() {
    let home = tempfile::tempdir().expect("tempdir");
    let provider = provider_that_checks_keys();
    let keys = |args: &[&str], typed: &str| {
        let output = ramharness()
            .env("RAMHARNESS_USER_HOME", home.path())
            .env("RAMHARNESS_GEMINI_BASE_URL", &provider)
            .env_remove("GEMINI_API_KEY")
            .arg("keys")
            .args(args)
            .write_stdin(typed)
            .output()
            .expect("keys runs");
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(!stdout(&output).contains("made-up"));
        stdout(&output)
    };
    let saved = || {
        let list: Value = serde_json::from_str(&keys(&["--json"], "")).expect("json");
        let all = list["keys"].as_array().expect("a list").clone();
        all.iter()
            .find(|key| key["provider"] == "gemini")
            .expect("gemini takes a key")["saved"]
            .clone()
    };
    assert_eq!(saved(), json!([]));
    keys(&["add", "gemini"], "made-up-key-aaaa\n");
    keys(&["add", "gemini"], "made-up-key-bbbb\n");
    assert_eq!(saved(), json!(["aaaa", "bbbb"]));
    keys(&["remove", "gemini", "--ending", "aaaa"], "");
    assert_eq!(saved(), json!(["bbbb"]));
    keys(&["remove", "gemini"], "");
    assert_eq!(saved(), json!([]));

    // Search services are listed apart from the models' providers.
    keys(&["add", "tinyfish"], "made-up-key-cccc\n");
    let list: Value = serde_json::from_str(&keys(&["--json"], "")).expect("json");
    let search = list["search"].as_array().expect("a list");
    let tinyfish = search.iter().find(|key| key["provider"] == "tinyfish");
    assert_eq!(tinyfish.expect("listed")["saved"], json!(["cccc"]));
    keys(&["remove", "tinyfish"], "");
}

/// Someone new gets told to choose a model, not an echo of their words.
#[test]
fn serve_without_a_model_says_so_when_a_session_starts() {
    let home = tempfile::tempdir().expect("tempdir");
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "session/start", "params": {}});
    let mut command = ramharness();
    command
        .args(["serve", "--stdio", "--root"])
        .arg(home.path())
        .env("RAMHARNESS_USER_HOME", home.path());
    for provider in [
        "NVIDIA",
        "OPENAI",
        "OPENROUTER",
        "GEMINI",
        "RAMHARNESS_COMPATIBLE",
    ] {
        command.env_remove(format!("{provider}_API_KEY"));
    }
    let output = command
        .write_stdin(format!("{request}\n"))
        .output()
        .expect("serve runs");
    assert!(
        stdout(&output).contains("no model is set up"),
        "{}",
        stdout(&output)
    );
}
