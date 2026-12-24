//! Live MXC containment tests: exec, filesystem and network on every host.
//!
//! This suite is the C3.1 acceptance evidence. A test skips only when the probe
//! reports no usable containment backend; on a host with a backend it must
//! pass. Denial capture is enabled only in tests that expect a refusal because
//! Windows records it with an ETW trace per run.

#![cfg(any(windows, target_os = "linux", target_os = "macos"))]

use std::io::Read;
use std::io::Write;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::thread;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use ram_sandbox::CancelToken;
use ram_sandbox::CommandOutcome;
use ram_sandbox::CommandSpec;
use ram_sandbox::ExitOutcome;
use ram_sandbox::MxcBackend;
use ram_sandbox::MxcProbe;
use ram_sandbox::MxcRun;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxPolicy;

fn backend() -> Option<MxcBackend> {
    let probe = MxcProbe::detect();
    if !probe.is_available() {
        eprintln!(
            "skipping: MXC is unavailable on this host: {}",
            probe.reason().unwrap_or("no reason reported")
        );
        return None;
    }
    eprintln!(
        "MXC containment: {} (windows build {:?}, proxy enforcement {:?})",
        probe.backend_name(),
        probe.windows_build(),
        probe.proxy_enforcement()
    );
    Some(MxcBackend::with_probe(probe))
}

/// Serializes live runs.
///
/// ProcessContainer installs per-run network rules; two containers starting at
/// once can abort each other's loopback connections. Denial capture also costs
/// a global ETW trace per run. One live sandbox at a time keeps the suite
/// deterministic without changing what it proves.
fn live_guard() -> std::sync::MutexGuard<'static, ()> {
    static LIVE: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    match LIVE.get_or_init(|| std::sync::Mutex::new(())).lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn root_of(temp: &tempfile::TempDir) -> PathBuf {
    #[cfg(windows)]
    {
        // `canonicalize` returns a verbatim `\\?\C:\...` path on Windows, and
        // cmd.exe refuses that as a working directory. The temp path is
        // already absolute, so use it unchanged.
        temp.path().to_path_buf()
    }
    #[cfg(unix)]
    {
        match temp.path().canonicalize() {
            Ok(path) => path,
            Err(_) => temp.path().to_path_buf(),
        }
    }
}

fn policy(root: &Path) -> SandboxPolicy {
    #[cfg(windows)]
    {
        SandboxPolicy::windows_process_container(root)
    }
    #[cfg(unix)]
    {
        SandboxPolicy::unix_process(root)
    }
}

fn shell(script: &str, cwd: &Path) -> CommandSpec {
    #[cfg(windows)]
    let argv = vec![
        "cmd.exe".to_string(),
        "/d".to_string(),
        "/c".to_string(),
        script.to_string(),
    ];
    #[cfg(unix)]
    let argv = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];
    match CommandSpec::new(argv, cwd, Duration::from_secs(60)) {
        Ok(spec) => spec,
        Err(error) => panic!("command spec: {error}"),
    }
}

fn curl(host: &str, port: u16, cwd: &Path) -> CommandSpec {
    // The system curl: the sandbox reads only the operating system's folders,
    // so a Homebrew curl first on PATH (`/usr/local` on Intel Macs) cannot
    // load its libraries.
    let program = if Path::new("/usr/bin/curl").is_file() {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let argv = vec![
        program.to_string(),
        "--silent".to_string(),
        "--show-error".to_string(),
        "--max-time".to_string(),
        "5".to_string(),
        format!("http://{host}:{port}/"),
    ];
    match CommandSpec::new(argv, cwd, Duration::from_secs(30)) {
        Ok(spec) => spec,
        Err(error) => panic!("curl spec: {error}"),
    }
}

struct HttpServer {
    addr: SocketAddr,
    handle: JoinHandle<bool>,
}

impl HttpServer {
    /// Starts a one-shot HTTP server that answers `ok` and records whether any
    /// client reached it before `wait`.
    fn start(wait: Duration) -> Self {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
            Ok(listener) => listener,
            Err(error) => panic!("bind: {error}"),
        };
        if let Err(error) = listener.set_nonblocking(true) {
            panic!("nonblocking: {error}");
        }
        let addr = match listener.local_addr() {
            Ok(addr) => addr,
            Err(error) => panic!("local addr: {error}"),
        };
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + wait;
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Windows hands on the listener's mode. Closing with the
                        // request unread would abort the connection.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut request = [0u8; 1024];
                        let _ = stream.read(&mut request);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                        let _ = stream.flush();
                        return true;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return false;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => return false,
                }
            }
        });
        Self { addr, handle }
    }

    fn port(&self) -> u16 {
        self.addr.port()
    }

    fn joined(self) -> bool {
        self.handle.join().unwrap_or(false)
    }
}

/// The outcome, or `None` (the test is skipped, with the reason printed)
/// when MXC refuses because this Windows build lacks what the policy asks
/// for: native denial capture (build 26100 needs a Microsoft-signed `plm.exe`
/// in a protected folder) or host-loopback ingress. MXC failing closed there
/// is the correct behaviour; any other error fails the test.
fn supported_here(outcome: Result<CommandOutcome, String>) -> Option<CommandOutcome> {
    match outcome {
        Ok(outcome) => Some(outcome),
        Err(message)
            if message.contains("is not supported by this version of Windows")
                || message.contains("captureDenials fallback") =>
        {
            eprintln!("skipping on this Windows build: {message}");
            None
        }
        Err(message) => panic!("run: {message}"),
    }
}

fn describe(outcome: &CommandOutcome) -> String {
    format!(
        "outcome={:?} stdout={:?} stderr={:?} denials={:?} warnings={:?}",
        outcome.outcome,
        outcome.stdout_lossy(),
        outcome.stderr_lossy(),
        outcome.denials,
        outcome.warnings
    )
}

/// Finds a structured violation for `operation` whose path the policy refuses.
///
/// MXC reports every access check, including speculative probes of `C:\`, the
/// registry and the console, and on Windows it may report the denied ancestor
/// directory rather than the final file. What matters for the contract is that
/// the refusal is structured: it names the operation and a filesystem path the
/// policy does not allow.
fn structured_violation(
    outcome: &CommandOutcome,
    operation: &str,
    policy: &SandboxPolicy,
) -> ram_sandbox::SandboxViolation {
    outcome
        .violations()
        .into_iter()
        .find(|violation| {
            (violation.operation == operation
                || (operation == "write" && violation.operation == "other"))
                && violation.path.as_deref().is_some_and(|path| {
                    is_filesystem_path(path)
                        && if operation == "read" {
                            !policy.allows_read(Path::new(path))
                        } else {
                            !policy.allows_write(Path::new(path))
                        }
                })
        })
        .unwrap_or_else(|| {
            panic!(
                "no structured {operation} violation with a refused filesystem path in {:?}",
                outcome.denials
            )
        })
}

fn is_filesystem_path(path: &str) -> bool {
    #[cfg(windows)]
    {
        path.len() >= 3 && path.as_bytes()[1] == b':'
    }
    #[cfg(unix)]
    {
        path.starts_with('/')
    }
}

#[test]
fn exec_runs_inside_the_sandbox() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let outcome = backend
        .execute(&shell("echo hello-from-mxc", &root), &policy(&root))
        .unwrap_or_else(|error| panic!("run: {error}"));
    assert!(outcome.success(), "{}", describe(&outcome));
    assert!(outcome.stdout_lossy().contains("hello-from-mxc"));
    assert_eq!(outcome.backend, "mxc");
}

#[test]
fn a_read_inside_the_root_is_allowed() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    std::fs::write(root.join("notes.txt"), "sandbox-read-ok\n")
        .unwrap_or_else(|error| panic!("write fixture: {error}"));

    #[cfg(windows)]
    let script = "type notes.txt";
    #[cfg(unix)]
    let script = "cat notes.txt";

    let outcome = backend
        .execute(&shell(script, &root), &policy(&root))
        .unwrap_or_else(|error| panic!("run: {error}"));
    assert!(outcome.success(), "{}", describe(&outcome));
    assert!(outcome.stdout_lossy().contains("sandbox-read-ok"));
}

#[test]
fn a_write_inside_the_root_is_allowed() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);

    #[cfg(windows)]
    let script = "echo sandbox-write-ok> written.txt";
    #[cfg(unix)]
    let script = "printf 'sandbox-write-ok\\n' > written.txt";

    let outcome = backend
        .execute(&shell(script, &root), &policy(&root))
        .unwrap_or_else(|error| panic!("run: {error}"));
    assert!(outcome.success(), "{}", describe(&outcome));
    let written = std::fs::read_to_string(root.join("written.txt"))
        .unwrap_or_else(|error| panic!("read written file: {error}"));
    assert!(written.contains("sandbox-write-ok"));
}

#[test]
fn an_out_of_root_write_is_denied() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);

    // On Linux the sandbox replaces `/tmp` with a private tmpfs, so a sibling
    // of the workspace is not a useful escape target: the write succeeds
    // inside the throwaway mount. The user's home is a real host directory
    // that Bubblewrap does not bind, so a write there proves the boundary.
    #[cfg(windows)]
    let escape = root
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("ramharness-mxc-escape-{}.txt", std::process::id()));
    #[cfg(unix)]
    let escape = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home"))
        .join(format!("ramharness-mxc-escape-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&escape);

    #[cfg(windows)]
    let script = format!("echo nope > \"{}\"", escape.display());
    #[cfg(unix)]
    let script = format!("printf 'nope' > '{}'", escape.display());

    let outcome = backend
        .execute(&shell(&script, &root), &policy(&root))
        .unwrap_or_else(|error| panic!("run: {error}"));
    assert!(!escape.exists(), "the sandbox let a write escape");
    assert!(!outcome.success(), "{}", describe(&outcome));
}

#[test]
fn a_denied_write_returns_a_structured_violation() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let base = root_of(&temp);
    let workspace = base.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap_or_else(|error| panic!("workspace: {error}"));
    let blocked = base.join("blocked.txt");
    std::fs::write(&blocked, "protected\n")
        .unwrap_or_else(|error| panic!("write blocked fixture: {error}"));

    #[cfg(windows)]
    let script = format!("echo nope > \"{}\"", blocked.display());
    #[cfg(unix)]
    let script = format!("printf 'nope' > '{}'", blocked.display());

    let policy = policy(&base)
        .with_denied_path(&blocked)
        .with_denial_capture(true);
    let outcome = backend
        .execute(&shell(&script, &workspace), &policy)
        .map_err(|error| error.to_string());
    let Some(outcome) = supported_here(outcome) else {
        return;
    };
    assert!(!outcome.success(), "{}", describe(&outcome));
    assert!(!outcome.denials.is_empty(), "{}", describe(&outcome));
    assert_eq!(
        std::fs::read_to_string(&blocked).unwrap_or_default(),
        "protected\n",
        "the denied file was changed"
    );

    // MXC (as of December 2026) reports a refused write as read denials on
    // the target's ancestor folders, which the process could not traverse,
    // rather than as a write on the file. Either names the refused target.
    let violation = outcome
        .violations()
        .into_iter()
        .find(|violation| {
            violation.path.as_deref().is_some_and(|path| {
                is_filesystem_path(path)
                    && !policy.allows_write(Path::new(path))
                    && blocked.starts_with(Path::new(path.trim_end_matches('\\')))
            })
        })
        .unwrap_or_else(|| structured_violation(&outcome, "write", &policy));
    let path = violation
        .path
        .as_deref()
        .unwrap_or_else(|| panic!("violation has no path: {violation:?}"));
    assert!(!path.is_empty(), "violation path is empty");
}

#[test]
fn a_denied_read_returns_a_structured_violation() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let base = root_of(&temp);
    let workspace = base.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap_or_else(|error| panic!("workspace: {error}"));
    let blocked = base.join("blocked-read.txt");
    std::fs::write(&blocked, "outside-secret-value\n")
        .unwrap_or_else(|error| panic!("write blocked fixture: {error}"));

    #[cfg(windows)]
    let script = format!("type \"{}\"", blocked.display());
    #[cfg(unix)]
    let script = format!("cat '{}'", blocked.display());

    let policy = policy(&base)
        .with_denied_path(&blocked)
        .with_denial_capture(true);
    let outcome = backend
        .execute(&shell(&script, &workspace), &policy)
        .map_err(|error| error.to_string());
    let Some(outcome) = supported_here(outcome) else {
        return;
    };
    assert!(!outcome.success(), "{}", describe(&outcome));
    assert!(
        !outcome.stdout_lossy().contains("outside-secret-value"),
        "the sandbox leaked a read: {}",
        describe(&outcome)
    );

    let violation = structured_violation(&outcome, "read", &policy);
    let path = violation
        .path
        .as_deref()
        .unwrap_or_else(|| panic!("violation has no path: {violation:?}"));
    assert!(!path.is_empty(), "violation path is empty");
}

#[test]
fn network_is_denied_by_default() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let server = HttpServer::start(Duration::from_secs(3));

    let outcome = backend
        .execute(&curl("127.0.0.1", server.port(), &root), &policy(&root))
        .unwrap_or_else(|error| panic!("run: {error}"));
    assert!(!outcome.success(), "{}", describe(&outcome));
    assert!(
        !server.joined(),
        "the sandbox reached the host network while it was denied"
    );
}

#[test]
fn network_can_be_allowed_explicitly() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let allowed = policy(&root).with_network(ram_sandbox::NetworkMode::Allow);

    #[cfg(target_os = "linux")]
    if backend.probe().proxy_enforcement() == Some(false) {
        // The host lacks slirp4netns/iptables. MXC cannot build the egress
        // namespace, so the backend must fail closed rather than silently
        // narrow the policy to deny.
        let error = backend
            .execute(&curl("127.0.0.1", 9, &root), &allowed)
            .err()
            .unwrap_or_else(|| panic!("network allow must fail closed without slirp"));
        let message = format!("{error}");
        assert!(message.contains("slirp4netns"), "got: {message}");
        eprintln!("skipping allow path: {message}");
        return;
    }

    // Bubblewrap's slirp maps the host loopback to its gateway address; a
    // host-process backend reaches the host's loopback directly.
    #[cfg(target_os = "linux")]
    let host = "10.0.2.2";
    #[cfg(not(target_os = "linux"))]
    let host = "127.0.0.1";

    let server = HttpServer::start(Duration::from_secs(15));
    let outcome = backend
        .execute(&curl(host, server.port(), &root), &allowed)
        .map_err(|error| error.to_string());
    let Some(outcome) = supported_here(outcome) else {
        return;
    };
    assert!(outcome.success(), "{}", describe(&outcome));
    assert!(outcome.stdout_lossy().contains("ok"));
    assert!(
        server.joined(),
        "the allowed request never reached the host"
    );
}

#[test]
fn a_live_run_can_be_stopped_and_reaped() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let policy = policy(&root);

    #[cfg(windows)]
    let script = "for /L %i in (1,1,1000000000) do @rem";
    #[cfg(unix)]
    let script = "sleep 30";

    let spec = shell(script, &root);
    let mut run = MxcRun::start(&spec, &policy, backend.probe())
        .unwrap_or_else(|error| panic!("start: {error}"));
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        run.try_wait()
            .unwrap_or_else(|error| panic!("try_wait: {error}")),
        None,
        "the long-running command exited before it was stopped"
    );
    run.stop().unwrap_or_else(|error| panic!("stop: {error}"));
    let outcome = run.reap().unwrap_or_else(|error| panic!("reap: {error}"));
    assert!(!outcome.success(), "{}", describe(&outcome));
    assert!(
        outcome.duration < Duration::from_secs(20),
        "stop did not interrupt the run: {:?}",
        outcome.duration
    );
}

#[test]
fn a_cancelled_run_is_stopped_and_reported() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let policy = policy(&root);

    #[cfg(windows)]
    let script = "for /L %i in (1,1,1000000000) do @rem";
    #[cfg(unix)]
    let script = "sleep 30";

    let cancel = CancelToken::new();
    let signal = cancel.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        signal.cancel();
    });
    let started = Instant::now();
    let outcome = backend
        .execute_cancellable(&shell(script, &root), &policy, &cancel)
        .unwrap_or_else(|error| panic!("run: {error}"));
    canceller
        .join()
        .unwrap_or_else(|_| panic!("canceller panicked"));
    assert_eq!(
        outcome.outcome,
        ExitOutcome::Killed,
        "{}",
        describe(&outcome)
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "cancellation did not interrupt the run"
    );
}

#[test]
fn a_tapped_run_streams_its_output_before_it_ends() {
    let _guard = live_guard();
    let Some(backend) = backend() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = root_of(&temp);
    let policy = policy(&root);

    // Prints at once, then is busy for a few seconds before printing again. On
    // Windows cmd counts by itself: starting PowerShell is refused on some builds.
    #[cfg(windows)]
    let script =
        "echo first-line& (for /L %i in (1,1,1000000) do @if 1==2 echo no) & echo second-line";
    #[cfg(unix)]
    let script = "echo first-line; sleep 3; echo second-line";

    let cancel = CancelToken::with_output_tap();
    let watcher = cancel.clone();
    let seen = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let so_far = watcher.tapped().unwrap_or_default();
            if so_far.contains("first-line") {
                return so_far;
            }
            thread::sleep(Duration::from_millis(50));
        }
        String::new()
    });
    let outcome = backend
        .execute_cancellable(&shell(script, &root), &policy, &cancel)
        .unwrap_or_else(|error| panic!("run: {error}"));
    let early = seen.join().unwrap_or_else(|_| panic!("watcher panicked"));
    assert!(outcome.success(), "{}", describe(&outcome));
    assert!(
        early.contains("first-line"),
        "the tap saw nothing during the run"
    );
    assert!(
        !early.contains("second-line"),
        "seen only at the end: {early}"
    );
    assert!(outcome.stdout_lossy().contains("second-line"));
}
