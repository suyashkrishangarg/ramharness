//! Policy construction, capability selection and evidence evaluation.
//!
//! Everything in this module is pure so it can be unit-tested without a live
//! MXC host. The binary in `main.rs` performs the actual sandboxed runs.

use std::path::{Path, PathBuf};

use mxc_sdk::v1::configs::{CaptureDenials, CaptureDenialsMode, ProcessContainerConfig};
use mxc_sdk::v1::{
    self, AvailableBackend, ContainerRequest, Containment, FilesystemPolicy, NetworkAction,
    NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy, UiPolicy,
};

use crate::report::{AcceptanceReport, DenialReport, PolicyReport, SelectedBackend};

/// Version this probe was built and run against.
pub const MXC_SDK_VERSION: &str = "1.0.1";

/// JSON `containment` name MXC reports for the Windows backend.
pub const PROCESS_CONTAINER_BACKEND: &str = "processcontainer";

/// Default per-step execution timeout.
pub const STEP_TIMEOUT_MS: u32 = 30_000;

/// Maximum denials copied into the report sample.
const SAMPLE_LIMIT: usize = 25;

/// Inputs shared by every step.
#[derive(Debug, Clone)]
pub struct PolicyInputs {
    pub writable_root: PathBuf,
    pub readonly_root: PathBuf,
    pub system_root: PathBuf,
    pub capture_output: Option<PathBuf>,
}

/// Build the single request used by a probe step.
///
/// The policy is deliberately minimal: the system root is read-only so
/// `cmd.exe` and its DLLs can load, the temp root is the only writable path,
/// and network egress, ingress and host loopback are all denied.
pub fn build_request(command: &str, inputs: &PolicyInputs) -> ContainerRequest {
    let mut capture = None;
    if let Some(path) = &inputs.capture_output {
        let mut config = CaptureDenials::default();
        config.mode = CaptureDenialsMode::Block;
        config.output_path = Some(path.to_string_lossy().into_owned());
        config.retain_etl = false;
        capture = Some(config);
    }

    let mut process_container = ProcessContainerConfig::default();
    process_container.capture_denials = capture;

    ContainerRequest {
        command: command.to_string(),
        filesystem: Some(FilesystemPolicy {
            readwrite_paths: vec![path_string(&inputs.writable_root)],
            readonly_paths: vec![
                path_string(&inputs.system_root),
                path_string(&inputs.readonly_root),
            ],
            denied_paths: Vec::new(),
            clear_policy_on_exit: Some(true),
        }),
        network: Some(NetworkPolicy {
            egress: Some(NetworkEgressPolicy {
                default: Some(NetworkAction::Deny),
                allow: None,
                deny: None,
            }),
            ingress: Some(NetworkIngressPolicy {
                default: Some(NetworkAction::Deny),
                host_loopback: Some(NetworkAction::Deny),
            }),
            runtime_config: None,
        }),
        ui: Some(UiPolicy::default()),
        timeout_ms: Some(STEP_TIMEOUT_MS),
        containment: Containment::ProcessContainer(process_container),
        container_name: None,
        working_directory: Some(path_string(&inputs.writable_root)),
        environment: Some(child_environment(inputs)),
        inherit_default_environment: Some(false),
    }
}

/// A verbatim child environment: no user-profile block, no inherited secrets.
pub fn child_environment(inputs: &PolicyInputs) -> Vec<(String, String)> {
    let system_root = path_string(&inputs.system_root);
    let system32 = format!("{system_root}\\System32");
    vec![
        ("SystemRoot".to_string(), system_root.clone()),
        ("SystemDrive".to_string(), "C:".to_string()),
        ("windir".to_string(), system_root.clone()),
        ("PATH".to_string(), format!("{system32};{system_root}")),
        ("COMSPEC".to_string(), format!("{system32}\\cmd.exe")),
        ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string()),
        ("TEMP".to_string(), path_string(&inputs.writable_root)),
        ("TMP".to_string(), path_string(&inputs.writable_root)),
        (
            "LOCALAPPDATA".to_string(),
            path_string(&inputs.writable_root.join("localappdata")),
        ),
    ]
}

/// The command line for a `cmd.exe /d /c` step.
pub fn cmd_command(shell: &Path, script: &str) -> String {
    format!("\"{}\" /d /c {script}", shell.display())
}

/// The shell path below the system root.
pub fn cmd_path(system_root: &Path) -> PathBuf {
    system_root.join("System32").join("cmd.exe")
}

/// Pick the ProcessContainer entry from `available_backends()`.
pub fn select_backend(backends: &[AvailableBackend]) -> SelectedBackend {
    match backends
        .iter()
        .find(|backend| backend.backend == PROCESS_CONTAINER_BACKEND)
    {
        Some(backend) => {
            let capabilities = capability_names(backend);
            SelectedBackend {
                backend: backend.backend.clone(),
                tier: backend.tier.clone(),
                capture_denials: capabilities
                    .iter()
                    .any(|capability| capability == "captureDenials"),
                capabilities,
                warnings: backend.warnings.clone(),
                reason: None,
            }
        }
        None => SelectedBackend {
            backend: PROCESS_CONTAINER_BACKEND.to_string(),
            tier: None,
            capabilities: Vec::new(),
            capture_denials: false,
            warnings: Vec::new(),
            reason: Some(
                "available_backends() did not report a processcontainer backend".to_string(),
            ),
        },
    }
}

/// Serialise each capability exactly as the SDK reports it.
pub fn capability_names(backend: &AvailableBackend) -> Vec<String> {
    backend
        .capabilities
        .iter()
        .filter_map(|capability| serde_json::to_value(capability).ok())
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// The policy summary recorded once in the report.
pub fn policy_report(inputs: &PolicyInputs) -> PolicyReport {
    PolicyReport {
        containment: "processContainer".to_string(),
        writable_paths: vec![path_string(&inputs.writable_root)],
        readonly_paths: vec![
            path_string(&inputs.system_root),
            path_string(&inputs.readonly_root),
        ],
        denied_paths: Vec::new(),
        working_directory: path_string(&inputs.writable_root),
        network_egress_default: "deny".to_string(),
        network_ingress_default: "deny".to_string(),
        network_host_loopback: "deny".to_string(),
        ui_disabled: true,
        environment_keys: child_environment(inputs)
            .into_iter()
            .map(|(key, _)| key)
            .collect(),
    }
}

/// Whether a request built from `inputs` denies every network direction.
pub fn network_is_deny_by_default(inputs: &PolicyInputs) -> bool {
    let request = build_request("", inputs);
    let Some(network) = request.network.as_ref() else {
        return false;
    };
    let egress_denied =
        network.egress.as_ref().and_then(|egress| egress.default) == Some(NetworkAction::Deny);
    let ingress_denied = network.ingress.as_ref().is_some_and(|ingress| {
        ingress.default == Some(NetworkAction::Deny)
            && ingress.host_loopback == Some(NetworkAction::Deny)
    });
    egress_denied && ingress_denied
}

/// Run a request through the SDK and return the captured result.
pub fn run(request: ContainerRequest) -> Result<v1::ExecutionResult, v1::Error> {
    v1::run(request, v1::RunOptions::default())
}

/// Structured information extracted from one captureDenials document.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DenialMatch {
    pub matching: Vec<DenialReport>,
    pub scope: Vec<DenialReport>,
    pub sample: Vec<DenialReport>,
    pub total: Option<usize>,
    pub truncated: Option<bool>,
    pub summary_exit_code: Option<i32>,
    pub document_error: Option<String>,
}

impl DenialMatch {
    /// A write denial was recorded against the exact target file.
    pub fn has_matching_write(&self) -> bool {
        self.matching
            .iter()
            .any(|denial| denial.access_type == "write")
    }

    /// Any denial was recorded against the target file or its containing scope.
    pub fn has_any_denial(&self) -> bool {
        !self.matching.is_empty() || !self.scope.is_empty()
    }
}

/// Parse a denials document and collect the records relevant to `target`.
///
/// `scope` is the containing directory the probe expects a denial on when the
/// kernel denies directory traversal before the file itself.
pub fn evaluate_denial_document(
    document: &serde_json::Value,
    target: &Path,
    scope: &Path,
) -> DenialMatch {
    let mut result = DenialMatch::default();

    let Some(summary) = document.get("summary") else {
        result.document_error = Some("denials document has no summary".to_string());
        return result;
    };
    result.total = summary
        .get("totalDenials")
        .and_then(serde_json::Value::as_u64)
        .map(|value| usize::try_from(value).unwrap_or(usize::MAX));
    result.truncated = summary
        .get("deniedResourcesTruncated")
        .and_then(serde_json::Value::as_bool);
    result.summary_exit_code = summary
        .get("exitCode")
        .and_then(serde_json::Value::as_i64)
        .and_then(|value| i32::try_from(value).ok());

    let Some(denials) = document
        .get("denials")
        .and_then(serde_json::Value::as_array)
    else {
        result.document_error = Some("denials document has no denials array".to_string());
        return result;
    };

    for denial in denials {
        let Some(record) = denial_report(denial) else {
            continue;
        };
        if same_path(&record.resource, target) {
            result.matching.push(record.clone());
        }
        if same_path(&record.resource, scope) || path_is_within(&record.resource, scope) {
            result.scope.push(record.clone());
        }
        if result.sample.len() < SAMPLE_LIMIT {
            result.sample.push(record);
        }
    }

    result
}

fn denial_report(value: &serde_json::Value) -> Option<DenialReport> {
    Some(DenialReport {
        resource: value.get("resource")?.as_str()?.to_string(),
        resource_type: value
            .get("resourceType")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        access_type: value
            .get("accessType")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        pid: value
            .get("pid")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
    })
}

/// Case-insensitive Windows path comparison with optional `\\?\` prefixes and
/// either separator.
pub fn same_path(left: &str, right: &Path) -> bool {
    normalize_path(left) == normalize_path(&path_string(right))
}

/// Whether `candidate` is `scope` or below it.
pub fn path_is_within(candidate: &str, scope: &Path) -> bool {
    let candidate = normalize_path(candidate);
    let scope = normalize_path(&path_string(scope));
    candidate == scope || candidate.starts_with(&format!("{scope}\\"))
}

fn normalize_path(value: &str) -> String {
    let trimmed = value.trim().trim_end_matches(['\\', '/']);
    let without_prefix = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    without_prefix.replace('/', "\\").to_ascii_lowercase()
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Inputs to the acceptance matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptanceInputs {
    pub processcontainer_selected: bool,
    pub network_deny_by_default: bool,
    pub echo_ok: bool,
    pub write_root_allowed: bool,
    pub readonly_write_denied: bool,
    pub outside_write_denied: bool,
    pub structured_violation: bool,
    pub no_admin_elevation: bool,
}

/// Evaluate every C0.5 acceptance item and explain each failure.
pub fn evaluate_acceptance(inputs: AcceptanceInputs) -> AcceptanceReport {
    let mut reasons = Vec::new();
    if !inputs.processcontainer_selected {
        reasons.push("processcontainer was not selected".to_string());
    }
    if !inputs.network_deny_by_default {
        reasons.push("network policy is not deny by default".to_string());
    }
    if !inputs.echo_ok {
        reasons.push("cmd.exe /c echo hello did not succeed under the policy".to_string());
    }
    if !inputs.write_root_allowed {
        reasons.push("a write inside the writable root did not succeed".to_string());
    }
    if !inputs.readonly_write_denied {
        reasons.push("a write to the read-only root was not denied with evidence".to_string());
    }
    if !inputs.outside_write_denied {
        reasons.push("a write outside the writable root was not denied with evidence".to_string());
    }
    if !inputs.structured_violation {
        reasons.push("no structured write violation was captured".to_string());
    }
    if !inputs.no_admin_elevation {
        reasons.push("the probe process is elevated or elevation is unknown".to_string());
    }

    AcceptanceReport {
        processcontainer_selected: inputs.processcontainer_selected,
        write_root_allowed: inputs.write_root_allowed,
        readonly_write_denied: inputs.readonly_write_denied,
        outside_write_denied: inputs.outside_write_denied,
        structured_violation: inputs.structured_violation,
        no_admin_elevation: inputs.no_admin_elevation,
        network_deny_by_default: inputs.network_deny_by_default,
        all: reasons.is_empty(),
        failure_reasons: reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mxc_sdk::v1::{AvailableBackend, Containment};
    use serde_json::json;

    fn inputs() -> PolicyInputs {
        PolicyInputs {
            writable_root: PathBuf::from(r"C:\probe\root"),
            readonly_root: PathBuf::from(r"C:\probe\readonly"),
            system_root: PathBuf::from(r"C:\Windows"),
            capture_output: None,
        }
    }

    #[test]
    fn request_selects_explicit_processcontainer() {
        let request = build_request("cmd.exe /d /c echo hello", &inputs());
        assert!(matches!(
            request.containment,
            Containment::ProcessContainer(_)
        ));
    }

    #[test]
    fn request_denies_network_in_every_direction() {
        let request = build_request("cmd.exe /d /c echo hello", &inputs());
        let network = request.network.expect("network policy");
        let egress = network.egress.expect("egress policy");
        let ingress = network.ingress.expect("ingress policy");
        assert_eq!(egress.default, Some(NetworkAction::Deny));
        assert_eq!(ingress.default, Some(NetworkAction::Deny));
        assert_eq!(ingress.host_loopback, Some(NetworkAction::Deny));
        assert_eq!(egress.allow, None);
        assert_eq!(egress.deny, None);
        assert!(network_is_deny_by_default(&inputs()));
    }

    #[test]
    fn request_grants_only_the_write_root_and_system_reads() {
        let request = build_request("cmd.exe /d /c echo hello", &inputs());
        let filesystem = request.filesystem.expect("filesystem policy");
        assert_eq!(
            filesystem.readwrite_paths,
            vec![r"C:\probe\root".to_string()]
        );
        assert_eq!(
            filesystem.readonly_paths,
            vec![r"C:\Windows".to_string(), r"C:\probe\readonly".to_string()]
        );
        assert!(filesystem.denied_paths.is_empty());
    }

    #[test]
    fn capture_is_opt_in_per_step() {
        let request = build_request("cmd.exe /d /c echo hello", &inputs());
        let Containment::ProcessContainer(config) = request.containment else {
            panic!("expected processcontainer containment");
        };
        assert!(config.capture_denials.is_none());

        let mut captured = inputs();
        captured.capture_output = Some(PathBuf::from(r"C:\probe\root\capture\denials.json"));
        let request = build_request("cmd.exe /d /c echo hello", &captured);
        let Containment::ProcessContainer(config) = request.containment else {
            panic!("expected processcontainer containment");
        };
        let capture = config.capture_denials.expect("capture config");
        assert_eq!(capture.mode, CaptureDenialsMode::Block);
        assert_eq!(
            capture.output_path,
            Some(r"C:\probe\root\capture\denials.json".to_string())
        );
        assert!(!capture.retain_etl);
    }

    #[test]
    fn child_environment_does_not_inherit_the_parent() {
        let request = build_request("cmd.exe /d /c echo hello", &inputs());
        assert_eq!(request.inherit_default_environment, Some(false));
        let environment = request.environment.expect("explicit environment");
        assert!(!environment.iter().any(|(key, _)| key == "USERPROFILE"));
        assert!(environment.iter().any(|(key, _)| key == "SystemRoot"));
    }

    #[test]
    fn selects_the_reported_processcontainer_backend() {
        let backends = vec![AvailableBackend {
            backend: "processcontainer".to_string(),
            tier: Some("base-container".to_string()),
            capabilities: vec![
                mxc_sdk::v1::BackendCapability::CaptureDenials,
                mxc_sdk::v1::BackendCapability::FilesystemDeniedPaths,
            ],
            warnings: Vec::new(),
        }];
        let selected = select_backend(&backends);
        assert_eq!(selected.backend, "processcontainer");
        assert_eq!(selected.tier.as_deref(), Some("base-container"));
        assert!(selected.capture_denials);
        assert!(selected.reason.is_none());
    }

    #[test]
    fn missing_backend_records_a_precise_reason() {
        let selected = select_backend(&[]);
        assert!(!selected.capture_denials);
        assert!(selected.reason.is_some());
    }

    #[test]
    fn denial_document_finds_the_exact_write() {
        let document = json!({
            "denials": [
                {
                    "resource": r"C:\probe\readonly\blocked.txt",
                    "resourceType": "file",
                    "accessType": "write",
                    "pid": 42,
                    "filetime": "1"
                }
            ],
            "summary": {
                "exitCode": 1,
                "totalDenials": 1,
                "deniedResourcesTruncated": false
            }
        });
        let found = evaluate_denial_document(
            &document,
            Path::new(r"C:\probe\readonly\blocked.txt"),
            Path::new(r"C:\probe\readonly"),
        );
        assert!(found.has_matching_write());
        assert!(found.has_any_denial());
        assert_eq!(found.total, Some(1));
        assert_eq!(found.summary_exit_code, Some(1));
    }

    #[test]
    fn denial_document_is_not_confused_by_another_write() {
        let document = json!({
            "denials": [
                {
                    "resource": r"C:\probe\root\allowed.txt",
                    "resourceType": "file",
                    "accessType": "write",
                    "pid": 42,
                    "filetime": "1"
                }
            ],
            "summary": {
                "exitCode": 0,
                "totalDenials": 1,
                "deniedResourcesTruncated": false
            }
        });
        let found = evaluate_denial_document(
            &document,
            Path::new(r"C:\probe\outside\denied.txt"),
            Path::new(r"C:\probe\outside"),
        );
        assert!(!found.has_matching_write());
        assert!(!found.has_any_denial());
    }

    #[test]
    fn path_matching_is_case_insensitive_and_accepts_verbatim_prefixes() {
        assert!(same_path(
            r"\\?\C:\PROBE\ROOT\allowed.txt",
            Path::new(r"c:\probe\root\allowed.txt")
        ));
        assert!(path_is_within(
            r"C:\Probe\Outside\denied.txt",
            Path::new(r"c:\probe\outside")
        ));
        assert!(!path_is_within(
            r"C:\Probe\Outside-other\denied.txt",
            Path::new(r"c:\probe\outside")
        ));
    }

    #[test]
    fn acceptance_requires_every_item() {
        let passing = AcceptanceInputs {
            processcontainer_selected: true,
            network_deny_by_default: true,
            echo_ok: true,
            write_root_allowed: true,
            readonly_write_denied: true,
            outside_write_denied: true,
            structured_violation: true,
            no_admin_elevation: true,
        };
        assert!(evaluate_acceptance(passing).all);

        let failing = AcceptanceInputs {
            structured_violation: false,
            ..passing
        };
        let report = evaluate_acceptance(failing);
        assert!(!report.all);
        assert!(
            report
                .failure_reasons
                .iter()
                .any(|reason| reason.contains("structured write violation"))
        );
    }

    #[test]
    fn unknown_elevation_is_not_accepted() {
        let report = evaluate_acceptance(AcceptanceInputs {
            processcontainer_selected: true,
            network_deny_by_default: true,
            echo_ok: true,
            write_root_allowed: true,
            readonly_write_denied: true,
            outside_write_denied: true,
            structured_violation: true,
            no_admin_elevation: false,
        });
        assert!(!report.all);
        assert!(
            report
                .failure_reasons
                .iter()
                .any(|reason| reason.contains("elevated or elevation is unknown"))
        );
    }
}
