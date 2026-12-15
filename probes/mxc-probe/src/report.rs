//! Serialisable evidence produced by the MXC probe.
//!
//! The report is the checkpoint artifact: it records what the host reported,
//! the exact policy each step requested, the command that ran, the timing, the
//! SDK error (if any) and the structured denial document found for a denied
//! write.

use serde::Serialize;

/// Top-level evidence document.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema: String,
    pub probe_version: String,
    pub mxc_sdk_version: String,
    pub started_unix_ms: u64,
    pub elapsed_ms: u64,
    pub host: HostReport,
    pub platform_support: serde_json::Value,
    pub available_backends: serde_json::Value,
    pub capability_probe_ms: u64,
    pub selected: SelectedBackend,
    pub policy: PolicyReport,
    pub steps: Vec<StepReport>,
    pub acceptance: AcceptanceReport,
    pub outcome: String,
    pub failure_reasons: Vec<String>,
    pub evidence: EvidenceReport,
}

/// Host facts that matter for the "no admin elevation" acceptance item.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostReport {
    pub os: String,
    pub arch: String,
    pub elevated: Option<bool>,
    pub high_integrity: bool,
    pub system_integrity: bool,
    pub medium_integrity: bool,
    pub elevation_source: String,
    pub elevation_error: Option<String>,
    pub system_root: String,
    pub system_drive: String,
    pub temp_base: String,
    pub writable_root: String,
    pub readonly_root: String,
    pub outside_root: String,
}

/// The backend the probe selected from `available_backends()`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedBackend {
    pub backend: String,
    pub tier: Option<String>,
    pub capabilities: Vec<String>,
    pub warnings: Vec<String>,
    pub capture_denials: bool,
    pub reason: Option<String>,
}

/// The policy shared by every step, plus the step-specific capture setting.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyReport {
    pub containment: String,
    pub writable_paths: Vec<String>,
    pub readonly_paths: Vec<String>,
    pub denied_paths: Vec<String>,
    pub working_directory: String,
    pub network_egress_default: String,
    pub network_ingress_default: String,
    pub network_host_loopback: String,
    pub ui_disabled: bool,
    pub environment_keys: Vec<String>,
}

/// One live MXC invocation.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReport {
    pub name: String,
    pub purpose: String,
    pub command: String,
    pub capture_requested: bool,
    pub duration_ms: u64,
    /// `exited`, `timed_out` or `sdk_error`.
    pub outcome: String,
    pub exit_code: Option<i32>,
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub warnings: Vec<String>,
    pub mxc_error: Option<MxcErrorReport>,
    pub capture: Option<CaptureReport>,
    pub host_checks: Vec<HostCheck>,
    pub notes: Vec<String>,
}

/// Typed SDK error fields, preserved exactly as reported.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MxcErrorReport {
    pub code: String,
    pub message: String,
    pub operation: Option<String>,
    pub native_code: Option<String>,
    pub remediation: Option<String>,
}

/// What a captureDenials run produced.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureReport {
    pub metadata: serde_json::Value,
    pub document_path: Option<String>,
    pub document_bytes: Option<u64>,
    pub raw_document_file: Option<String>,
    pub total_denials: Option<usize>,
    pub truncated: Option<bool>,
    pub summary_exit_code: Option<i32>,
    pub matching_write: bool,
    pub any_denial: bool,
    pub matching_denials: Vec<DenialReport>,
    pub scope_denials: Vec<DenialReport>,
    pub sample_denials: Vec<DenialReport>,
    pub document_error: Option<String>,
}

/// A single structured denial, copied from the capture document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DenialReport {
    pub resource: String,
    pub resource_type: String,
    pub access_type: String,
    pub pid: u64,
}

/// A host-side observation made after a step.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostCheck {
    pub check: String,
    pub passed: bool,
    pub detail: String,
}

/// Acceptance matrix for C0.5.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceReport {
    pub processcontainer_selected: bool,
    pub write_root_allowed: bool,
    pub readonly_write_denied: bool,
    pub outside_write_denied: bool,
    pub structured_violation: bool,
    pub no_admin_elevation: bool,
    pub network_deny_by_default: bool,
    pub all: bool,
    pub failure_reasons: Vec<String>,
}

/// Files copied next to the report.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceReport {
    pub report_path: Option<String>,
    pub raw_denial_documents: Vec<String>,
}

impl Report {
    /// Build the report from the recorded pieces.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: HostReport,
        platform_support: serde_json::Value,
        available_backends: serde_json::Value,
        capability_probe_ms: u64,
        selected: SelectedBackend,
        policy: PolicyReport,
        steps: Vec<StepReport>,
        acceptance: AcceptanceReport,
        started_unix_ms: u64,
        elapsed_ms: u64,
    ) -> Self {
        let outcome = if acceptance.all { "pass" } else { "fail" }.to_string();
        let failure_reasons = acceptance.failure_reasons.clone();
        Self {
            schema: "ramharness.mxc-probe.c05.v1".to_string(),
            probe_version: env!("CARGO_PKG_VERSION").to_string(),
            mxc_sdk_version: crate::probe::MXC_SDK_VERSION.to_string(),
            started_unix_ms,
            elapsed_ms,
            host,
            platform_support,
            available_backends,
            capability_probe_ms,
            selected,
            policy,
            steps,
            acceptance,
            outcome,
            failure_reasons,
            evidence: EvidenceReport {
                report_path: None,
                raw_denial_documents: Vec::new(),
            },
        }
    }
}
