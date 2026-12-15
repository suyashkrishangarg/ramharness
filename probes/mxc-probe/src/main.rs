//! C0.5 probe for the MXC ProcessContainer sandbox.
//!
//! Run with no elevation. The probe creates an isolated temp tree, runs four
//! contained commands, records timings and SDK errors, captures the structured
//! denial document for the denied writes, and writes a JSON evidence report.

mod probe;
mod report;
mod win;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mxc_sdk::v1;

use report::{CaptureReport, HostCheck, HostReport, MxcErrorReport, Report, StepReport};

const DEFAULT_REPORT: &str = r"evidence\c05-mxc-probe.json";
const ALLOWED_MARKER: &str = "write-root-ok";
const READONLY_ORIGINAL: &str = "original-readonly";
const OUTSIDE_ORIGINAL: &str = "original-outside";

#[derive(Debug, thiserror::Error)]
enum ProbeError {
    #[error("argument error: {0}")]
    Args(String),
    #[error("I/O error for {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("MXC error: {0}")]
    Mxc(#[from] v1::Error),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug)]
struct Args {
    out: PathBuf,
    keep: bool,
}

enum ParsedArgs {
    Run(Args),
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expectation<'a> {
    Echo,
    Allowed {
        marker: &'a str,
    },
    Denied {
        original: &'a str,
        require_write: bool,
    },
}

struct StepSpec<'a> {
    name: &'a str,
    purpose: &'a str,
    command: String,
    capture_output: Option<PathBuf>,
    target: Option<PathBuf>,
    scope: Option<PathBuf>,
    expectation: Expectation<'a>,
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("mxc-probe: {error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<bool, ProbeError> {
    let args = match parse_args()? {
        ParsedArgs::Help => {
            print_help();
            return Ok(true);
        }
        ParsedArgs::Run(args) => args,
    };

    let started = Instant::now();
    let started_unix_ms = unix_millis();

    let elevation = win::elevation();
    let system_root = win::system_root();
    let system_drive = win::system_drive();
    let cmd = probe::cmd_path(&system_root);
    if !cmd.is_file() {
        return Err(ProbeError::Other(format!(
            "cmd.exe was not found at {}",
            cmd.display()
        )));
    }

    let temp = tempfile::Builder::new()
        .prefix("ramharness-mxc-probe-")
        .tempdir()
        .map_err(|source| ProbeError::Io {
            path: PathBuf::from("temporary probe directory"),
            source,
        })?;
    let temp_base = temp.path().to_path_buf();
    let root = temp_base.join("root");
    let capture_dir = root.join("capture");
    let readonly = temp_base.join("readonly");
    let outside = temp_base.join("outside");

    for directory in [&root, &capture_dir, &readonly, &outside] {
        create_dir_all(directory)?;
    }
    create_dir_all(&root.join("localappdata"))?;

    let allowed_target = root.join("allowed.txt");
    let readonly_target = readonly.join("readonly.txt");
    let outside_target = outside.join("outside.txt");
    write_file(&readonly_target, READONLY_ORIGINAL)?;
    write_file(&outside_target, OUTSIDE_ORIGINAL)?;

    let inputs = probe::PolicyInputs {
        writable_root: root.clone(),
        readonly_root: readonly.clone(),
        system_root: system_root.clone(),
        capture_output: None,
    };

    let capability_start = Instant::now();
    let platform = v1::platform_support();
    let backends = v1::available_backends();
    let capability_probe_ms = millis(capability_start.elapsed());
    let platform_value = serde_json::to_value(&platform)?;
    let backends_value = serde_json::to_value(&backends)?;
    let selected = probe::select_backend(&backends);

    let evidence_dir = args
        .out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let echo_spec = StepSpec {
        name: "echo-network-denied",
        purpose: "baseline cmd.exe run with network egress, ingress and loopback denied",
        command: probe::cmd_command(&cmd, "echo hello"),
        capture_output: None,
        target: None,
        scope: None,
        expectation: Expectation::Echo,
    };
    let echo = execute_step(&echo_spec, &inputs, Some(evidence_dir))?;

    let write_root_spec = StepSpec {
        name: "write-root",
        purpose: "write inside the only writable root",
        command: probe::cmd_command(
            &cmd,
            &format!("echo {ALLOWED_MARKER}> \"{}\"", allowed_target.display()),
        ),
        capture_output: None,
        target: Some(allowed_target.clone()),
        scope: Some(root.clone()),
        expectation: Expectation::Allowed {
            marker: ALLOWED_MARKER,
        },
    };
    let write_root = execute_step(&write_root_spec, &inputs, Some(evidence_dir))?;

    let readonly_capture = capture_dir.join("readonly-denials.json");
    let readonly_spec = StepSpec {
        name: "write-readonly",
        purpose: "write to a path granted read-only must be denied and captured",
        command: probe::cmd_command(
            &cmd,
            &format!("echo should-not-write> \"{}\"", readonly_target.display()),
        ),
        capture_output: Some(readonly_capture),
        target: Some(readonly_target.clone()),
        scope: Some(readonly.clone()),
        expectation: Expectation::Denied {
            original: READONLY_ORIGINAL,
            require_write: true,
        },
    };
    let write_readonly = execute_step(&readonly_spec, &inputs, Some(evidence_dir))?;

    let outside_capture = capture_dir.join("outside-denials.json");
    let outside_spec = StepSpec {
        name: "write-outside",
        purpose: "write outside every grant must be denied by default and captured",
        command: probe::cmd_command(
            &cmd,
            &format!("echo denied> \"{}\"", outside_target.display()),
        ),
        capture_output: Some(outside_capture),
        target: Some(outside_target.clone()),
        scope: Some(outside.clone()),
        expectation: Expectation::Denied {
            original: OUTSIDE_ORIGINAL,
            require_write: false,
        },
    };
    let write_outside = execute_step(&outside_spec, &inputs, Some(evidence_dir))?;

    let steps = vec![echo, write_root, write_readonly, write_outside];

    let echo_ok = find_step(&steps, "echo-network-denied").is_some_and(|step| step.ok);
    let write_root_allowed = find_step(&steps, "write-root").is_some_and(|step| step.ok);
    let readonly_write_denied = find_step(&steps, "write-readonly").is_some_and(|step| step.ok);
    let outside_write_denied = find_step(&steps, "write-outside").is_some_and(|step| step.ok);
    let structured_violation = steps.iter().any(step_has_write_denial);

    let acceptance = probe::evaluate_acceptance(probe::AcceptanceInputs {
        processcontainer_selected: selected.reason.is_none()
            && selected.backend == probe::PROCESS_CONTAINER_BACKEND,
        network_deny_by_default: probe::network_is_deny_by_default(&inputs),
        echo_ok,
        write_root_allowed,
        readonly_write_denied,
        outside_write_denied,
        structured_violation,
        no_admin_elevation: elevation.elevated == Some(false),
    });

    let host = HostReport {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        elevated: elevation.elevated,
        high_integrity: elevation.high_integrity,
        system_integrity: elevation.system_integrity,
        medium_integrity: elevation.medium_integrity,
        elevation_source: elevation.source,
        elevation_error: elevation.error,
        system_root: system_root.display().to_string(),
        system_drive,
        temp_base: temp_base.display().to_string(),
        writable_root: root.display().to_string(),
        readonly_root: readonly.display().to_string(),
        outside_root: outside.display().to_string(),
    };

    let mut report = Report::new(
        host,
        platform_value,
        backends_value,
        capability_probe_ms,
        selected.clone(),
        probe::policy_report(&inputs),
        steps,
        acceptance,
        started_unix_ms,
        millis(started.elapsed()),
    );
    report.evidence.raw_denial_documents = report
        .steps
        .iter()
        .filter_map(|step| step.capture.as_ref())
        .filter_map(|capture| capture.raw_document_file.clone())
        .collect();
    report.evidence.report_path = Some(args.out.display().to_string());

    create_dir_all(evidence_dir)?;
    let report_json = serde_json::to_string_pretty(&report)?;
    write_file(&args.out, format!("{report_json}\n"))?;

    print_summary(&report);

    if args.keep {
        let kept = temp.keep();
        println!("  temp retained: {}", kept.display());
    }

    Ok(report.acceptance.all)
}

fn execute_step(
    spec: &StepSpec<'_>,
    inputs: &probe::PolicyInputs,
    evidence_dir: Option<&Path>,
) -> Result<StepReport, ProbeError> {
    let mut step_inputs = inputs.clone();
    step_inputs.capture_output = spec.capture_output.clone();
    let request = probe::build_request(&spec.command, &step_inputs);

    let started = Instant::now();
    let result = probe::run(request);
    let duration_ms = millis(started.elapsed());

    let mut report = StepReport {
        name: spec.name.to_string(),
        purpose: spec.purpose.to_string(),
        command: spec.command.clone(),
        capture_requested: spec.capture_output.is_some(),
        duration_ms,
        outcome: "unknown".to_string(),
        exit_code: None,
        ok: false,
        stdout: String::new(),
        stderr: String::new(),
        warnings: Vec::new(),
        mxc_error: None,
        capture: None,
        host_checks: Vec::new(),
        notes: Vec::new(),
    };

    match result {
        Ok(execution) => {
            match execution.outcome {
                v1::WaitResult::Exited(code) => {
                    report.outcome = "exited".to_string();
                    report.exit_code = Some(code);
                }
                v1::WaitResult::TimedOut => {
                    report.outcome = "timed_out".to_string();
                    report
                        .notes
                        .push(format!("timed out after {} ms", probe::STEP_TIMEOUT_MS));
                }
            }
            report.stdout = text(&execution.stdout);
            report.stderr = text(&execution.stderr);
            report.warnings = execution.warnings;
            report.capture = build_capture(execution.output_metadata.as_ref(), spec, evidence_dir)?;
            report.host_checks = host_checks(spec);
            report.ok = evaluate_step(spec, &report);
        }
        Err(error) => {
            report.outcome = "sdk_error".to_string();
            report.mxc_error = Some(error_report(&error));
            report.notes.push(
                "the SDK rejected the request before a workload result was available".to_string(),
            );
            report.host_checks = host_checks(spec);
        }
    }

    Ok(report)
}

fn build_capture(
    metadata: Option<&v1::ExecutionMetadata>,
    spec: &StepSpec<'_>,
    evidence_dir: Option<&Path>,
) -> Result<Option<CaptureReport>, ProbeError> {
    if spec.capture_output.is_none() {
        return Ok(None);
    }

    let Some(metadata) = metadata else {
        return Ok(Some(empty_capture("no output metadata was returned")));
    };
    let metadata_value = serde_json::to_value(metadata).unwrap_or(serde_json::Value::Null);

    let Some(capture) = metadata.capture_denials.as_ref() else {
        let message = metadata
            .capture_denials_error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_else(|| {
                "output metadata contained neither captureDenials nor captureDenialsError"
                    .to_string()
            });
        return Ok(Some(empty_capture(&message)));
    };

    let document_path = PathBuf::from(&capture.output_path);
    let bytes = match fs::read(&document_path) {
        Ok(bytes) => bytes,
        Err(source) => {
            return Ok(Some(CaptureReport {
                metadata: metadata_value,
                document_path: Some(capture.output_path.clone()),
                document_bytes: None,
                raw_document_file: None,
                total_denials: Some(capture.total_denials),
                truncated: Some(capture.denied_resources_truncated),
                summary_exit_code: Some(capture.exit_code),
                matching_write: false,
                any_denial: false,
                matching_denials: Vec::new(),
                scope_denials: Vec::new(),
                sample_denials: Vec::new(),
                document_error: Some(format!(
                    "could not read {}: {source}",
                    document_path.display()
                )),
            }));
        }
    };

    let document: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(document) => document,
        Err(source) => {
            return Ok(Some(CaptureReport {
                metadata: metadata_value,
                document_path: Some(capture.output_path.clone()),
                document_bytes: Some(bytes.len() as u64),
                raw_document_file: None,
                total_denials: Some(capture.total_denials),
                truncated: Some(capture.denied_resources_truncated),
                summary_exit_code: Some(capture.exit_code),
                matching_write: false,
                any_denial: false,
                matching_denials: Vec::new(),
                scope_denials: Vec::new(),
                sample_denials: Vec::new(),
                document_error: Some(format!("invalid denials JSON: {source}")),
            }));
        }
    };

    let target = spec.target.clone().unwrap_or_default();
    let scope = spec.scope.clone().unwrap_or_default();
    let matched = probe::evaluate_denial_document(&document, &target, &scope);
    let matching_write = matched.has_matching_write();
    let any_denial = matched.has_any_denial();
    let raw_document_file = copy_raw_document(&bytes, spec.name, evidence_dir)?;

    Ok(Some(CaptureReport {
        metadata: metadata_value,
        document_path: Some(capture.output_path.clone()),
        document_bytes: Some(bytes.len() as u64),
        raw_document_file,
        total_denials: matched.total.or(Some(capture.total_denials)),
        truncated: matched
            .truncated
            .or(Some(capture.denied_resources_truncated)),
        summary_exit_code: matched.summary_exit_code.or(Some(capture.exit_code)),
        matching_write,
        any_denial,
        matching_denials: matched.matching,
        scope_denials: matched.scope,
        sample_denials: matched.sample,
        document_error: matched.document_error,
    }))
}

fn empty_capture(message: &str) -> CaptureReport {
    CaptureReport {
        metadata: serde_json::Value::Null,
        document_path: None,
        document_bytes: None,
        raw_document_file: None,
        total_denials: None,
        truncated: None,
        summary_exit_code: None,
        matching_write: false,
        any_denial: false,
        matching_denials: Vec::new(),
        scope_denials: Vec::new(),
        sample_denials: Vec::new(),
        document_error: Some(message.to_string()),
    }
}

fn copy_raw_document(
    bytes: &[u8],
    step: &str,
    evidence_dir: Option<&Path>,
) -> Result<Option<String>, ProbeError> {
    let Some(directory) = evidence_dir else {
        return Ok(None);
    };
    create_dir_all(directory)?;
    let file_name = format!("c05-mxc-probe.{step}.denials.json");
    write_file(&directory.join(&file_name), bytes)?;
    Ok(Some(file_name))
}

fn host_checks(spec: &StepSpec<'_>) -> Vec<HostCheck> {
    let Some(target) = spec.target.as_ref() else {
        return Vec::new();
    };

    match spec.expectation {
        Expectation::Echo => Vec::new(),
        Expectation::Allowed { marker } => match fs::read_to_string(target) {
            Ok(content) => vec![HostCheck {
                check: "file-content".to_string(),
                passed: content.contains(marker),
                detail: format!("{}: {:?}", target.display(), content.trim_end()),
            }],
            Err(source) => vec![HostCheck {
                check: "file-content".to_string(),
                passed: false,
                detail: format!("could not read {}: {source}", target.display()),
            }],
        },
        Expectation::Denied { original, .. } => match fs::read_to_string(target) {
            Ok(content) => vec![HostCheck {
                check: "target-unchanged".to_string(),
                passed: content == original,
                detail: format!("{}: {:?}", target.display(), content.trim_end()),
            }],
            Err(source) => vec![HostCheck {
                check: "target-unchanged".to_string(),
                passed: false,
                detail: format!("could not read {}: {source}", target.display()),
            }],
        },
    }
}

fn evaluate_step(spec: &StepSpec<'_>, report: &StepReport) -> bool {
    match spec.expectation {
        Expectation::Echo => report.exit_code == Some(0) && report.stdout.contains("hello"),
        Expectation::Allowed { .. } => {
            report.exit_code == Some(0) && report.host_checks.iter().all(|check| check.passed)
        }
        Expectation::Denied { require_write, .. } => {
            let unchanged = report.host_checks.iter().all(|check| check.passed);
            let captured = report.capture.as_ref().is_some_and(|capture| {
                if require_write {
                    capture.matching_write
                } else {
                    capture.any_denial
                }
            });
            unchanged && captured
        }
    }
}

fn step_has_write_denial(step: &StepReport) -> bool {
    step.capture
        .as_ref()
        .is_some_and(|capture| capture.matching_write)
}

fn find_step<'a>(steps: &'a [StepReport], name: &str) -> Option<&'a StepReport> {
    steps.iter().find(|step| step.name == name)
}

fn error_report(error: &v1::Error) -> MxcErrorReport {
    MxcErrorReport {
        code: error.code.as_str().to_string(),
        message: error.message.clone(),
        operation: error.operation.clone(),
        native_code: error.native_code.clone(),
        remediation: error.remediation.clone(),
    }
}

fn print_summary(report: &Report) {
    println!("MXC probe: {}", report.outcome.to_uppercase());
    let tier = report.selected.tier.as_deref().unwrap_or("unknown");
    println!(
        "  backend: {} / {} ({})",
        report.selected.backend,
        tier,
        report.selected.capabilities.join(", ")
    );
    println!(
        "  host: {} {}, elevated={:?}",
        report.host.os, report.host.arch, report.host.elevated
    );
    println!("  capability probe: {} ms", report.capability_probe_ms);
    for step in &report.steps {
        let exit = step
            .exit_code
            .map(|code| code.to_string())
            .unwrap_or_else(|| "-".to_string());
        let captured = step
            .capture
            .as_ref()
            .map(|capture| {
                if capture.matching_write {
                    " structured-write-denial"
                } else if capture.any_denial {
                    " structured-denial"
                } else {
                    " no-matching-denial"
                }
            })
            .unwrap_or("");
        println!(
            "  {:<22} {:<11} exit={:<4} {:>5} ms{}",
            step.name, step.outcome, exit, step.duration_ms, captured
        );
    }
    println!("  total: {} ms", report.elapsed_ms);
    println!(
        "  report: {}",
        report.evidence.report_path.as_deref().unwrap_or("-")
    );
    if !report.acceptance.all {
        println!("  failures:");
        for reason in &report.acceptance.failure_reasons {
            println!("  - {reason}");
        }
    }
}

fn parse_args() -> Result<ParsedArgs, ProbeError> {
    let mut out = PathBuf::from(DEFAULT_REPORT);
    let mut keep = false;
    let mut arguments = std::env::args().skip(1);

    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--out" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| ProbeError::Args("--out needs a path".to_string()))?;
                out = PathBuf::from(value);
            }
            "--keep" => keep = true,
            "-h" | "--help" => return Ok(ParsedArgs::Help),
            other => {
                return Err(ProbeError::Args(format!(
                    "unknown argument {other:?}; use --out <path> or --keep"
                )));
            }
        }
    }

    Ok(ParsedArgs::Run(Args { out, keep }))
}

fn print_help() {
    println!(
        "mxc-probe {}\n\
         \n\
         Runs a minimal MXC ProcessContainer probe and writes a JSON evidence report.\n\
         \n\
         Usage: mxc-probe [--out <path>] [--keep]\n\
         \n\
         --out <path>  report path (default: {DEFAULT_REPORT})\n\
         --keep        keep the temporary policy roots and captured documents\n\
         -h, --help    show this help",
        env!("CARGO_PKG_VERSION")
    );
}

fn create_dir_all(path: &Path) -> Result<(), ProbeError> {
    fs::create_dir_all(path).map_err(|source| ProbeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), ProbeError> {
    fs::write(path, contents).map_err(|source| ProbeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(millis)
        .unwrap_or(0)
}
