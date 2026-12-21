//! Trusted AppContainer launcher helper binary for Windows 10/11.
//!
//! Provides a standalone command-line entry point to launch processes
//! inside an AppContainer sandbox with Job Object process management.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::path::PathBuf;
    use std::time::Duration;

    use ram_sandbox::{
        AppContainerBackend, AppContainerLimits, CommandSpec, ExitOutcome, SandboxBackend,
        SandboxPolicy, host_system_root,
    };

    let args: Vec<String> = std::env::args().collect();
    if args.len() <= 1 || args[1] == "--help" {
        eprintln!(
            "Usage: ram-appcontainer-helper [options] -- <program> [args...]\n\
             Options:\n\
               --profile <name>      AppContainer profile name\n\
               --workspace <path>    Writable workspace directory\n\
               --readonly <path>     Read-only root directory\n\
               --cwd <path>          Working directory (default: workspace or .)\n\
               --timeout-ms <ms>     Timeout in milliseconds (default: 30000)\n\
               --max-processes <n>   Max active processes limit\n\
               --max-memory-mb <mb>  Max job memory limit in megabytes\n\
               --check               Check AppContainer support and exit"
        );
        return Ok(());
    }

    if args.iter().any(|a| a == "--check") {
        let backend = AppContainerBackend::new("ramharness_check_probe")?;
        let sid = backend.profile().sid_string().to_string();
        println!("{{\"available\": true, \"backend\": \"appcontainer\", \"sid\": \"{sid}\"}}");
        return Ok(());
    }

    let mut profile_name = format!("ramharness_helper_{}", std::process::id());
    let mut workspace: Option<PathBuf> = None;
    let mut readonly_roots: Vec<PathBuf> = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut timeout_ms = 30000u64;
    let mut max_processes: Option<u32> = None;
    let mut max_memory_mb: Option<u64> = None;
    let mut command_argv: Vec<String> = Vec::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                command_argv = args[i + 1..].to_vec();
                break;
            }
            "--profile" => {
                i += 1;
                if i < args.len() {
                    profile_name = args[i].clone();
                }
            }
            "--workspace" => {
                i += 1;
                if i < args.len() {
                    workspace = Some(PathBuf::from(&args[i]));
                }
            }
            "--readonly" => {
                i += 1;
                if i < args.len() {
                    readonly_roots.push(PathBuf::from(&args[i]));
                }
            }
            "--cwd" => {
                i += 1;
                if i < args.len() {
                    cwd = Some(PathBuf::from(&args[i]));
                }
            }
            "--timeout-ms" => {
                i += 1;
                if i < args.len() {
                    timeout_ms = args[i].parse().unwrap_or(30000);
                }
            }
            "--max-processes" => {
                i += 1;
                if i < args.len() {
                    max_processes = args[i].parse().ok();
                }
            }
            "--max-memory-mb" => {
                i += 1;
                if i < args.len() {
                    max_memory_mb = args[i].parse().ok();
                }
            }
            _ => {
                command_argv.push(args[i].clone());
            }
        }
        i += 1;
    }

    if command_argv.is_empty() {
        eprintln!("Error: no command specified to execute.");
        std::process::exit(1);
    }

    let ws =
        workspace.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let run_cwd = cwd.unwrap_or_else(|| ws.clone());

    let sys_root = host_system_root();
    let mut policy = SandboxPolicy::windows_process_container(&ws);
    for ro in readonly_roots {
        policy = policy.with_readonly_root(ro);
    }
    if !policy.readonly_roots.iter().any(|r| r == &sys_root) {
        policy = policy.with_readonly_root(&sys_root);
    }

    let limits = AppContainerLimits {
        active_process_limit: max_processes,
        job_memory_limit_bytes: max_memory_mb.map(|mb| mb * 1024 * 1024),
        ..Default::default()
    };

    let backend = AppContainerBackend::new(profile_name)?.with_limits(limits);
    let spec = CommandSpec::new(command_argv, run_cwd, Duration::from_millis(timeout_ms))?;

    let outcome = backend.execute(&spec, &policy)?;
    // `process::exit` below runs no destructors: without this the profile and
    // every access it was granted would stay on the machine.
    drop(backend);

    // Emit stdout and stderr from child
    if !outcome.stdout.is_empty() {
        use std::io::Write;
        let _ = std::io::stdout().write_all(&outcome.stdout);
    }
    if !outcome.stderr.is_empty() {
        use std::io::Write;
        let _ = std::io::stderr().write_all(&outcome.stderr);
    }

    match outcome.outcome {
        ExitOutcome::Exited(code) => std::process::exit(code),
        ExitOutcome::TimedOut => {
            eprintln!("Process timed out after {timeout_ms} ms");
            std::process::exit(124);
        }
        ExitOutcome::Killed => {
            eprintln!("Process killed");
            std::process::exit(137);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ram-appcontainer-helper is only available on Windows");
    std::process::exit(1);
}
