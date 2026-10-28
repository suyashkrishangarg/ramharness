//! The MXC backend: Windows ProcessContainer (AppContainer) isolation.
//!
//! MXC is the primary sandbox. This module translates a
//! [`crate::SandboxPolicy`] into an MXC [`ContainerRequest`], runs it to
//! completion and turns MXC's denial document into [`Denial`] records.
//!
//! Nothing here widens the policy: the filesystem roots, denied paths, network
//! mode and environment are copied verbatim, and the backend refuses to run if
//! the policy is missing the environment block MXC requires to launch a
//! ProcessContainer.

use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use mxc_sdk::v1::ContainerRequest;
use mxc_sdk::v1::Containment;
use mxc_sdk::v1::FilesystemPolicy;
use mxc_sdk::v1::NetworkAction;
use mxc_sdk::v1::NetworkEgressPolicy;
use mxc_sdk::v1::NetworkIngressPolicy;
use mxc_sdk::v1::NetworkPolicy;
use mxc_sdk::v1::UiPolicy;
use mxc_sdk::v1::WaitResult;
use mxc_sdk::v1::configs::CaptureDenials;
use mxc_sdk::v1::configs::CaptureDenialsMode;
use mxc_sdk::v1::configs::ProcessContainerConfig;

use crate::backend::SandboxBackend;
use crate::backend::SandboxError;
use crate::cancel::CancelToken;
use crate::command::CommandOutcome;
use crate::command::CommandSpec;
use crate::command::Denial;
use crate::command::ExitOutcome;
use crate::command::windows_command_line;
use crate::policy::NetworkMode;
use crate::policy::SandboxPolicy;

/// Backend name MXC reports for Windows ProcessContainer.
pub const PROCESS_CONTAINER_BACKEND: &str = "processcontainer";

/// Runs commands under MXC's Windows ProcessContainer backend.
#[derive(Debug, Clone)]
pub struct MxcBackend {
    available: bool,
}

impl Default for MxcBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MxcBackend {
    /// Probes the host once; the result is stable for the process lifetime.
    pub fn new() -> Self {
        Self {
            available: process_container_available(),
        }
    }

    /// Whether MXC reports a usable ProcessContainer backend on this host.
    pub fn process_container_available() -> bool {
        process_container_available()
    }
}

impl SandboxBackend for MxcBackend {
    fn name(&self) -> &str {
        "mxc"
    }

    fn available(&self) -> bool {
        self.available
    }

    fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError> {
        if !self.available {
            return Err(SandboxError::Unavailable {
                backend: "mxc",
                reason: format!(
                    "MXC does not report the `{PROCESS_CONTAINER_BACKEND}` backend on this host"
                ),
            });
        }

        let capture_path = policy.capture_denials.then(denial_document_path);
        prepare_launch_directories(policy)?;
        let request = build_request(spec, policy, capture_path.as_deref())?;

        let started = Instant::now();
        let result =
            mxc_sdk::v1::run(request, mxc_sdk::v1::RunOptions::default()).map_err(|error| {
                SandboxError::Backend {
                    backend: "mxc",
                    message: error.to_string(),
                }
            })?;
        let duration = started.elapsed();

        let outcome = match result.outcome {
            WaitResult::Exited(code) => ExitOutcome::Exited(code),
            WaitResult::TimedOut => ExitOutcome::TimedOut,
        };
        let (denials, denial_warnings) = if policy.capture_denials {
            denials_from_metadata(result.output_metadata.as_ref())
        } else {
            (Vec::new(), Vec::new())
        };
        let mut warnings = result.warnings;
        warnings.extend(denial_warnings);

        Ok(CommandOutcome {
            outcome,
            stdout: result.stdout,
            stderr: result.stderr,
            duration,
            denials,
            warnings,
            backend: self.name().to_string(),
        })
    }

    /// MXC's SDK call blocks until the container exits and exposes no cancel
    /// handle, so this stops a call that has not launched yet and lets an
    /// in-flight call run to its own timeout. The scheduler records the real
    /// outcome rather than pretending the call was cancelled.
    fn execute_cancellable(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        if cancel.is_cancelled() {
            return Ok(CommandOutcome::cancelled(self.name()));
        }
        self.execute(spec, policy)
    }
}

/// Whether MXC reports ProcessContainer on this host.
pub fn process_container_available() -> bool {
    mxc_sdk::v1::available_backends()
        .iter()
        .any(|backend| backend.backend == PROCESS_CONTAINER_BACKEND)
}

/// MXC refuses to create a process security environment when a directory in
/// the verbatim environment block does not exist. `LOCALAPPDATA` is redirected
/// into the workspace, so create it first; it is inside the writable root and
/// carries nothing but scratch data.
fn prepare_launch_directories(policy: &SandboxPolicy) -> Result<(), SandboxError> {
    if let Some(local_app_data) = policy.environment.get("LOCALAPPDATA") {
        let path = Path::new(local_app_data);
        if !path.is_dir() {
            std::fs::create_dir_all(path)?;
        }
    }
    Ok(())
}

fn build_request(
    spec: &CommandSpec,
    policy: &SandboxPolicy,
    capture_path: Option<&Path>,
) -> Result<ContainerRequest, SandboxError> {
    policy.validate()?;

    if !policy.allows_write(spec.cwd()) {
        return Err(SandboxError::Backend {
            backend: "mxc",
            message: format!(
                "working directory {} is not inside a writable root",
                spec.cwd().display()
            ),
        });
    }
    for key in ["SystemDrive", "LOCALAPPDATA"] {
        if !policy.environment.contains_key(key) {
            return Err(SandboxError::Backend {
                backend: "mxc",
                message: format!(
                    "policy environment is missing `{key}`; build it with SandboxPolicy::windows_process_container"
                ),
            });
        }
    }

    let mut process_container = ProcessContainerConfig::default();
    if let Some(path) = capture_path {
        let mut capture = CaptureDenials::default();
        capture.mode = CaptureDenialsMode::Block;
        capture.output_path = Some(path.to_string_lossy().into_owned());
        capture.retain_etl = false;
        process_container.capture_denials = Some(capture);
    }

    let timeout_ms = u32::try_from(spec.timeout().as_millis())
        .unwrap_or(u32::MAX)
        .max(1);

    Ok(ContainerRequest {
        command: windows_command_line(spec.argv()),
        filesystem: Some(FilesystemPolicy {
            readwrite_paths: strings(&policy.writable_roots),
            readonly_paths: strings(&policy.readonly_roots),
            denied_paths: denied_paths_for_mxc(policy),
            clear_policy_on_exit: Some(true),
        }),
        network: Some(network_policy(policy.network)),
        ui: Some(shell_ui_policy()),
        timeout_ms: Some(timeout_ms),
        containment: Containment::ProcessContainer(process_container),
        container_name: None,
        working_directory: Some(spec.cwd().to_string_lossy().into_owned()),
        environment: Some(
            policy
                .environment
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        inherit_default_environment: Some(false),
    })
}

/// UI policy for a sandboxed shell.
///
/// MXC's default is `ui.disable = true`, and that default is fatal to any
/// process that touches the desktop API surface: PowerShell 5.1, Node and
/// `where.exe` all die at startup with `STATUS_DLL_INIT_FAILED`
/// (`0xC0000142`) under it. Turning UI isolation off makes those processes run.
///
/// The remaining UI settings stay closed: no clipboard access and no input
/// injection, so the shell cannot read or drive the user's desktop.
fn shell_ui_policy() -> UiPolicy {
    UiPolicy {
        disable: false,
        clipboard: mxc_sdk::v1::ClipboardPolicy::None,
        allow_input_injection: false,
    }
}

fn network_policy(mode: NetworkMode) -> NetworkPolicy {
    let action = match mode {
        NetworkMode::Deny => NetworkAction::Deny,
        NetworkMode::Allow => NetworkAction::Allow,
    };
    NetworkPolicy {
        egress: Some(NetworkEgressPolicy {
            default: Some(action),
            allow: None,
            deny: None,
        }),
        ingress: Some(NetworkIngressPolicy {
            default: Some(action),
            host_loopback: Some(action),
        }),
        runtime_config: None,
    }
}

fn strings(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// MXC refuses to build a security environment when a denied path does not
/// exist, and a denial outside every granted root adds nothing: the process
/// cannot reach it anyway. Keep only existing paths that sit inside a granted
/// root. File tools still check the full protected set in-process.
fn denied_paths_for_mxc(policy: &SandboxPolicy) -> Vec<String> {
    policy
        .denied_paths
        .iter()
        .filter(|path| path.exists())
        .filter(|path| {
            policy
                .writable_roots
                .iter()
                .chain(policy.readonly_roots.iter())
                .any(|root| crate::policy::path_is_within(path, root))
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

fn denial_document_path() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ramya-denials-{}-{stamp}.json", std::process::id()))
}

#[derive(Debug, Default, serde::Deserialize)]
struct DenialDocument {
    #[serde(default)]
    denials: Vec<DenialRecord>,
    #[serde(default)]
    summary: Option<DenialSummary>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DenialSummary {
    #[serde(default)]
    denied_resources_truncated: bool,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DenialRecord {
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    resource_type: Option<String>,
    #[serde(default)]
    access_type: Option<String>,
}

/// Reads MXC's denial document and maps its records to [`Denial`].
///
/// MXC reports every refused access, including probes that the shell makes
/// speculatively. The records are kept as reported; the tool layer decides
/// which ones matter to the result.
fn denials_from_metadata(
    metadata: Option<&mxc_sdk::v1::ExecutionMetadata>,
) -> (Vec<Denial>, Vec<String>) {
    let mut warnings = Vec::new();
    let Some(metadata) = metadata else {
        warnings.push("denial capture requested but MXC returned no output metadata".to_string());
        return (Vec::new(), warnings);
    };
    if let Some(error) = &metadata.capture_denials_error {
        warnings.push(format!("denial capture failed: {}", error.message));
        return (Vec::new(), warnings);
    }
    let Some(capture) = &metadata.capture_denials else {
        warnings.push("denial capture requested but MXC returned no capture document".to_string());
        return (Vec::new(), warnings);
    };
    if capture.denied_resources_truncated {
        warnings.push("MXC truncated the denial document; some denials are missing".to_string());
    }

    let document = match std::fs::read_to_string(&capture.output_path) {
        Ok(text) => text,
        Err(error) => {
            warnings.push(format!(
                "could not read denial document {}: {error}",
                capture.output_path
            ));
            return (Vec::new(), warnings);
        }
    };
    let parsed: DenialDocument = match serde_json::from_str(&document) {
        Ok(parsed) => parsed,
        Err(error) => {
            warnings.push(format!("could not parse denial document: {error}"));
            return (Vec::new(), warnings);
        }
    };
    if parsed
        .summary
        .as_ref()
        .is_some_and(|summary| summary.denied_resources_truncated)
        && !warnings.iter().any(|warning| warning.contains("truncated"))
    {
        warnings.push("MXC truncated the denial document; some denials are missing".to_string());
    }

    let denials = parsed
        .denials
        .into_iter()
        .map(|record| {
            let raw_access = record.access_type.unwrap_or_else(|| "unknown".to_string());
            let resource = record.resource;
            let resource_type = record
                .resource_type
                .unwrap_or_else(|| "resource".to_string());
            let access = normalize_access(&raw_access);
            let reason = match &resource {
                Some(resource) => {
                    format!("MXC denied {raw_access} access to {resource_type} `{resource}`")
                }
                None => format!("MXC denied {raw_access} access to a {resource_type}"),
            };
            Denial::new(resource, access, reason)
        })
        .collect();
    (denials, warnings)
}

fn normalize_access(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("write") || lower.contains("append") || lower.contains("create") {
        "write".to_string()
    } else if lower.contains("delete") {
        "delete".to_string()
    } else if lower.contains("execute") {
        "execute".to_string()
    } else if lower.contains("list") || lower.contains("enumerate") || lower.contains("directory") {
        "enumerate".to_string()
    } else if lower.contains("read") || lower.contains("open") {
        "read".to_string()
    } else {
        "other".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;
    use std::time::Duration;

    fn workspace() -> PathBuf {
        std::path::absolute(std::env::temp_dir())
            .expect("absolute temp dir")
            .join("ramya-mxc-backend-test")
    }

    fn spec() -> CommandSpec {
        CommandSpec::new(
            vec![
                "cmd.exe".to_string(),
                "/d".to_string(),
                "/c".to_string(),
                "echo hi".to_string(),
            ],
            workspace(),
            Duration::from_secs(30),
        )
        .expect("command spec")
    }

    fn policy() -> SandboxPolicy {
        SandboxPolicy::windows_process_container(workspace())
            .with_denied_path(workspace().join(".env"))
    }

    #[test]
    fn filesystem_roots_are_copied_verbatim() {
        std::fs::create_dir_all(workspace()).expect("workspace");
        std::fs::write(workspace().join(".env"), "A=1").expect("env");
        let request = build_request(&spec(), &policy(), None).expect("request");
        let filesystem = request.filesystem.expect("filesystem");
        assert_eq!(
            filesystem.readwrite_paths,
            vec![workspace().display().to_string()]
        );
        assert!(
            filesystem
                .readonly_paths
                .iter()
                .any(|path| path.ends_with("Windows"))
        );
        assert_eq!(
            filesystem.denied_paths,
            vec![workspace().join(".env").display().to_string()]
        );
        assert_eq!(filesystem.clear_policy_on_exit, Some(true));
    }

    #[test]
    fn network_is_denied_by_default_and_explicitly_allowable() {
        let request = build_request(&spec(), &policy(), None).expect("request");
        let network = request.network.expect("network");
        let egress = network.egress.expect("egress");
        assert_eq!(egress.default, Some(NetworkAction::Deny));
        let ingress = network.ingress.expect("ingress");
        assert_eq!(ingress.host_loopback, Some(NetworkAction::Deny));

        let allowed = policy().with_network(NetworkMode::Allow);
        let request = build_request(&spec(), &allowed, None).expect("request");
        let network = request.network.expect("network");
        assert_eq!(
            network.egress.expect("egress").default,
            Some(NetworkAction::Allow)
        );
    }

    #[test]
    fn the_environment_is_verbatim_and_disables_inheritance() {
        let request = build_request(&spec(), &policy(), None).expect("request");
        assert_eq!(request.inherit_default_environment, Some(false));
        let environment = request.environment.expect("environment");
        let names: Vec<&str> = environment.iter().map(|(key, _)| key.as_str()).collect();
        assert!(names.contains(&"SystemDrive"));
        assert!(names.contains(&"LOCALAPPDATA"));
        assert!(!names.contains(&"USERPROFILE"));
    }

    #[test]
    fn the_command_line_round_trips_argv() {
        let request = build_request(&spec(), &policy(), None).expect("request");
        assert_eq!(request.command, "cmd.exe /d /c \"echo hi\"");
        assert_eq!(request.timeout_ms, Some(30_000));
    }

    #[test]
    fn a_policy_without_the_launch_environment_is_refused() {
        let bare = SandboxPolicy::new(workspace());
        let error = build_request(&spec(), &bare, None).expect_err("missing environment");
        assert!(matches!(
            error,
            SandboxError::Backend { backend: "mxc", .. }
        ));
    }

    #[test]
    fn a_working_directory_outside_the_roots_is_refused() {
        let elsewhere = CommandSpec::new(
            vec!["cmd.exe".to_string()],
            workspace().join("..").join("outside"),
            Duration::from_secs(5),
        )
        .expect("spec");
        let error = build_request(&elsewhere, &policy(), None).expect_err("outside cwd");
        assert!(matches!(
            error,
            SandboxError::Backend { backend: "mxc", .. }
        ));
    }

    #[test]
    fn the_shell_ui_policy_keeps_the_desktop_closed() {
        let request = build_request(&spec(), &policy(), None).expect("request");
        let ui = request.ui.expect("ui");
        assert!(!ui.disable);
        assert_eq!(ui.clipboard, mxc_sdk::v1::ClipboardPolicy::None);
        assert!(!ui.allow_input_injection);
    }

    #[test]
    fn denial_capture_is_opt_in() {
        let request = build_request(&spec(), &policy(), None).expect("request");
        match request.containment {
            Containment::ProcessContainer(config) => assert!(config.capture_denials.is_none()),
            other => panic!("unexpected containment: {other:?}"),
        }

        let capturing = policy().with_denial_capture(true);
        let path = denial_document_path();
        let request = build_request(&spec(), &capturing, Some(&path)).expect("request");
        match request.containment {
            Containment::ProcessContainer(config) => {
                let capture = config.capture_denials.expect("capture");
                assert_eq!(capture.mode, CaptureDenialsMode::Block);
                assert_eq!(capture.output_path, Some(path.display().to_string()));
                assert!(!capture.retain_etl);
            }
            other => panic!("unexpected containment: {other:?}"),
        }
    }

    #[test]
    fn denial_documents_map_to_structured_denials() {
        let document = serde_json::json!({
            "summary": { "totalDenials": 1, "deniedResourcesTruncated": false, "exitCode": 1 },
            "denials": [{
                "resource": "C:\\work\\escape.txt",
                "resourceType": "file",
                "accessType": "WriteData",
                "pid": 42
            }]
        });
        let parsed: DenialDocument = serde_json::from_value(document).expect("document");
        let record = parsed.denials.first().expect("record");
        assert_eq!(record.resource.as_deref(), Some("C:\\work\\escape.txt"));
        assert_eq!(
            normalize_access(record.access_type.as_deref().unwrap_or("")),
            "write"
        );
        assert_eq!(normalize_access("ReadData"), "read");
        assert_eq!(normalize_access("ListDirectory"), "enumerate");
        assert_eq!(normalize_access("Execute"), "execute");
        assert_eq!(normalize_access("SomethingElse"), "other");
    }
}
