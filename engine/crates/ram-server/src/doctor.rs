//! Environment and backend diagnostics.
//!
//! `ramharness doctor` and the `doctor` JSON-RPC method return the same report. It
//! answers the questions a script or a person asks before running a turn: is
//! the session root writable, which sandbox can run, which shells exist, and is
//! the configured provider usable. Secrets are never included: the report says
//! whether the key is present, not what it is.

use std::path::Path;
use std::path::PathBuf;

use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;
use ram_protocol::jsonrpc::Capabilities;
use ram_tools::shell::ShellInventory;
use serde_json::Value;
use serde_json::json;

use crate::server::ServerConfig;

/// Builds the report for one server configuration.
pub fn report(config: &ServerConfig, live_sessions: usize) -> Value {
    json!({
        "engine": {
            "name": "ramharness",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_NAME,
            "schema_version": CURRENT_SCHEMA_VERSION,
            "capabilities": Capabilities::ENGINE,
        },
        "host": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "family": std::env::consts::FAMILY,
        },
        "paths": {
            "root": config.root,
            "root_exists": config.root.is_dir(),
            "root_writable": probe_write(&config.root),
            "workspace": config.workspace,
            "workspace_exists": config.workspace.is_dir(),
            "sessions_on_disk": count_sessions(&config.root),
            "index_present": config.root.join("index.db").is_file(),
        },
        "provider": {
            "name": config.provider.name(),
            "model": config.provider.model(),
            "base_url": config.provider.base_url(),
            "key_env": config.provider.key_env(),
            "configured": config.provider.is_configured(),
        },
        "sandbox": sandbox(),
        "managed_policy": match &config.managed_policy {
            Some(policy) => json!({
                "active": true,
                "policy_hash": policy.policy_hash(),
                "key_id": policy.key_id(),
                "lock_mode": policy.lock_mode().map(ram_policy::PermissionMode::as_str),
                "disabled_features": policy.disabled_features(),
            }),
            None => json!({ "active": false }),
        },
        "seams": [
            crate::seams::MODEL_SEAM,
            crate::seams::POLICY_SEAM,
            crate::seams::SANDBOX_SEAM,
        ],
        "shells": shells(),
        "live_sessions": live_sessions,
    })
}

fn sandbox() -> Value {
    let probe = ram_sandbox::MxcProbe::detect();
    let available = probe.is_available();
    json!({
        "backends": [
            {
                "name": "mxc",
                "container": probe.backend_name(),
                "available": available,
                "reason": probe.reason(),
                "platform": probe.diagnostics(),
            },
            {
                "name": "appcontainer",
                "available": false,
                "reason": "built and tested, but the engine does not run commands in it yet",
            },
            {
                "name": "local",
                "available": true,
                "requires": "allow_unconfined",
            },
        ],
        // What `build_dispatcher` really uses. `local` is no sandbox at all.
        "selected": if available { "mxc" } else { "local" },
        "confined": available,
        "warnings": sandbox_warnings(available),
        "network_egress": {
            "mode": "fail-closed",
            "egress_proxy_enforceable": probe.proxy_enforcement().unwrap_or(false),
            "status": if probe.proxy_enforcement() == Some(true) {
                "available"
            } else {
                "allowlisted egress not available"
            },
        },
    })
}

/// Limits of a working sandbox that the user would otherwise meet as a
/// puzzling failure.
fn sandbox_warnings(available: bool) -> Vec<&'static str> {
    if available && ram_sandbox::null_device_open_to_sandbox() == Some(false) {
        vec![
            "this Windows build does not let sandboxed programs open the null device (NUL), so git cannot run in the sandbox; newer Windows 11 builds allow it",
        ]
    } else {
        Vec::new()
    }
}

fn shells() -> Value {
    let inventory = ShellInventory::discover();
    let mut found = Vec::new();
    for (tool, shell) in [
        ("bash", inventory.bash.as_ref()),
        ("pwsh", inventory.pwsh.as_ref()),
        ("cmd", inventory.cmd.as_ref()),
    ] {
        found.push(json!({
            "tool": tool,
            "present": shell.is_some(),
            "program": shell.map(|shell| shell.program.to_string_lossy().into_owned()),
        }));
    }
    Value::Array(found)
}

fn probe_write(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    let probe = root.join(format!(".doctor-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"ramharness") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn count_sessions(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .count()
}

/// Default session root under the user's home directory.
pub fn default_root() -> PathBuf {
    if let Some(root) = std::env::var_os("RAMHARNESS_HOME") {
        return PathBuf::from(root).join("ram-events");
    }
    home_directory().join(".ramharness").join("ram-events")
}

fn home_directory() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderSpec;

    #[test]
    fn the_report_names_the_provider_and_never_the_key() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = ServerConfig::new(temp.path(), temp.path()).with_provider(ProviderSpec::Echo);
        let report = report(&config, 0);
        assert_eq!(report["provider"]["name"], "echo");
        assert_eq!(report["provider"]["configured"], true);
        assert_eq!(report["paths"]["root_writable"], true);
        assert_eq!(report["engine"]["protocol"], PROTOCOL_NAME);
        assert_eq!(report["engine"]["schema_version"]["major"], 1);
        assert!(report["sandbox"]["backends"].is_array());
        let text = serde_json::to_string(&report).expect("serialize");
        assert!(!text.contains("api_key"), "{text}");
    }

    #[test]
    fn the_default_root_is_stable() {
        let root = default_root();
        assert!(root.ends_with("ram-events"));
    }
}
