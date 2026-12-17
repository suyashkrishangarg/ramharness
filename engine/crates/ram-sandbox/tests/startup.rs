//! Records how long it takes to start one sandboxed process.
//!
//! This is evidence, not a regression gate: the C3.1 acceptance criterion is
//! that sandbox start p50/p95 is recorded on each platform. Run it explicitly
//! with `cargo test -p ram-sandbox --test startup -- --ignored --nocapture`.
//!
//! Each sample includes container creation, policy compilation, process start,
//! waiting for exit and reaping. It excludes the one-time host probe and the
//! first, cold run.

#![cfg(any(windows, target_os = "linux", target_os = "macos"))]

use std::path::Path;
use std::time::Duration;
use std::time::Instant;

use ram_sandbox::CommandSpec;
use ram_sandbox::MxcBackend;
use ram_sandbox::MxcProbe;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxPolicy;

const SAMPLES: usize = 20;

fn spec(argv: &[&str], cwd: &Path) -> CommandSpec {
    let argv: Vec<String> = argv.iter().map(|part| (*part).to_string()).collect();
    match CommandSpec::new(argv, cwd, Duration::from_secs(60)) {
        Ok(spec) => spec,
        Err(error) => panic!("command spec: {error}"),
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

fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    let index = (sorted.len() * percent / 100).min(sorted.len() - 1);
    sorted[index]
}

/// The shells sampled: the minimal one, and on Windows also PowerShell,
/// whose own start dominates a `pwsh` tool call.
fn shells() -> Vec<(&'static str, Vec<&'static str>)> {
    #[cfg(windows)]
    {
        vec![
            ("cmd", vec!["cmd.exe", "/d", "/c", "echo started"]),
            (
                "powershell",
                vec![
                    r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "echo started",
                ],
            ),
        ]
    }
    #[cfg(unix)]
    {
        vec![("sh", vec!["/bin/sh", "-c", "echo started"])]
    }
}

#[test]
#[ignore = "records sandbox start latency; run explicitly with --ignored"]
fn sandbox_start_latency_is_recorded() {
    let probe = MxcProbe::detect();
    if !probe.is_available() {
        eprintln!(
            "skipping: MXC is unavailable on this host: {}",
            probe.reason().unwrap_or("no reason reported")
        );
        return;
    }
    let backend = MxcBackend::with_probe(probe);
    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let root = temp.path().to_path_buf();
    let policy = policy(&root);
    for (label, argv) in shells() {
        let spec = spec(&argv, &root);

        // One cold run so the recorded samples are all warm starts.
        let cold_started = Instant::now();
        let cold = backend
            .execute(&spec, &policy)
            .unwrap_or_else(|error| panic!("cold run: {error}"));
        assert!(cold.success(), "cold run failed: {cold:?}");
        let cold_elapsed = cold_started.elapsed();

        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            let started = Instant::now();
            let outcome = backend
                .execute(&spec, &policy)
                .unwrap_or_else(|error| panic!("run: {error}"));
            assert!(outcome.success(), "run failed: {outcome:?}");
            samples.push(started.elapsed());
        }
        samples.sort();

        let p50 = percentile(&samples, 50);
        let p95 = percentile(&samples, 95);
        println!(
            "mxc start of {label} on {}: cold={}ms samples={} min={}ms p50={}ms p95={}ms max={}ms",
            std::env::consts::OS,
            cold_elapsed.as_millis(),
            samples.len(),
            samples.first().unwrap_or(&Duration::ZERO).as_millis(),
            p50.as_millis(),
            p95.as_millis(),
            samples.last().unwrap_or(&Duration::ZERO).as_millis(),
        );

        // A start that takes longer than a minute is not a sandbox start
        // anymore; fail loudly so a broken host cannot quietly produce a bogus
        // number.
        assert!(
            p95 < Duration::from_secs(60),
            "sandbox start p95 is implausible: {p95:?}"
        );
    }
}
