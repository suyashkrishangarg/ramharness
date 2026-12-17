//! The `lsp` tool against a scripted language server (Python, stdio).
#![allow(clippy::expect_used)]

use std::sync::Arc;

use pretty_assertions::assert_eq;
use ram_agent::external::ExternalTools;
use ram_agent::lsp::Lsp;
use ram_agent::lsp::LspTool;
use serde_json::json;

fn python() -> Option<String> {
    ["python", "python3"].into_iter().find_map(|name| {
        std::process::Command::new(name)
            .arg("--version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|_| name.to_string())
    })
}

fn config(python: &str) -> serde_json::Value {
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_lsp.py");
    json!({"fake": {
        "command": python,
        "args": ["-u", script.display().to_string()],
        "extensionToLanguage": {".py": "python"},
        "settings": {"fake": {"mode": "strict"}},
        "startupTimeout": 20000
    }})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lsp_tool_answers_every_operation_from_a_server() {
    let Some(python) = python() else {
        eprintln!("skipped: no python");
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path();
    std::fs::create_dir_all(workspace.join("pkg")).expect("dir");
    std::fs::write(
        workspace.join("pkg/calc.py"),
        "def add(a, b):\n    return a + b\n\ndef total(items):\n    return add(items[0], items[1])\n",
    )
    .expect("write");
    std::fs::write(workspace.join("notes.txt"), "not code").expect("write");

    let (servers, notes) = ram_agent::lsp::parse_config(&config(&python), "test", &[]);
    assert!(notes.is_empty(), "{notes:?}");
    let tool = LspTool(Arc::new(Lsp::new(workspace, servers)));
    assert!(tool.handles("lsp"));
    let schema = &tool.schemas().await[0];
    assert!(schema.description.contains(".py"), "{}", schema.description);
    let call = |arguments: serde_json::Value| tool.call("lsp", arguments);

    // `add` on line 5, at `add(` (column 12).
    let definition = call(json!({"operation": "goToDefinition", "filePath": "pkg/calc.py", "line": 5, "character": 12}))
        .await
        .expect("definition");
    assert_eq!(definition, "1 location:\npkg/calc.py:1:5  def add(a, b):");

    let references = call(json!({"operation": "findReferences", "filePath": "pkg/calc.py", "line": 1, "character": 6}))
        .await
        .expect("references");
    assert_eq!(
        references,
        "2 locations:\npkg/calc.py:1:5  def add(a, b):\npkg/calc.py:5:12  return add(items[0], items[1])"
    );

    let hover =
        call(json!({"operation": "hover", "filePath": "pkg/calc.py", "line": 4, "character": 6}))
            .await
            .expect("hover");
    assert_eq!(hover, "```python\ndef total()\n```");

    let symbols = call(json!({"operation": "documentSymbol", "filePath": "pkg/calc.py"}))
        .await
        .expect("symbols");
    assert_eq!(symbols, "function add  line 1\nfunction total  line 4");

    let found = call(json!({"operation": "workspaceSymbol", "query": "tot"}))
        .await
        .expect("workspace symbols");
    assert_eq!(found, "function total  pkg/calc.py:4:5  def total(items):");

    let callers = call(
        json!({"operation": "incomingCalls", "filePath": "pkg/calc.py", "line": 1, "character": 5}),
    )
    .await
    .expect("calls");
    assert_eq!(
        callers,
        "add called by:\ntotal  pkg/calc.py:4:5  def total(items):"
    );

    let clean = call(json!({"operation": "diagnostics", "filePath": "pkg/calc.py"}))
        .await
        .expect("diagnostics");
    assert_eq!(clean, "pkg/calc.py: no diagnostics");

    // An edit on disk is sent to the server before the next question, and
    // the diagnostics carry the settings the server asked for.
    std::fs::write(
        workspace.join("pkg/calc.py"),
        "def add(a, b):\n    return BAD\n",
    )
    .expect("write");
    let broken = call(json!({"operation": "diagnostics", "filePath": "pkg/calc.py"}))
        .await
        .expect("diagnostics");
    assert_eq!(
        broken,
        "pkg/calc.py:2:12 error [fake F001]: BAD is not allowed (mode=strict)"
    );

    // Mistakes come back as model-readable errors.
    let unhandled =
        call(json!({"operation": "hover", "filePath": "notes.txt", "line": 1, "character": 1}))
            .await
            .expect_err("no server for .txt");
    assert!(
        unhandled.contains("no language server handles"),
        "{unhandled}"
    );
    let outside = call(json!({"operation": "diagnostics", "filePath": "../elsewhere.py"})).await;
    assert!(outside.is_err());
    let no_position = call(json!({"operation": "hover", "filePath": "pkg/calc.py"}))
        .await
        .expect_err("position needed");
    assert!(
        no_position.contains("`line` and `character`"),
        "{no_position}"
    );
    let guessed = call(json!({"operation": "hover", "file": "pkg/calc.py"}))
        .await
        .expect_err("unknown argument");
    assert!(guessed.contains("`file`"), "{guessed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_cannot_start_is_reported_once_and_not_retried() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("a.go"), "package main\n").expect("write");
    let (servers, _) = ram_agent::lsp::parse_config(
        &json!({"go": {"command": "ramharness-no-such-server", "extensionToLanguage": {".go": "go"}}}),
        "test",
        &[],
    );
    let tool = LspTool(Arc::new(Lsp::new(temp.path(), servers)));
    for _ in 0..2 {
        let error = tool
            .call(
                "lsp",
                json!({"operation": "documentSymbol", "filePath": "a.go"}),
            )
            .await
            .expect_err("missing server");
        assert!(
            error.contains("language server \"go\" is unavailable"),
            "{error}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_gets_the_servers_new_errors_and_a_clean_edit_gets_nothing() {
    let Some(python) = python() else {
        eprintln!("skipped: no python");
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path();
    std::fs::write(workspace.join("a.py"), "def f():\n    return 1\n").expect("write");
    std::fs::write(workspace.join("readme.md"), "# hi\n").expect("write");
    let (servers, _) = ram_agent::lsp::parse_config(&config(&python), "test", &[]);
    let lsp = Lsp::new(workspace, servers);

    // The first look at a clean file: the server publishes, nothing to say.
    assert_eq!(lsp.after_edit(&["a.py".to_string()]).await, None);
    std::fs::write(workspace.join("a.py"), "def f():\n    return BAD\n").expect("write");
    assert_eq!(
        lsp.after_edit(&["a.py".to_string(), "readme.md".to_string()])
            .await,
        Some(
            "[lsp diagnostics]\na.py:2:12 error [fake F001]: BAD is not allowed (mode=strict)"
                .to_string()
        )
    );
    std::fs::write(workspace.join("a.py"), "def f():\n    return 2\n").expect("write");
    assert_eq!(lsp.after_edit(&["a.py".to_string()]).await, None);
}

#[test]
fn edit_tools_name_the_files_they_changed() {
    use ram_agent::agent_loop::edited_files;
    assert_eq!(
        edited_files("edit", &json!({"path": "a.py", "old_string": "x"})),
        ["a.py"]
    );
    assert_eq!(edited_files("write", &json!({"path": "b.py"})), ["b.py"]);
    assert_eq!(
        edited_files("notebook_edit", &json!({"notebook_path": "n.ipynb"})),
        ["n.ipynb"]
    );
    let patch = "*** Begin Patch\n*** Add File: new.py\n+x\n*** Update File: old.py\n*** Move to: moved.py\n@@\n-a\n+b\n*** Delete File: gone.py\n*** End Patch";
    assert_eq!(
        edited_files("apply_patch", &json!({"patch": patch})),
        ["new.py", "old.py", "moved.py"]
    );
    assert!(edited_files("read", &json!({"path": "a.py"})).is_empty());
}
