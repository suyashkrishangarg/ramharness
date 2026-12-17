//! A shell started ahead of the next call.
//!
//! Windows PowerShell takes about 570 ms to start inside MXC, more than most
//! commands it runs. Every PowerShell call therefore starts the shell first
//! and sends the script on stdin ([`crate::shell::Shell::stdin_argv`]). A
//! session keeps one such shell ready at the workspace root: a call takes it,
//! and its replacement starts after the call ends, while the model thinks
//! about the result. A call that finds none ready starts its own the same
//! way, so a warm call and a cold one run identically.
//!
//! `RAMHARNESS_SHELL_STANDBY=0` turns the ready shell off.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use ram_sandbox::CommandSpec;
use ram_sandbox::Prestarted;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxPolicy;

/// How long a ready shell waits for a call before it is replaced.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

/// The ready shell of one session.
pub(crate) struct Standby {
    slot: Mutex<Option<Ready>>,
    starting: AtomicBool,
    enabled: bool,
}

struct Ready {
    process: Box<dyn Prestarted>,
    program: PathBuf,
    born: Instant,
}

impl Standby {
    pub(crate) fn new() -> Self {
        Self {
            slot: Mutex::new(None),
            starting: AtomicBool::new(false),
            enabled: std::env::var("RAMHARNESS_SHELL_STANDBY").map_or(true, |value| value != "0"),
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    /// The ready shell for `program`, if there is one younger than [`IDLE`].
    /// An older or different one is dropped, which stops it.
    pub(crate) fn take(&self, program: &Path) -> Option<Box<dyn Prestarted>> {
        let ready = self.lock().take()?;
        (ready.program == program && ready.born.elapsed() < IDLE).then_some(ready.process)
    }

    /// Starts a replacement on a background thread, unless one is ready or
    /// already starting. `spec` runs at the workspace root and its timeout
    /// covers [`IDLE`] plus the longest call.
    pub(crate) fn refill(
        self: &Arc<Self>,
        backend: Arc<dyn SandboxBackend>,
        policy: SandboxPolicy,
        spec: CommandSpec,
        program: PathBuf,
    ) {
        if !self.enabled || self.lock().is_some() || self.starting.swap(true, Ordering::SeqCst) {
            return;
        }
        let standby = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("ramharness-shell-standby".to_string())
            .spawn(move || {
                if let Some(Ok(process)) = backend.prestart(&spec, &policy) {
                    let mut slot = standby.lock();
                    if slot.is_none() {
                        *slot = Some(Ready {
                            process,
                            program,
                            born: Instant::now(),
                        });
                    }
                }
                standby.starting.store(false, Ordering::SeqCst);
            });
        if started.is_err() {
            self.starting.store(false, Ordering::SeqCst);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Ready>> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
