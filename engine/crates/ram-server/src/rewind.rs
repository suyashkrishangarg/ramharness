//! Rewind: restore the workspace to a checkpoint the agent loop took before a
//! turn's first change.
//!
//! Shell commands that ran after the checkpoint may have had effects the
//! snapshot cannot see (a package install, a network call), so they are
//! listed as warnings and a rewind with warnings needs `apply` to be
//! confirmed. An applied rewind is recorded in the session as a system
//! notice, so the model learns about it on the next turn.

use std::path::Path;

use ram_checkpoint::CheckpointId;
use ram_checkpoint::CheckpointStore;
use ram_checkpoint::SideEffect;
use ram_events::kinds;
use ram_events::segment::SessionLog;
use ram_events::segment::replay_session;
use serde_json::json;

use crate::provider::workspace_key;

/// Opens the checkpoint store of `workspace` under `base` (normally
/// `<session root>/checkpoints`), the same one the agent loop writes to.
/// The session root is left out of checkpoints: when it sits inside the
/// workspace, its live log and index must not be recorded or restored.
pub fn open_checkpoints(base: &Path, workspace: &Path) -> Result<CheckpointStore, String> {
    let canonical = canonical(workspace);
    let store = CheckpointStore::open(&canonical, base.join(workspace_key(&canonical)))
        .map_err(|err| err.to_string())?;
    Ok(match base.parent() {
        Some(session_root) => store.excluding(session_root),
        None => store,
    })
}

/// The workspace path the way checkpoint keys are computed: canonical,
/// without the Windows `\\?\` prefix.
pub fn canonical(workspace: &Path) -> std::path::PathBuf {
    let path = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => std::path::PathBuf::from(rest),
        _ => path,
    }
}

/// What a rewind would do or did.
#[derive(Debug, Clone)]
pub struct RewindReport {
    pub checkpoint_id: u64,
    /// "restore N, delete N, ..." from the plan.
    pub plan: String,
    /// Effects the snapshot cannot undo.
    pub warnings: Vec<String>,
    pub noop: bool,
    /// Whether the files were restored.
    pub applied: bool,
}

/// Plans a rewind of `workspace` to a checkpoint of `session_id` (the latest
/// when `checkpoint` is `None`) and restores the files when `apply` is true.
/// Writes nothing to the session log.
pub fn restore(
    sessions_root: &Path,
    workspace: &Path,
    session_id: &str,
    checkpoint: Option<u64>,
    apply: bool,
) -> Result<RewindReport, String> {
    let replay =
        replay_session(sessions_root.join(session_id), false).map_err(|err| err.to_string())?;
    let mut chosen: Option<(u64, u64)> = None; // (checkpoint id, event seq)
    for event in &replay.events {
        if event.kind != kinds::CHECKPOINT_CREATED {
            continue;
        }
        let Some(id) = event.payload["checkpoint_id"].as_u64() else {
            continue;
        };
        if checkpoint.is_none_or(|wanted| wanted == id) {
            chosen = Some((id, event.seq));
        }
    }
    let (id, seq) = chosen.ok_or_else(|| match checkpoint {
        Some(wanted) => format!("session {session_id} has no checkpoint {wanted}"),
        None => format!("session {session_id} has no checkpoints (no turn changed files)"),
    })?;
    let effects: Vec<SideEffect> = replay
        .events
        .iter()
        .filter(|event| event.seq > seq && event.kind == kinds::TOOL_STARTED)
        .filter(|event| matches!(event.payload["tool"].as_str(), Some("bash" | "pwsh")))
        .filter_map(|event| {
            event.payload["arguments"]["command"]
                .as_str()
                .map(|command| SideEffect::Shell {
                    command: command.to_string(),
                })
        })
        .collect();

    let store = open_checkpoints(&sessions_root.join("checkpoints"), workspace)?;
    let plan = store
        .plan_rewind(CheckpointId::from_u64(id), &effects)
        .map_err(|err| err.to_string())?;
    let mut report = RewindReport {
        checkpoint_id: id,
        plan: plan.summary(),
        warnings: plan
            .warnings
            .iter()
            .map(ram_checkpoint::RewindWarning::describe)
            .collect(),
        noop: plan.is_noop(),
        applied: false,
    };
    if !apply || report.noop {
        return Ok(report);
    }
    store
        .apply(&plan.acknowledge())
        .map_err(|err| err.to_string())?;
    report.applied = true;
    Ok(report)
}

/// The `system.notice` an applied rewind leaves in the session, so the model
/// learns about it on its next turn.
pub fn notice(report: &RewindReport) -> serde_json::Value {
    let id = report.checkpoint_id;
    json!({
        "message": format!(
            "The user rewound the workspace to checkpoint {id}, taken before an earlier turn changed files ({}). Files you changed after it are back to their earlier state; read them again before relying on them.",
            report.plan
        ),
        "checkpoint_id": id,
    })
}

/// [`restore`], then the notice written straight to the log of a session
/// that is not open in a server (the `rewind` command). An open session is
/// rewound with `session/rewind`, through its own actor.
pub fn rewind(
    sessions_root: &Path,
    workspace: &Path,
    session_id: &str,
    checkpoint: Option<u64>,
    apply: bool,
) -> Result<RewindReport, String> {
    let report = restore(sessions_root, workspace, session_id, checkpoint, apply)?;
    if !report.applied {
        return Ok(report);
    }
    let (mut log, _) = SessionLog::open(sessions_root, session_id, ram_events::DEFAULT_AGENT_ID)
        .map_err(|err| format!("files restored, but the session note failed: {err}"))?;
    log.append_committed(kinds::SYSTEM_NOTICE, notice(&report))
        .map_err(|err| format!("files restored, but the session note failed: {err}"))?;
    Ok(report)
}
