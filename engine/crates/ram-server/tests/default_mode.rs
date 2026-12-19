//! `permissions.defaultMode` (ADR 0050): a session started without
//! `--permission-mode` or `--plan` starts in the mode the settings files
//! name; the command line wins; a settings file never turns on full access.

#![allow(clippy::expect_used)] // a test: a failed setup should panic

use serde_json::Value;
use serde_json::json;

use ram_server::NullNotifier;
use ram_server::ProviderSpec;
use ram_server::Server;
use ram_server::ServerConfig;

async fn mode_of(
    sessions: &std::path::Path,
    workspace: &std::path::Path,
    trust: ram_policy::ProjectTrust,
    flag: Option<ram_policy::PermissionMode>,
) -> Value {
    let config = ServerConfig::new(sessions, workspace)
        .with_provider(ProviderSpec::Chat {
            name: "compatible",
            // Never called: the test reads the mode, it sends no prompt.
            base_url: "http://127.0.0.1:9/v1".to_string(),
            model: "test-model".to_string(),
            key_env: None,
            key_required: false,
        })
        .with_permissions(flag, None)
        .with_trust(trust)
        .with_checkpoints(false);
    let server = Server::new(config).expect("server");
    server
        .handle(
            "session/start",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("start");
    server
        .handle(
            "session/mode",
            Some(json!({"session_id": "s"})),
            &NullNotifier,
        )
        .await
        .expect("mode")
}

fn write_mode(root: &std::path::Path, mode: &str) {
    std::fs::create_dir_all(root.join(".ramharness")).expect("dir");
    std::fs::write(
        root.join(".ramharness").join("settings.json"),
        json!({"permissions": {"defaultMode": mode}}).to_string(),
    )
    .expect("settings");
}

#[tokio::test(flavor = "multi_thread")]

async fn sessions_start_in_the_settings_default_mode() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&workspace).expect("workspace");
    // SAFETY: this test binary runs this one test.
    unsafe {
        std::env::set_var("RAMHARNESS_USER_HOME", &home);
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let trusted = ram_policy::ProjectTrust::Trusted;
    let untrusted = ram_policy::ProjectTrust::Untrusted;
    let run = std::sync::atomic::AtomicUsize::new(0);
    let mode = |trust, flag| {
        let n = run.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let sessions = temp.path().join(format!("s{n}"));
        let workspace = workspace.clone();
        async move { mode_of(&sessions, &workspace, trust, flag).await }
    };

    // No settings: no mode, as before.
    let none = mode(trusted, None).await;
    assert_eq!(none["plan"], false);
    assert_eq!(none["permission_mode"], "sandbox-only");

    // The home folder's acceptEdits.
    write_mode(&home, "acceptEdits");
    let home_mode = mode(trusted, None).await;
    assert_eq!(home_mode["permission_mode"], "workspace-write");
    assert_eq!(home_mode["plan"], false);

    // A trusted workspace's file comes later and wins; an untrusted one is not read.
    write_mode(&workspace, "plan");
    assert_eq!(mode(trusted, None).await["plan"], true);
    let ignored = mode(untrusted, None).await;
    assert_eq!(ignored["plan"], false);
    assert_eq!(ignored["permission_mode"], "workspace-write");

    // The command line wins over every file.
    let flagged = mode(trusted, Some(ram_policy::PermissionMode::ReadOnly)).await;
    assert_eq!(flagged["permission_mode"], "read-only");
    assert_eq!(flagged["plan"], false);

    // Full access is never taken from a file: the earlier file's mode stays.
    write_mode(&workspace, "bypassPermissions");
    let refused = mode(trusted, None).await;
    assert_eq!(refused["permission_mode"], "workspace-write");
    assert_eq!(refused["plan"], false);
}
