//! The MXC backend: ProcessContainer, Bubblewrap and Seatbelt isolation.
//!
//! MXC is the primary sandbox. This module translates a
//! [`crate::SandboxPolicy`] into an MXC [`ContainerRequest`], runs it on a
//! dedicated blocking pool, and turns MXC's denial document into [`Denial`]
//! records.
//!
//! Nothing here widens the policy: the filesystem roots, denied paths, network
//! mode and environment are copied verbatim. The backend refuses to run when
//! the host has no usable containment backend, when a Windows build is older
//! than the ProcessContainer floor, or when the policy asks for an egress
//! proxy the host cannot enforce.

use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

#[cfg(windows)]
use mxc_sdk::v1::ClipboardPolicy;
use mxc_sdk::v1::ContainerRequest;
use mxc_sdk::v1::Containment;
use mxc_sdk::v1::ExecutionMetadata;
use mxc_sdk::v1::ExecutionResult;
use mxc_sdk::v1::FilesystemPolicy;
use mxc_sdk::v1::MxcProcess;
use mxc_sdk::v1::MxcPtyProcess;
use mxc_sdk::v1::MxcPtySize;
use mxc_sdk::v1::NetworkAction;
use mxc_sdk::v1::NetworkEgressPolicy;
use mxc_sdk::v1::NetworkIngressPolicy;
use mxc_sdk::v1::NetworkPolicy;
use mxc_sdk::v1::NetworkRuntimeConfig;
use mxc_sdk::v1::PlatformSupport;
use mxc_sdk::v1::ProxyEnforcement;
use mxc_sdk::v1::RunOptions;
use mxc_sdk::v1::SpawnOptions;
use mxc_sdk::v1::SpawnWithPtyOptions;
use mxc_sdk::v1::TelemetryConfig;
use mxc_sdk::v1::UiPolicy;
use mxc_sdk::v1::WaitResult;
use mxc_sdk::v1::configs::CaptureDenials;
use mxc_sdk::v1::configs::CaptureDenialsMode;
use mxc_sdk::v1::configs::ProcessContainerConfig;
use mxc_sdk::v1::configs::SeatbeltConfig;

use crate::backend::Prestarted;
use crate::backend::SandboxBackend;
use crate::backend::SandboxError;
use crate::cancel::CancelToken;
use crate::command::CommandOutcome;
use crate::command::CommandSpec;
use crate::command::Denial;
use crate::command::ExitOutcome;
#[cfg(not(windows))]
use crate::command::posix_command_line;
#[cfg(windows)]
use crate::command::windows_command_line;
use crate::policy::NetworkMode;
use crate::policy::SandboxPolicy;
use crate::pool::BlockingPool;

/// Backend name MXC reports for Windows ProcessContainer.
pub const PROCESS_CONTAINER_BACKEND: &str = "processcontainer";
/// Backend name MXC reports for Linux Bubblewrap.
pub const BUBBLEWRAP_BACKEND: &str = "bubblewrap";
/// Backend name MXC reports for macOS Seatbelt.
pub const SEATBELT_BACKEND: &str = "seatbelt";

/// Oldest Windows build with the ProcessContainer backend ramharness targets.
///
/// Windows 11 starts at build 22000. Windows 10 support is a separate backend
/// (C3.2), so an older servicing build fails closed here instead of falling
/// back to an unconfined launch.
pub const MIN_WINDOWS_BUILD: u32 = 22_000;

/// Which MXC containment backend this host will use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MxcContainment {
    ProcessContainer,
    Bubblewrap,
    Seatbelt,
}

impl MxcContainment {
    /// The backend name MXC uses on the wire.
    pub fn backend_name(self) -> &'static str {
        match self {
            Self::ProcessContainer => PROCESS_CONTAINER_BACKEND,
            Self::Bubblewrap => BUBBLEWRAP_BACKEND,
            Self::Seatbelt => SEATBELT_BACKEND,
        }
    }
}

/// The result of probing the host for a usable MXC backend.
#[derive(Debug, Clone)]
pub struct MxcProbe {
    support: PlatformSupport,
    containment: Option<MxcContainment>,
    windows_build: Option<u32>,
    reason: Option<String>,
}

impl MxcProbe {
    /// Probes the host once. The result is stable for the process lifetime.
    pub fn detect() -> Self {
        let support = mxc_sdk::v1::platform_support();
        let windows_build = windows_build_number();
        let (containment, reason) = choose_containment(&support, windows_build);
        Self {
            support,
            containment,
            windows_build,
            reason,
        }
    }

    /// Whether a containment backend is available and every host gate passed.
    pub fn is_available(&self) -> bool {
        self.containment.is_some() && self.reason.is_none()
    }

    /// The selected backend, or `None` when the host fails a gate.
    pub fn containment(&self) -> Option<MxcContainment> {
        self.containment
    }

    /// The backend name MXC will use, or `"mxc"` when none is available.
    pub fn backend_name(&self) -> &'static str {
        self.containment.map_or("mxc", MxcContainment::backend_name)
    }

    /// Why this host cannot run MXC, when it cannot.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// The Windows build number, when it could be read.
    pub fn windows_build(&self) -> Option<u32> {
        self.windows_build
    }

    /// MXC's raw platform report.
    pub fn platform(&self) -> &PlatformSupport {
        &self.support
    }

    /// Whether this host can enforce a runtime egress proxy.
    ///
    /// Only Bubblewrap reports this. `None` means the host was not evaluated
    /// (Windows, macOS) and the caller must not assume enforcement.
    pub fn proxy_enforcement(&self) -> Option<bool> {
        self.support
            .bubblewrap_network
            .as_ref()
            .map(|support| support.proxy_enforcement == ProxyEnforcement::Supported)
    }

    /// A JSON-safe diagnostics record for `ramharness doctor`.
    pub fn diagnostics(&self) -> serde_json::Value {
        serde_json::json!({
            "supported": self.support.is_supported,
            "methods": self.support.available_methods,
            "containment": self.containment.map(MxcContainment::backend_name),
            "windows_build": self.windows_build,
            "minimum_windows_build": MIN_WINDOWS_BUILD,
            "proxy_enforcement": self.proxy_enforcement(),
            "reason": self.reason,
            "null_device_open": null_device_open_to_sandbox(),
            "warnings": self
                .support
                .bubblewrap_network
                .as_ref()
                .map(|support| support.warnings.clone())
                .unwrap_or_default(),
        })
    }

    /// Builds the MXC containment value, including per-run denial capture.
    pub fn containment_for(
        &self,
        capture_path: Option<&Path>,
    ) -> Result<Containment, SandboxError> {
        match self.containment {
            Some(MxcContainment::ProcessContainer) => {
                let mut config = ProcessContainerConfig::default();
                if let Some(path) = capture_path {
                    let mut capture = CaptureDenials::default();
                    capture.mode = CaptureDenialsMode::Block;
                    capture.output_path = Some(path.to_string_lossy().into_owned());
                    capture.retain_etl = false;
                    config.capture_denials = Some(capture);
                }
                Ok(Containment::ProcessContainer(config))
            }
            Some(MxcContainment::Bubblewrap) => Ok(Containment::Bubblewrap),
            Some(MxcContainment::Seatbelt) => Ok(Containment::Seatbelt(SeatbeltConfig::default())),
            None => Err(self.unavailable_error()),
        }
    }

    fn unavailable_error(&self) -> SandboxError {
        SandboxError::Unavailable {
            backend: "mxc",
            reason: self.reason.clone().unwrap_or_else(|| {
                "MXC reported no usable containment backend on this host".to_string()
            }),
        }
    }
}

#[cfg(windows)]
fn choose_containment(
    support: &PlatformSupport,
    windows_build: Option<u32>,
) -> (Option<MxcContainment>, Option<String>) {
    if !support.is_supported {
        return (
            None,
            Some(
                support
                    .reason
                    .clone()
                    .unwrap_or_else(|| "MXC reports this Windows host as unsupported".to_string()),
            ),
        );
    }
    match windows_build {
        Some(build) if build >= MIN_WINDOWS_BUILD => {}
        Some(build) => {
            return (
                None,
                Some(format!(
                    "MXC ProcessContainer needs Windows 11 build {MIN_WINDOWS_BUILD} or newer; \
                     this host reports build {build}. Windows 10 has no sandbox yet."
                )),
            );
        }
        None => {
            return (
                None,
                Some(
                    "could not read the Windows build number from the registry; refusing to \
                     start MXC without proving the servicing build is supported"
                        .to_string(),
                ),
            );
        }
    }
    if support
        .available_methods
        .iter()
        .any(|method| method == PROCESS_CONTAINER_BACKEND)
    {
        (Some(MxcContainment::ProcessContainer), None)
    } else {
        (
            None,
            Some(format!(
                "MXC does not report the `{PROCESS_CONTAINER_BACKEND}` backend; available: {:?}",
                support.available_methods
            )),
        )
    }
}

#[cfg(target_os = "linux")]
fn choose_containment(
    support: &PlatformSupport,
    _windows_build: Option<u32>,
) -> (Option<MxcContainment>, Option<String>) {
    if !support.is_supported {
        return (
            None,
            Some(
                support
                    .reason
                    .clone()
                    .unwrap_or_else(|| "MXC reports this Linux host as unsupported".to_string()),
            ),
        );
    }
    if support
        .available_methods
        .iter()
        .any(|method| method == BUBBLEWRAP_BACKEND)
    {
        (Some(MxcContainment::Bubblewrap), None)
    } else {
        (
            None,
            Some(format!(
                "MXC reports no `{BUBBLEWRAP_BACKEND}` backend. Install bubblewrap 0.11 or newer \
                 (apt install bubblewrap); available: {:?}",
                support.available_methods
            )),
        )
    }
}

#[cfg(target_os = "macos")]
fn choose_containment(
    support: &PlatformSupport,
    _windows_build: Option<u32>,
) -> (Option<MxcContainment>, Option<String>) {
    if !support.is_supported {
        return (
            None,
            Some(
                support
                    .reason
                    .clone()
                    .unwrap_or_else(|| "MXC reports this macOS host as unsupported".to_string()),
            ),
        );
    }
    if support
        .available_methods
        .iter()
        .any(|method| method == SEATBELT_BACKEND)
    {
        (Some(MxcContainment::Seatbelt), None)
    } else {
        (
            None,
            Some(format!(
                "MXC reports no `{SEATBELT_BACKEND}` backend; available: {:?}",
                support.available_methods
            )),
        )
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn choose_containment(
    _support: &PlatformSupport,
    _windows_build: Option<u32>,
) -> (Option<MxcContainment>, Option<String>) {
    (
        None,
        Some("MXC has no containment backend for this operating system".to_string()),
    )
}

/// Reads the real Windows build number from the registry.
///
/// `GetVersionEx` lies without an application manifest, so the registry value
/// is the only stable answer. A missing or malformed value fails the gate.
#[cfg(windows)]
fn windows_build_number() -> Option<u32> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows_sys::Win32::System::Registry::RRF_RT_REG_SZ;
    use windows_sys::Win32::System::Registry::RegGetValueW;

    let subkey: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
    let mut buffer = [0u16; 64];
    let mut size = u32::try_from(buffer.len() * 2).ok()?;
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the
    // call, and `size` describes the writable buffer `buffer`.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let length = usize::try_from(size)
        .ok()?
        .saturating_div(2)
        .saturating_sub(1);
    let text = String::from_utf16_lossy(&buffer[..length.min(buffer.len())]);
    text.trim().parse().ok()
}

#[cfg(not(windows))]
fn windows_build_number() -> Option<u32> {
    None
}

/// Runs commands under MXC's host containment backend.
#[derive(Debug, Clone)]
pub struct MxcBackend {
    probe: MxcProbe,
}

impl Default for MxcBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MxcBackend {
    /// Probes the host once; the result is stable for the process lifetime.
    pub fn new() -> Self {
        Self::with_probe(MxcProbe::detect())
    }

    /// Builds a backend around an explicit probe, for tests and diagnostics.
    pub fn with_probe(probe: MxcProbe) -> Self {
        Self { probe }
    }

    /// The probe this backend selected its containment from.
    pub fn probe(&self) -> &MxcProbe {
        &self.probe
    }

    /// Whether MXC reports a usable ProcessContainer backend on this host.
    pub fn process_container_available() -> bool {
        MxcProbe::detect().containment() == Some(MxcContainment::ProcessContainer)
    }

    fn unavailable(&self) -> SandboxError {
        self.probe.unavailable_error()
    }
}

impl SandboxBackend for MxcBackend {
    fn name(&self) -> &str {
        "mxc"
    }

    fn available(&self) -> bool {
        self.probe.is_available()
    }

    fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError> {
        if !self.available() {
            return Err(self.unavailable());
        }

        let capture_path = policy.capture_denials.then(denial_document_path);
        prepare_launch_directories(policy)?;
        let request = build_request(spec, policy, &self.probe, capture_path.as_deref())?;

        let started = Instant::now();
        let result = BlockingPool::global()
            .run(move || mxc_sdk::v1::run(request, run_options()))
            .map_err(|error| backend_error(error.to_string()))?
            .map_err(|error| backend_error(error.to_string()))?;
        let duration = started.elapsed();
        let outcome = outcome_from_result(result, policy.capture_denials, duration);
        if let Some(path) = &capture_path {
            remove_denial_files(path);
        }
        Ok(outcome)
    }

    /// Starts a plain (no pty) process with stdin open. Denial capture is
    /// per run and not offered here.
    fn prestart(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Option<Result<Box<dyn Prestarted>, SandboxError>> {
        if policy.pty || policy.capture_denials {
            return None;
        }
        Some((|| {
            let mut run = MxcRun::spawn(spec, policy, &self.probe)?;
            let stdin = run.child.as_mut().and_then(MxcChild::take_stdin);
            if stdin.is_none() {
                return Err(backend_error(
                    "the process has no stdin to send its input to",
                ));
            }
            Ok(Box::new(MxcPrestarted { run, stdin }) as Box<dyn Prestarted>)
        })())
    }

    /// Uses MXC's live process handle so an in-flight call can be stopped.
    fn execute_cancellable(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        if cancel.is_cancelled() {
            return Ok(CommandOutcome::cancelled(self.name()));
        }
        if !self.available() {
            return Err(self.unavailable());
        }

        let tap = cancel.has_tap().then(|| cancel.clone());
        let mut run = MxcRun::start_tapped(spec, policy, &self.probe, tap)?;
        loop {
            if cancel.is_cancelled() {
                run.stop()?;
                let mut outcome = run.wait()?;
                outcome.outcome = ExitOutcome::Killed;
                return Ok(outcome);
            }
            if run.try_wait()?.is_some() {
                return run.wait();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// One live MXC process with its output capture and cleanup.
///
/// This is the lifecycle the C3.1 checkpoint asks for, expressed over the
/// public `v1::spawn` API because MXC exposes typed persistent containers only
/// for IsolationSession and WSLC:
///
/// - **create** — build and validate the request.
/// - **start** — `spawn` or `spawn_with_pty`.
/// - **exec** — `wait`, which drains both output streams and reports the exit.
/// - **stop** — `kill`, including the backend's process tree.
/// - **reap** — `wait` after a stop, plus drop-time cleanup when a caller
///   forgets either.
///
/// Dropping a run kills and reaps it, so a cancelled turn cannot leak a
/// container process.
pub struct MxcRun {
    child: Option<MxcChild>,
    stdout: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
    stderr: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
    capture_denials: bool,
    /// The denial document's folder, removed when the run is dropped.
    capture_path: Option<PathBuf>,
    started: Instant,
}

enum MxcChild {
    Plain(MxcProcess),
    Pty(MxcPtyProcess),
}

impl MxcChild {
    fn id(&self) -> u32 {
        match self {
            Self::Plain(process) => process.id(),
            Self::Pty(process) => process.id(),
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<i32>> {
        match self {
            Self::Plain(process) => process.try_wait(),
            Self::Pty(process) => process.try_wait(),
        }
    }

    fn kill(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(process) => process.kill(),
            Self::Pty(process) => process.kill(),
        }
    }

    fn wait(&mut self) -> std::io::Result<WaitResult> {
        match self {
            Self::Plain(process) => process.wait(),
            Self::Pty(process) => process.wait(),
        }
    }

    fn warnings(&self) -> Vec<String> {
        match self {
            Self::Plain(process) => process.warnings(),
            Self::Pty(process) => process.warnings(),
        }
    }

    fn output_metadata(&self) -> Option<ExecutionMetadata> {
        match self {
            Self::Plain(process) => process.output_metadata().cloned(),
            Self::Pty(process) => process.output_metadata(),
        }
    }

    fn take_stdout(&mut self) -> Result<Option<Box<dyn Read + Send>>, SandboxError> {
        match self {
            Self::Plain(process) => Ok(process.take_stdout()),
            Self::Pty(process) => process
                .try_clone_reader()
                .map(Some)
                .map_err(SandboxError::Io),
        }
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        match self {
            Self::Plain(process) => process.take_stderr(),
            Self::Pty(_) => None,
        }
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        match self {
            Self::Plain(process) => process.take_stdin(),
            Self::Pty(_) => None,
        }
    }

    fn close_stdin(&mut self) -> Result<(), SandboxError> {
        if let Self::Pty(process) = self {
            let writer = process.take_writer().map_err(SandboxError::Io)?;
            drop(writer);
        }
        Ok(())
    }
}

impl MxcRun {
    /// Builds the request and starts one contained process.
    pub fn start(
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        probe: &MxcProbe,
    ) -> Result<Self, SandboxError> {
        Self::start_tapped(spec, policy, probe, None)
    }

    /// [`Self::start`]; a token with a tap gets the output as it comes.
    pub fn start_tapped(
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        probe: &MxcProbe,
        tap: Option<CancelToken>,
    ) -> Result<Self, SandboxError> {
        let mut run = Self::spawn(spec, policy, probe)?;
        run.begin_capture(tap)?;
        Ok(run)
    }

    /// Starts the process without touching its stdio.
    fn spawn(
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        probe: &MxcProbe,
    ) -> Result<Self, SandboxError> {
        if !probe.is_available() {
            return Err(probe.unavailable_error());
        }
        let capture_path = policy.capture_denials.then(denial_document_path);
        prepare_launch_directories(policy)?;
        let request = build_request(spec, policy, probe, capture_path.as_deref())?;

        let pty = policy.pty;
        let child = if pty {
            let process = BlockingPool::global()
                .run(move || {
                    let _turn = start_turn();
                    mxc_sdk::v1::spawn_with_pty(request, pty_options())
                })
                .map_err(|error| backend_error(error.to_string()))?
                .map_err(|error| backend_error(error.to_string()))?;
            MxcChild::Pty(process)
        } else {
            let process = BlockingPool::global()
                .run(move || {
                    let _turn = start_turn();
                    mxc_sdk::v1::spawn(request, spawn_options())
                })
                .map_err(|error| backend_error(error.to_string()))?
                .map_err(|error| backend_error(error.to_string()))?;
            MxcChild::Plain(process)
        };

        Ok(Self {
            child: Some(child),
            stdout: None,
            stderr: None,
            capture_denials: policy.capture_denials,
            capture_path,
            started: Instant::now(),
        })
    }

    fn begin_capture(&mut self, tap: Option<CancelToken>) -> Result<(), SandboxError> {
        let Some(child) = self.child.as_mut() else {
            return Err(backend_error("run has no child process"));
        };
        child.close_stdin()?;
        self.capture_output(tap)
    }

    /// Reads the output in the background; a token with a tap gets each
    /// chunk as it comes, so a background job can stream it.
    fn capture_output(&mut self, tap: Option<CancelToken>) -> Result<(), SandboxError> {
        let Some(child) = self.child.as_mut() else {
            return Err(backend_error("run has no child process"));
        };
        self.stdout = capture(child.take_stdout()?, tap.clone())?;
        self.stderr = capture(child.take_stderr(), tap)?;
        Ok(())
    }

    /// The contained process id, or `0` when the backend exposes none.
    pub fn id(&self) -> u32 {
        self.child.as_ref().map_or(0, MxcChild::id)
    }

    /// Non-blocking exit check.
    pub fn try_wait(&mut self) -> Result<Option<i32>, SandboxError> {
        match self.child.as_mut() {
            Some(child) => child.try_wait().map_err(SandboxError::Io),
            None => Ok(None),
        }
    }

    /// Stops the process tree. Safe to call before or after a wait.
    pub fn stop(&mut self) -> Result<(), SandboxError> {
        match self.child.as_mut() {
            Some(child) => child.kill().map_err(SandboxError::Io),
            None => Ok(()),
        }
    }

    /// Waits for exit, captures output and reaps the process.
    pub fn wait(mut self) -> Result<CommandOutcome, SandboxError> {
        let mut child = self
            .child
            .take()
            .ok_or_else(|| backend_error("run already finished"))?;
        let wait = child.wait().map_err(SandboxError::Io);
        let warnings = child.warnings();
        let metadata = child.output_metadata();
        drop(child);

        let wait = wait?;
        let stdout = join_capture(self.stdout.take())?;
        let stderr = join_capture(self.stderr.take())?;
        let outcome = match wait {
            WaitResult::Exited(code) => ExitOutcome::Exited(code),
            WaitResult::TimedOut => ExitOutcome::TimedOut,
        };
        let (denials, denial_warnings) = denials_for(&metadata, &stderr, self.capture_denials);
        let mut warnings = warnings;
        warnings.extend(denial_warnings);
        let mut stderr = stderr;
        explain_namespace_failure(&mut stderr, &mut warnings);
        explain_null_device_failure(&mut stderr, &mut warnings);

        Ok(CommandOutcome {
            outcome,
            stdout,
            stderr,
            duration: self.started.elapsed(),
            denials,
            warnings,
            backend: "mxc".to_string(),
        })
    }

    /// Reaps a stopped run. Alias for [`Self::wait`], named for the lifecycle.
    pub fn reap(self) -> Result<CommandOutcome, SandboxError> {
        self.wait()
    }
}

/// A contained process waiting for its input on stdin (see [`Prestarted`]).
struct MxcPrestarted {
    run: MxcRun,
    stdin: Option<Box<dyn Write + Send>>,
}

impl Prestarted for MxcPrestarted {
    fn send(&mut self, input: &[u8]) -> std::io::Result<()> {
        let mut stdin = self
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("input was already sent"))?;
        self.run.started = Instant::now();
        stdin.write_all(input)?;
        stdin.flush()
        // Dropping `stdin` closes it: the process reads to its end.
    }

    fn wait(
        self: Box<Self>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        let mut run = self.run;
        run.capture_output(cancel.has_tap().then(|| cancel.clone()))?;
        let deadline = run.started + timeout;
        loop {
            if cancel.is_cancelled() {
                run.stop()?;
                let mut outcome = run.wait()?;
                outcome.outcome = ExitOutcome::Killed;
                return Ok(outcome);
            }
            if run.try_wait()?.is_some() {
                return run.wait();
            }
            if Instant::now() >= deadline {
                run.stop()?;
                let mut outcome = run.wait()?;
                outcome.outcome = ExitOutcome::TimedOut;
                return Ok(outcome);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for MxcRun {
    fn drop(&mut self) {
        if let Some(path) = self.capture_path.take() {
            remove_denial_files(&path);
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            drop(child);
        }
        if let Some(handle) = self.stdout.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

fn capture(
    stream: Option<Box<dyn Read + Send>>,
    tap: Option<CancelToken>,
) -> Result<Option<JoinHandle<std::io::Result<Vec<u8>>>>, SandboxError> {
    let Some(mut stream) = stream else {
        return Ok(None);
    };
    let handle = std::thread::Builder::new()
        .name("ramharness-mxc-output".to_string())
        .spawn(move || {
            let mut buffer = Vec::new();
            let Some(tap) = tap else {
                stream.read_to_end(&mut buffer)?;
                return Ok(buffer);
            };
            let mut chunk = [0u8; 8192];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => return Ok(buffer),
                    Ok(read) => {
                        buffer.extend_from_slice(&chunk[..read]);
                        tap.tap(&chunk[..read]);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(err) => return Err(err),
                }
            }
        })
        .map_err(SandboxError::Io)?;
    Ok(Some(handle))
}

fn join_capture(
    handle: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
) -> Result<Vec<u8>, SandboxError> {
    match handle {
        Some(handle) => match handle.join() {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(error)) => Err(SandboxError::Io(error)),
            Err(_) => Err(backend_error("an output reader thread panicked")),
        },
        None => Ok(Vec::new()),
    }
}

fn run_options() -> RunOptions {
    RunOptions {
        telemetry: Some(TelemetryConfig {
            enabled: Some(false),
        }),
    }
}

fn spawn_options() -> SpawnOptions {
    SpawnOptions {
        telemetry: Some(TelemetryConfig {
            enabled: Some(false),
        }),
    }
}

fn pty_options() -> SpawnWithPtyOptions {
    SpawnWithPtyOptions {
        telemetry: Some(TelemetryConfig {
            enabled: Some(false),
        }),
        size: MxcPtySize::default(),
    }
}

/// Lets one MXC start run at a time in this process, each on its own clock tick.
///
/// On Windows MXC names the file that records a run's folder permissions from
/// the process id and the time. Two starts in one clock tick got the same
/// file and removed each other's ("state file I/O error", os error 2 or 80).
#[cfg(windows)]
fn start_turn() -> std::sync::MutexGuard<'static, std::time::SystemTime> {
    use std::sync::Mutex;
    use std::sync::PoisonError;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    static LAST: Mutex<SystemTime> = Mutex::new(UNIX_EPOCH);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    while SystemTime::now() == *last {
        std::thread::sleep(Duration::from_millis(1));
    }
    *last = SystemTime::now();
    last
}

/// Only Windows starts have to take turns.
#[cfg(not(windows))]
struct Turn;

#[cfg(not(windows))]
fn start_turn() -> Turn {
    Turn
}

/// Whether sandboxed programs may open the null device (`NUL`).
///
/// Some Windows 11 24H2 builds (26100) refuse it, and git stops without it.
/// `None` means the device's permissions could not be read, or the host does
/// not have this limit.
pub fn null_device_open_to_sandbox() -> Option<bool> {
    #[cfg(windows)]
    {
        mxc_sdk::mxc_common::filesystem_dacl::null_device_appcontainer_grants()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The line added when a command failed because the null device is closed.
pub const NULL_DEVICE_HINT: &str = "ramharness: this Windows build does not let sandboxed programs \
open the null device (NUL), which git needs, so git cannot run in the sandbox here. Newer Windows 11 \
builds allow it. Do not repeat the command. Tell the user, and give them the git command to run";

/// Adds [`NULL_DEVICE_HINT`] when git stopped for that reason.
fn explain_null_device_failure(stderr: &mut Vec<u8>, warnings: &mut Vec<String>) {
    let text = String::from_utf8_lossy(stderr);
    if text.contains("could not open '/dev/null'") && !text.contains(NULL_DEVICE_HINT) {
        add_hint(NULL_DEVICE_HINT, stderr, warnings);
    }
}

fn add_hint(hint: &str, stderr: &mut Vec<u8>, warnings: &mut Vec<String>) {
    if !stderr.ends_with(b"\n") && !stderr.is_empty() {
        stderr.push(b'\n');
    }
    stderr.extend_from_slice(hint.as_bytes());
    stderr.push(b'\n');
    warnings.push(hint.to_string());
}

fn backend_error(message: impl Into<String>) -> SandboxError {
    SandboxError::Backend {
        backend: "mxc",
        message: message.into(),
    }
}

/// What Bubblewrap prints when the kernel will not let it set up its user
/// namespace or loopback.
const NAMESPACE_FAILURES: [&str; 4] = [
    "loopback: Failed RTM_NEWADDR",
    "loopback: Failed RTM_NEWLINK",
    "setting up uid map: Permission denied",
    "No permissions to create a new namespace",
];

/// The line added under such a failure: on Ubuntu 24.04 and later the
/// cause is usually AppArmor's limit on unprivileged user namespaces.
pub const NAMESPACE_HINT: &str = "ramharness: the Linux sandbox (Bubblewrap) could not create its \
user namespace. On Ubuntu 24.04 and later, AppArmor limits unprivileged user namespaces \
(kernel.apparmor_restrict_unprivileged_userns=1). Add an AppArmor profile that allows bwrap \
to use them, or clear that setting: sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0";

/// Adds [`NAMESPACE_HINT`] to a command's stderr (which the model and the
/// user see) and to its warnings when Bubblewrap failed that way.
fn explain_namespace_failure(stderr: &mut Vec<u8>, warnings: &mut Vec<String>) {
    let text = String::from_utf8_lossy(stderr);
    if !NAMESPACE_FAILURES
        .iter()
        .any(|marker| text.contains(marker))
        || text.contains(NAMESPACE_HINT)
    {
        return;
    }
    add_hint(NAMESPACE_HINT, stderr, warnings);
}

fn outcome_from_result(
    result: ExecutionResult,
    capture_denials: bool,
    duration: Duration,
) -> CommandOutcome {
    let outcome = match result.outcome {
        WaitResult::Exited(code) => ExitOutcome::Exited(code),
        WaitResult::TimedOut => ExitOutcome::TimedOut,
    };
    let (denials, denial_warnings) =
        denials_for(&result.output_metadata, &result.stderr, capture_denials);
    let mut warnings = result.warnings;
    warnings.extend(denial_warnings);
    let mut stderr = result.stderr;
    explain_namespace_failure(&mut stderr, &mut warnings);
    explain_null_device_failure(&mut stderr, &mut warnings);
    CommandOutcome {
        outcome,
        stdout: result.stdout,
        stderr,
        duration,
        denials,
        warnings,
        backend: "mxc".to_string(),
    }
}

fn denials_for(
    metadata: &Option<ExecutionMetadata>,
    _stderr: &[u8],
    capture_denials: bool,
) -> (Vec<Denial>, Vec<String>) {
    if !capture_denials {
        return (Vec::new(), Vec::new());
    }
    #[cfg(windows)]
    {
        denials_from_metadata(metadata.as_ref())
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        (denials_from_stderr(_stderr), Vec::new())
    }
}

/// MXC refuses to create a process security environment when a directory in
/// the verbatim environment block does not exist. The Windows profile directory
/// and the Unix home/scratch directories are redirected into the workspace, so
/// create them first; they sit inside the writable root.
fn prepare_launch_directories(policy: &SandboxPolicy) -> Result<(), SandboxError> {
    for key in ["LOCALAPPDATA", "HOME", "TMPDIR"] {
        let Some(value) = policy.environment.get(key) else {
            continue;
        };
        let path = Path::new(value);
        if !policy.allows_write(path) {
            continue;
        }
        if !path.is_dir() {
            std::fs::create_dir_all(path)?;
        }
    }
    Ok(())
}

fn build_request(
    spec: &CommandSpec,
    policy: &SandboxPolicy,
    probe: &MxcProbe,
    capture_path: Option<&Path>,
) -> Result<ContainerRequest, SandboxError> {
    policy.validate()?;

    if !policy.allows_write(spec.cwd()) {
        return Err(backend_error(format!(
            "working directory {} is not inside a writable root",
            spec.cwd().display()
        )));
    }

    #[cfg(windows)]
    for key in ["SystemDrive", "LOCALAPPDATA"] {
        if !policy.environment.contains_key(key) {
            return Err(backend_error(format!(
                "policy environment is missing `{key}`; build it with \
                 SandboxPolicy::windows_process_container"
            )));
        }
    }
    #[cfg(unix)]
    if !policy.environment.contains_key("PATH") {
        return Err(backend_error(
            "policy environment is missing `PATH`; build it with SandboxPolicy::unix_process",
        ));
    }

    let timeout_ms = u32::try_from(spec.timeout().as_millis())
        .unwrap_or(u32::MAX)
        .max(1);

    Ok(ContainerRequest {
        command: command_line(spec.argv()),
        filesystem: Some(FilesystemPolicy {
            readwrite_paths: strings(&policy.writable_roots),
            readonly_paths: strings(&policy.readonly_roots),
            denied_paths: denied_paths_for_mxc(policy),
            clear_policy_on_exit: Some(true),
        }),
        network: Some(network_policy(policy, probe)?),
        ui: ui_policy(policy),
        timeout_ms: Some(timeout_ms),
        containment: probe.containment_for(capture_path)?,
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

#[cfg(windows)]
fn command_line(argv: &[String]) -> String {
    windows_command_line(argv)
}

#[cfg(not(windows))]
fn command_line(argv: &[String]) -> String {
    posix_command_line(argv)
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
#[cfg(windows)]
fn ui_policy(policy: &SandboxPolicy) -> Option<UiPolicy> {
    Some(UiPolicy {
        disable: !policy.desktop_access,
        clipboard: ClipboardPolicy::None,
        allow_input_injection: false,
    })
}

#[cfg(not(windows))]
fn ui_policy(_policy: &SandboxPolicy) -> Option<UiPolicy> {
    None
}

fn network_policy(policy: &SandboxPolicy, probe: &MxcProbe) -> Result<NetworkPolicy, SandboxError> {
    let action = match policy.network {
        NetworkMode::Deny => NetworkAction::Deny,
        NetworkMode::Allow => NetworkAction::Allow,
    };

    // Bubblewrap enforces direct egress through a slirp-backed namespace and
    // iptables/nftables rules. Without that tooling MXC can only isolate the
    // network, so an "allow" policy would be silently narrower than requested.
    // Fail closed and name the missing dependency instead.
    #[cfg(target_os = "linux")]
    if policy.network == NetworkMode::Allow && probe.proxy_enforcement() == Some(false) {
        let detail = probe
            .platform()
            .bubblewrap_network
            .as_ref()
            .map(|support| support.warnings.join("; "))
            .unwrap_or_default();
        return Err(SandboxError::Unavailable {
            backend: "mxc",
            reason: format!(
                "this Linux host cannot enforce allowed network egress: {detail}. \
                 Install slirp4netns and iptables (or nftables) so Bubblewrap can build the \
                 sandbox network namespace, or run with network denied."
            ),
        });
    }

    let runtime_config = match &policy.network_proxy {
        Some(proxy) => {
            if probe.proxy_enforcement() == Some(false) {
                return Err(SandboxError::Unavailable {
                    backend: "mxc",
                    reason: format!(
                        "this host cannot enforce the runtime egress proxy required by \
                         `{proxy}`; install the private-network tooling MXC reports in \
                         `platform_support().bubblewrap_network` or remove the proxy"
                    ),
                });
            }
            Some(NetworkRuntimeConfig {
                network_proxy: Some(proxy.clone()),
            })
        }
        None => None,
    };
    Ok(NetworkPolicy {
        egress: Some(NetworkEgressPolicy {
            default: Some(action),
            allow: None,
            deny: None,
        }),
        // Inbound is never part of a coding sandbox. `NetworkMode::Allow`
        // governs egress only, and Bubblewrap rejects an allowing ingress
        // posture outright, so keep both directions closed on Linux.
        // Windows ProcessContainer folds outbound loopback into
        // `host_loopback`, so a loopback egress request needs it allowed there.
        // macOS Seatbelt requires `ingress.default` to be `allow` if
        // `host_loopback` is `allow` because inbound loopback shares the rule.
        ingress: Some(NetworkIngressPolicy {
            default: Some(ingress_default_action(policy)),
            host_loopback: Some(host_loopback_action(policy)),
        }),
        runtime_config,
    })
}

#[cfg(target_os = "macos")]
fn ingress_default_action(policy: &SandboxPolicy) -> NetworkAction {
    match policy.network {
        NetworkMode::Deny => NetworkAction::Deny,
        NetworkMode::Allow => NetworkAction::Allow,
    }
}

#[cfg(not(target_os = "macos"))]
fn ingress_default_action(_policy: &SandboxPolicy) -> NetworkAction {
    NetworkAction::Deny
}

#[cfg(any(windows, target_os = "macos"))]
fn host_loopback_action(policy: &SandboxPolicy) -> NetworkAction {
    match policy.network {
        NetworkMode::Deny => NetworkAction::Deny,
        NetworkMode::Allow => NetworkAction::Allow,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn host_loopback_action(_policy: &SandboxPolicy) -> NetworkAction {
    NetworkAction::Deny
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
    // One folder per capture: MXC writes a verbose copy beside the
    // document, and the folder takes both away at once.
    let dir =
        std::env::temp_dir().join(format!("ramharness-denials-{}-{stamp}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return dir.with_extension("json");
    }
    dir.join("denials.json")
}

/// Removes a denial document's folder, with the verbose copy MXC writes
/// beside the document (`<stem>.<id>_<hash>.verbose.json`).
fn remove_denial_files(document: &Path) {
    let _ = std::fs::remove_file(document);
    if let Some(dir) = document.parent()
        && dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("ramharness-denials-"))
    {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(windows)]
#[derive(Debug, Default, serde::Deserialize)]
struct DenialDocument {
    #[serde(default)]
    denials: Vec<DenialRecord>,
    #[serde(default)]
    summary: Option<DenialSummary>,
}

#[cfg(windows)]
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DenialSummary {
    #[serde(default)]
    denied_resources_truncated: bool,
}

#[cfg(windows)]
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
#[cfg(windows)]
fn denials_from_metadata(metadata: Option<&ExecutionMetadata>) -> (Vec<Denial>, Vec<String>) {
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
    remove_denial_files(Path::new(&capture.output_path));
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

/// Bubblewrap and Seatbelt have no denial stream: the kernel refuses the
/// operation and the program prints why. Turn the common refusal messages into
/// structured denials so a model sees an operation and a path rather than an
/// opaque exit code.
#[cfg(not(windows))]
fn denials_from_stderr(stderr: &[u8]) -> Vec<Denial> {
    let text = String::from_utf8_lossy(stderr);
    let mut denials = Vec::new();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let marker = if lower.contains("read-only file system") {
            "read-only file system"
        } else if lower.contains("permission denied") {
            "permission denied"
        } else if lower.contains("operation not permitted") {
            "operation not permitted"
        } else {
            continue;
        };
        let access = denial_access(&lower);
        let path = denial_path(line, marker);
        denials.push(Denial::new(path, access, line.trim().to_string()));
    }
    denials
}

#[cfg(not(windows))]
fn denial_access(line: &str) -> String {
    if line.contains("cannot create")
        || line.contains("cannot remove")
        || line.contains("cannot rename")
        || line.contains("cannot touch")
        || line.contains("cannot mkdir")
        || line.contains("read-only file system")
        || line.contains("for writing")
        || line.contains("touch:")
        || line.contains("mkdir:")
        || line.contains("tee:")
        || ((line.contains("sh:") || line.contains("bash:") || line.contains("zsh:"))
            && (line.contains("operation not permitted") || line.contains("permission denied")))
    {
        "write".to_string()
    } else if line.contains("rm:") || line.contains("unlink:") || line.contains("cannot delete") {
        "delete".to_string()
    } else if line.contains("cannot execute") || line.contains("not executable") {
        "execute".to_string()
    } else if line.contains("cannot open")
        || line.contains("cannot stat")
        || line.contains("cannot read")
        || line.contains("cat:")
        || line.contains("head:")
        || line.contains("tail:")
        || line.contains("grep:")
        || line.contains("sed:")
        || line.contains("awk:")
        || line.contains("stat:")
    {
        "read".to_string()
    } else if line.contains("ls:") {
        "enumerate".to_string()
    } else {
        "other".to_string()
    }
}

#[cfg(not(windows))]
fn denial_path(line: &str, marker: &str) -> Option<String> {
    let position = line.to_ascii_lowercase().find(marker)?;
    let prefix = line.get(..position)?.trim_end();
    let token = prefix.split_whitespace().next_back()?;
    let token = token.trim_end_matches(':');
    let token = token.trim_matches(['\'', '"']);
    if token.contains('/') || token.contains('\\') {
        Some(token.to_string())
    } else {
        None
    }
}

#[cfg(windows)]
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

    #[test]
    fn a_bubblewrap_namespace_failure_explains_apparmor() {
        let mut stderr = b"bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted\n".to_vec();
        let mut warnings = Vec::new();
        explain_namespace_failure(&mut stderr, &mut warnings);
        let text = String::from_utf8_lossy(&stderr);
        assert!(
            text.contains("apparmor_restrict_unprivileged_userns"),
            "{text}"
        );
        assert_eq!(warnings.len(), 1);
        explain_namespace_failure(&mut stderr, &mut warnings);
        assert_eq!(warnings.len(), 1, "added once");

        let mut plain = b"ls: cannot access x".to_vec();
        explain_namespace_failure(&mut plain, &mut warnings);
        assert_eq!(plain, b"ls: cannot access x".to_vec());
    }

    #[test]
    fn git_without_a_null_device_gets_an_explanation_once() {
        let mut stderr =
            b"fatal: could not open '/dev/null' for reading and writing: Permission denied\n"
                .to_vec();
        let mut warnings = Vec::new();
        explain_null_device_failure(&mut stderr, &mut warnings);
        explain_null_device_failure(&mut stderr, &mut warnings);
        assert!(String::from_utf8_lossy(&stderr).contains(NULL_DEVICE_HINT));
        assert_eq!(warnings.len(), 1);
    }

    use mxc_sdk::v1::BubblewrapNetworkSupport;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;
    use std::time::Duration;

    fn workspace() -> PathBuf {
        std::path::absolute(std::env::temp_dir())
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("ramharness-mxc-backend-test")
    }

    #[cfg(windows)]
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
        .unwrap_or_else(|error| panic!("command spec: {error}"))
    }

    #[cfg(not(windows))]
    fn spec() -> CommandSpec {
        CommandSpec::new(
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "echo hi".to_string(),
            ],
            workspace(),
            Duration::from_secs(30),
        )
        .unwrap_or_else(|error| panic!("command spec: {error}"))
    }

    #[cfg(windows)]
    fn policy() -> SandboxPolicy {
        SandboxPolicy::windows_process_container(workspace())
            .with_denied_path(workspace().join(".env"))
    }

    #[cfg(not(windows))]
    fn policy() -> SandboxPolicy {
        SandboxPolicy::unix_process(workspace()).with_denied_path(workspace().join(".env"))
    }

    fn platform(methods: &[&str]) -> PlatformSupport {
        PlatformSupport {
            is_supported: true,
            available_methods: methods.iter().map(|method| (*method).to_string()).collect(),
            ..PlatformSupport::default()
        }
    }

    #[test]
    fn probe_invariants_hold_on_this_host() {
        let probe = MxcProbe::detect();
        assert_eq!(probe.is_available(), probe.containment().is_some());
        assert_eq!(probe.is_available(), probe.reason().is_none());
        if let Some(reason) = probe.reason() {
            assert!(
                !reason.is_empty(),
                "an unavailable probe must explain itself"
            );
        }
        let diagnostics = probe.diagnostics();
        assert!(diagnostics["supported"].is_boolean());
        assert!(diagnostics["minimum_windows_build"].is_number());
    }

    #[cfg(windows)]
    #[test]
    fn windows_build_gate_fails_closed_below_windows_11() {
        let support = platform(&[PROCESS_CONTAINER_BACKEND]);
        let (containment, reason) = choose_containment(&support, Some(19_045));
        assert_eq!(containment, None);
        let reason = reason.unwrap_or_default();
        assert!(reason.contains("Windows 11"), "got: {reason}");
        assert!(reason.contains("19045"), "got: {reason}");

        let (containment, reason) = choose_containment(&support, Some(22_621));
        assert_eq!(containment, Some(MxcContainment::ProcessContainer));
        assert_eq!(reason, None);
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_windows_build_fails_closed() {
        let support = platform(&[PROCESS_CONTAINER_BACKEND]);
        let (containment, reason) = choose_containment(&support, None);
        assert_eq!(containment, None);
        assert!(reason.unwrap_or_default().contains("build number"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_prefers_bubblewrap_and_explains_a_missing_one() {
        let (containment, reason) = choose_containment(&platform(&[BUBBLEWRAP_BACKEND]), None);
        assert_eq!(containment, Some(MxcContainment::Bubblewrap));
        assert_eq!(reason, None);

        let (containment, reason) = choose_containment(&platform(&["lxc"]), None);
        assert_eq!(containment, None);
        assert!(reason.unwrap_or_default().contains("bubblewrap"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_requires_seatbelt() {
        let (containment, reason) = choose_containment(&platform(&[SEATBELT_BACKEND]), None);
        assert_eq!(containment, Some(MxcContainment::Seatbelt));
        assert_eq!(reason, None);

        let (containment, reason) = choose_containment(&platform(&[]), None);
        assert_eq!(containment, None);
        assert!(reason.unwrap_or_default().contains("seatbelt"));
    }

    #[test]
    fn filesystem_roots_are_copied_verbatim() {
        std::fs::create_dir_all(workspace()).unwrap_or_else(|error| panic!("workspace: {error}"));
        std::fs::write(workspace().join(".env"), "A=1")
            .unwrap_or_else(|error| panic!("env: {error}"));
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        let filesystem = request.filesystem.unwrap_or_else(|| panic!("filesystem"));
        assert_eq!(
            filesystem.readwrite_paths,
            vec![workspace().display().to_string()]
        );
        assert_eq!(
            filesystem.denied_paths,
            vec![workspace().join(".env").display().to_string()]
        );
        assert_eq!(filesystem.clear_policy_on_exit, Some(true));
    }

    fn host_containment() -> MxcContainment {
        #[cfg(windows)]
        {
            MxcContainment::ProcessContainer
        }
        #[cfg(target_os = "linux")]
        {
            MxcContainment::Bubblewrap
        }
        #[cfg(target_os = "macos")]
        {
            MxcContainment::Seatbelt
        }
    }

    #[test]
    fn network_is_denied_by_default_and_explicitly_allowable() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        let network = request.network.unwrap_or_else(|| panic!("network"));
        let egress = network.egress.unwrap_or_else(|| panic!("egress"));
        assert_eq!(egress.default, Some(NetworkAction::Deny));
        let ingress = network.ingress.unwrap_or_else(|| panic!("ingress"));
        assert_eq!(ingress.host_loopback, Some(NetworkAction::Deny));

        let allowed = policy().with_network(NetworkMode::Allow);
        let request = build_request(&spec(), &allowed, &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        let network = request.network.unwrap_or_else(|| panic!("network"));
        assert_eq!(
            network.egress.unwrap_or_else(|| panic!("egress")).default,
            Some(NetworkAction::Allow)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_network_allow_fails_closed_without_slirp() {
        let mut support = platform(&[]);
        support.bubblewrap_network = Some(BubblewrapNetworkSupport {
            proxy_enforcement: ProxyEnforcement::Unsupported,
            warnings: vec!["slirp4netns not found".to_string()],
        });
        let probe = MxcProbe {
            support,
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let policy = policy().with_network(NetworkMode::Allow);
        let error = build_request(&spec(), &policy, &probe, None)
            .err()
            .unwrap_or_else(|| panic!("network allow must fail closed without slirp"));
        match error {
            SandboxError::Unavailable { reason, .. } => {
                assert!(reason.contains("slirp4netns"), "got: {reason}");
                assert!(reason.contains("iptables"), "got: {reason}");
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn an_unenforceable_egress_proxy_fails_closed() {
        let mut support = platform(&[]);
        support.bubblewrap_network = Some(BubblewrapNetworkSupport {
            proxy_enforcement: ProxyEnforcement::Unsupported,
            warnings: vec!["slirp4netns not found".to_string()],
        });
        let probe = MxcProbe {
            support,
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let policy = policy()
            .with_network(NetworkMode::Allow)
            .with_network_proxy("http://127.0.0.1:8080");
        let error = build_request(&spec(), &policy, &probe, None)
            .err()
            .unwrap_or_else(|| panic!("proxy must fail closed"));
        match error {
            SandboxError::Unavailable { reason, .. } => {
                assert!(reason.contains("cannot enforce"), "got: {reason}");
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn an_enforceable_proxy_is_copied_into_the_request() {
        let mut support = platform(&[]);
        support.bubblewrap_network = Some(BubblewrapNetworkSupport {
            proxy_enforcement: ProxyEnforcement::Supported,
            warnings: Vec::new(),
        });
        let probe = MxcProbe {
            support,
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let policy = policy()
            .with_network(NetworkMode::Allow)
            .with_network_proxy("http://127.0.0.1:8080");
        let request = build_request(&spec(), &policy, &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        let runtime = request
            .network
            .and_then(|network| network.runtime_config)
            .unwrap_or_else(|| panic!("runtime config"));
        assert_eq!(
            runtime.network_proxy,
            Some("http://127.0.0.1:8080".to_string())
        );
    }

    #[test]
    fn an_unavailable_probe_is_refused_before_launch() {
        let probe = MxcProbe {
            support: PlatformSupport::default(),
            containment: None,
            windows_build: None,
            reason: Some("no containment backend".to_string()),
        };
        let error = build_request(&spec(), &policy(), &probe, None)
            .err()
            .unwrap_or_else(|| panic!("unavailable probe must be refused"));
        assert!(matches!(
            error,
            SandboxError::Unavailable { backend: "mxc", .. }
        ));
    }

    #[cfg(windows)]
    #[test]
    fn the_environment_is_verbatim_and_disables_inheritance() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        assert_eq!(request.inherit_default_environment, Some(false));
        let environment = request.environment.unwrap_or_else(|| panic!("environment"));
        let names: Vec<&str> = environment.iter().map(|(key, _)| key.as_str()).collect();
        assert!(names.contains(&"SystemDrive"));
        assert!(names.contains(&"LOCALAPPDATA"));
        assert!(!names.contains(&"USERPROFILE"));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_environment_is_verbatim_and_has_a_path() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        assert_eq!(request.inherit_default_environment, Some(false));
        let environment = request.environment.unwrap_or_else(|| panic!("environment"));
        let names: Vec<&str> = environment.iter().map(|(key, _)| key.as_str()).collect();
        assert!(names.contains(&"PATH"));
        assert!(names.contains(&"HOME"));
    }

    #[cfg(windows)]
    #[test]
    fn the_command_line_round_trips_windows_argv() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        assert_eq!(request.command, "cmd.exe /d /c \"echo hi\"");
        assert_eq!(request.timeout_ms, Some(30_000));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_command_line_round_trips_posix_argv() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        assert_eq!(request.command, "'/bin/sh' '-c' 'echo hi'");
        assert_eq!(request.timeout_ms, Some(30_000));
    }

    #[test]
    fn a_policy_without_the_launch_environment_is_refused() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let bare = SandboxPolicy::new(workspace());
        let error = build_request(&spec(), &bare, &probe, None)
            .err()
            .unwrap_or_else(|| panic!("missing environment"));
        assert!(matches!(
            error,
            SandboxError::Backend { backend: "mxc", .. }
        ));
    }

    #[test]
    fn a_working_directory_outside_the_roots_is_refused() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let elsewhere = CommandSpec::new(
            spec().argv().to_vec(),
            workspace().join("..").join("outside"),
            Duration::from_secs(5),
        )
        .unwrap_or_else(|error| panic!("spec: {error}"));
        let error = build_request(&elsewhere, &policy(), &probe, None)
            .err()
            .unwrap_or_else(|| panic!("outside cwd"));
        assert!(matches!(
            error,
            SandboxError::Backend { backend: "mxc", .. }
        ));
    }

    #[cfg(windows)]
    #[test]
    fn the_ui_policy_follows_the_desktop_flag() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(host_containment()),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        let ui = request.ui.unwrap_or_else(|| panic!("ui"));
        assert!(!ui.disable);
        assert_eq!(ui.clipboard, ClipboardPolicy::None);
        assert!(!ui.allow_input_injection);

        let closed = policy().with_desktop_access(false);
        let request = build_request(&spec(), &closed, &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        assert!(request.ui.unwrap_or_else(|| panic!("ui")).disable);
    }

    #[cfg(windows)]
    #[test]
    fn denial_capture_is_opt_in_and_only_for_process_container() {
        let probe = MxcProbe {
            support: platform(&[]),
            containment: Some(MxcContainment::ProcessContainer),
            windows_build: None,
            reason: None,
        };
        let request = build_request(&spec(), &policy(), &probe, None)
            .unwrap_or_else(|error| panic!("request: {error}"));
        match request.containment {
            Containment::ProcessContainer(config) => assert!(config.capture_denials.is_none()),
            other => panic!("unexpected containment: {other:?}"),
        }

        let capturing = policy().with_denial_capture(true);
        let path = denial_document_path();
        assert!(path.parent().is_some_and(Path::is_dir));
        let request = build_request(&spec(), &capturing, &probe, Some(&path))
            .unwrap_or_else(|error| panic!("request: {error}"));
        match request.containment {
            Containment::ProcessContainer(config) => {
                let capture = config.capture_denials.unwrap_or_else(|| panic!("capture"));
                assert_eq!(capture.mode, CaptureDenialsMode::Block);
                assert_eq!(capture.output_path, Some(path.display().to_string()));
                assert!(!capture.retain_etl);
            }
            other => panic!("unexpected containment: {other:?}"),
        }
        // MXC's verbose copy beside the document goes with the folder.
        let verbose = path.with_file_name("denials.42_ab.verbose.json");
        std::fs::write(&verbose, "{}").unwrap_or_else(|error| panic!("{error}"));
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        remove_denial_files(&path);
        assert!(!dir.exists());
    }

    #[cfg(windows)]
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
        let parsed: DenialDocument =
            serde_json::from_value(document).unwrap_or_else(|error| panic!("document: {error}"));
        let record = parsed.denials.first().unwrap_or_else(|| panic!("record"));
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

    #[cfg(not(windows))]
    #[test]
    fn unix_denial_messages_become_structured_denials() {
        let stderr = b"/bin/sh: 1: cannot create /tmp/outside/escape.txt: Permission denied\n";
        let denials = denials_from_stderr(stderr);
        let denial = denials.first().unwrap_or_else(|| panic!("denial"));
        assert_eq!(denial.access, "write");
        assert_eq!(denial.path.as_deref(), Some("/tmp/outside/escape.txt"));

        let read = denials_from_stderr(b"cat: /etc/shadow: Permission denied\n");
        assert_eq!(
            read.first().map(|denial| denial.access.as_str()),
            Some("read")
        );
    }

    #[test]
    fn telemetry_is_explicitly_disabled_for_every_entry_point() {
        assert_eq!(
            run_options().telemetry,
            Some(TelemetryConfig {
                enabled: Some(false)
            })
        );
        assert_eq!(
            spawn_options().telemetry,
            Some(TelemetryConfig {
                enabled: Some(false)
            })
        );
        assert_eq!(
            pty_options().telemetry,
            Some(TelemetryConfig {
                enabled: Some(false)
            })
        );
    }
}
