//! Full access: the same tools without a sandbox or path limits (ADR 0061).

use std::sync::Arc;

use ram_sandbox::LocalBackend;
use ram_sandbox::SandboxPolicy;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use serde_json::json;

#[test]
fn only_full_access_leaves_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    let outside = temp.path().join("other");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::create_dir_all(&outside).expect("other");
    std::fs::write(workspace.join(".env"), "A=1").expect("env");
    let canonical = dunce::canonicalize(&workspace).expect("canonical");
    let confined = ToolDispatcher::new(
        &workspace,
        SandboxPolicy::new(canonical),
        Arc::new(LocalBackend::new()),
    )
    .expect("dispatcher");
    let open = confined.unconfined(&[]);
    let write = ToolCall::new(
        "1",
        "write",
        json!({"path": outside.join("a.txt"), "content": "hi"}),
    );
    let read = ToolCall::new("2", "read", json!({"path": ".env"}));
    for call in [&write, &read] {
        assert!(confined.prepare(call).is_err());
        assert!(open.prepare(call).is_ok());
    }
    open.run(&write);
    assert_eq!(
        std::fs::read_to_string(outside.join("a.txt")).expect("written"),
        "hi"
    );
    let env = &open.policy().environment;
    assert!(env.keys().any(|name| name.eq_ignore_ascii_case("PATH")));
    assert!(!env.contains_key("NVIDIA_API_KEY"));
}
