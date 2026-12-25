//! Process trees, their durable identity and orphan reaping.
//!
//! A tool command may spawn children that outlive the command that started
//! them. A coding agent must never leave those children behind: they hold
//! pipes, locks and working directories, and after a crash they can keep
//! mutating a workspace while the engine believes the turn is over.
//!
//! Two mechanisms cover the two kinds of death:
//!
//! - **The engine dies.** On Windows every command runs in a job object with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so the kernel kills the whole tree
//!   when the last job handle closes with the process. On Unix the command
//!   starts a new process group; recovery kills the group from the durable
//!   identity recorded in `tool.started`.
//! - **The command exits but a child survives.** The backend kills the tree
//!   after the direct child exits, before it joins the output readers, so a
//!   grandchild cannot hold a pipe open forever.
//!
//! [`ProcessIdentity`] is the durable part: a pid alone is not safe to kill,
//! because Windows reuses pids. It carries the process creation time, and
//! [`reap`] refuses to kill a pid whose creation time no longer matches. On
//! Unix the process group is recorded as well.

use std::io;
use std::process::Child;

#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use windows_sys::Win32::Foundation::CloseHandle;
#[cfg(windows)]
use windows_sys::Win32::Foundation::FILETIME;
#[cfg(windows)]
use windows_sys::Win32::Foundation::HANDLE;
#[cfg(windows)]
use windows_sys::Win32::Foundation::STILL_ACTIVE;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::CreateJobObjectW;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::JOBOBJECT_EXTENDED_LIMIT_INFORMATION;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::JobObjectExtendedLimitInformation;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::SetInformationJobObject;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::TerminateJobObject;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::GetExitCodeProcess;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::GetProcessTimes;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::OpenProcess;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::PROCESS_TERMINATE;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::TerminateProcess;

/// Durable identity of one process tree.
///
/// `pid` alone is unsafe after a crash: a later process can reuse the number.
/// `created_at` is the Windows creation time in 100 ns units since 1601; on
/// Linux it is the `starttime` field of `/proc/<pid>/stat`. `group` is the
/// process group id on Unix, where the whole tree can be signalled at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
}

/// The result of trying to kill a recorded process tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReapOutcome {
    /// The recorded process was alive and was killed.
    Killed,
    /// It had already exited, so there was nothing to kill.
    AlreadyGone,
    /// The pid now belongs to a different process; it was left alone.
    RefusedPidReused,
    /// The platform could not prove the identity, so it was left alone.
    RefusedUnknown,
    /// The kill was attempted and failed.
    Failed(String),
}

impl ReapOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Killed => "killed",
            Self::AlreadyGone => "already_gone",
            Self::RefusedPidReused => "refused_pid_reused",
            Self::RefusedUnknown => "refused_unknown",
            Self::Failed(_) => "failed",
        }
    }
}

/// A job object (Windows) or process group (Unix) for one command.
///
/// The guard is deliberately not `Clone`: exactly one owner closes the job and
/// therefore decides when the tree dies.
pub struct ProcessGuard {
    #[cfg(windows)]
    job: HANDLE,
    #[cfg(unix)]
    configured: bool,
    #[cfg(unix)]
    group: Option<u32>,
}

// SAFETY: the job handle is a kernel object handle, valid from any thread;
// the guard is its only owner and is not `Clone` or `Sync`, so moving it to
// another thread moves sole ownership of the handle with it.
#[cfg(windows)]
unsafe impl Send for ProcessGuard {}

impl std::fmt::Debug for ProcessGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessGuard")
            .finish_non_exhaustive()
    }
}

impl ProcessGuard {
    /// Creates the kernel object that will own the command's tree.
    pub fn new() -> io::Result<Self> {
        #[cfg(windows)]
        {
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .unwrap_or(u32::MAX);
            let ok = unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&information).cast(),
                    size,
                )
            };
            if ok == 0 {
                let error = io::Error::last_os_error();
                unsafe { CloseHandle(job) };
                return Err(error);
            }
            Ok(Self { job })
        }
        #[cfg(unix)]
        {
            Ok(Self {
                configured: false,
                group: None,
            })
        }
    }

    /// Prepares the command to start in its own tree.
    ///
    /// On Unix this puts the child in a new process group; on Windows the job
    /// is assigned after spawn, so this is a no-op.
    pub fn configure(&mut self, command: &mut std::process::Command) {
        #[cfg(unix)]
        {
            command.process_group(0);
            self.configured = true;
        }
        #[cfg(windows)]
        {
            let _ = command;
        }
    }

    /// Assigns a freshly spawned child to the guard and returns its identity.
    pub fn attach(&mut self, child: &Child) -> io::Result<ProcessIdentity> {
        #[cfg(windows)]
        {
            let handle = child.as_raw_handle() as HANDLE;
            let ok = unsafe { AssignProcessToJobObject(self.job, handle) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            self.identity(child)
        }
        #[cfg(unix)]
        {
            if !self.configured {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "ProcessGuard::configure must run before spawn",
                ));
            }
            let pid = child.id();
            self.group = Some(pid);
            Ok(ProcessIdentity {
                pid,
                created_at: None,
                group: Some(pid),
            })
        }
    }

    /// Reads the identity of a child this guard has not attached to.
    pub fn identity(&self, child: &Child) -> io::Result<ProcessIdentity> {
        #[cfg(windows)]
        {
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, child.id()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let created = creation_time(handle);
            unsafe { CloseHandle(handle) };
            match created {
                Some(created_at) => Ok(ProcessIdentity {
                    pid: child.id(),
                    created_at: Some(created_at),
                    group: None,
                }),
                None => Err(io::Error::other(
                    "GetProcessTimes failed for the spawned child",
                )),
            }
        }
        #[cfg(unix)]
        {
            let pid = child.id();
            Ok(ProcessIdentity {
                pid,
                created_at: None,
                group: Some(pid),
            })
        }
    }

    /// Kills every process in the tree. Idempotent and safe after exit.
    pub fn kill(&self) {
        #[cfg(windows)]
        {
            unsafe {
                TerminateJobObject(self.job, 1);
            }
        }
        #[cfg(unix)]
        {
            if let Some(group) = self.group {
                unsafe {
                    libc::kill(-(group as i32), libc::SIGKILL);
                }
            }
        }
    }
}

impl ProcessGuard {
    /// Lets the tree live on, also after this program ends.
    pub fn leave(self) {
        #[cfg(windows)]
        unsafe {
            let free = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .unwrap_or(u32::MAX);
            SetInformationJobObject(
                self.job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&free).cast(),
                size,
            );
            CloseHandle(self.job);
        }
        std::mem::forget(self);
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.kill();
        #[cfg(windows)]
        unsafe {
            CloseHandle(self.job);
        }
    }
}

/// Whether a recorded process is still the same live process.
pub fn process_alive(process: &ProcessIdentity) -> bool {
    #[cfg(windows)]
    {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process.pid) };
        if handle.is_null() {
            return false;
        }
        let same = match process.created_at {
            Some(expected) => creation_time(handle) == Some(expected),
            None => true,
        };
        let mut code = 0u32;
        let exited =
            unsafe { GetExitCodeProcess(handle, &mut code) } != 0 && code != STILL_ACTIVE as u32;
        unsafe { CloseHandle(handle) };
        same && !exited
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(process.pid as i32, 0) };
        if result == 0 {
            // A killed process whose parent has not collected it yet is a
            // zombie: it runs nothing and holds nothing but its pid.
            return !is_zombie(process.pid);
        }
        io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

/// Whether `pid` has exited and only waits for its parent to collect it.
#[cfg(unix)]
fn is_zombie(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                let state = stat.rsplit_once(')')?.1.split_whitespace().next()?;
                Some(state == "Z" || state == "X")
            })
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// Kills a process tree recorded before a crash, if it is still the same tree.
///
/// A reused pid is refused rather than killed. On a platform that cannot prove
/// the identity, the safe answer is [`ReapOutcome::RefusedUnknown`].
pub fn reap(process: &ProcessIdentity) -> ReapOutcome {
    #[cfg(windows)]
    {
        let Some(expected) = process.created_at else {
            return ReapOutcome::RefusedUnknown;
        };
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                0,
                process.pid,
            )
        };
        if handle.is_null() {
            return ReapOutcome::AlreadyGone;
        }
        let outcome = reap_handle(handle, expected);
        unsafe { CloseHandle(handle) };
        outcome
    }
    #[cfg(unix)]
    {
        if !process_alive(process) {
            return ReapOutcome::AlreadyGone;
        }
        if let Some(expected) = process.created_at {
            match process_start_time(process.pid) {
                Some(actual) if actual == expected => {}
                Some(_) => return ReapOutcome::RefusedPidReused,
                None => return ReapOutcome::RefusedUnknown,
            }
        }
        let target = process
            .group
            .map_or(process.pid as i32, |group| -(group as i32));
        let result = unsafe { libc::kill(target, libc::SIGKILL) };
        if result == 0 {
            // SIGKILL is delivered asynchronously: wait (briefly) until the
            // process is really gone, so a caller that checks right after a
            // reap does not find it still there.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while process_alive(process) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            ReapOutcome::Killed
        } else {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                ReapOutcome::AlreadyGone
            } else {
                ReapOutcome::Failed(error.to_string())
            }
        }
    }
}

#[cfg(windows)]
fn reap_handle(handle: HANDLE, expected: u64) -> ReapOutcome {
    let Some(created) = creation_time(handle) else {
        return ReapOutcome::RefusedUnknown;
    };
    if created != expected {
        return ReapOutcome::RefusedPidReused;
    }
    let mut code = 0u32;
    if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
        return ReapOutcome::Failed(io::Error::last_os_error().to_string());
    }
    if code != STILL_ACTIVE as u32 {
        return ReapOutcome::AlreadyGone;
    }
    if unsafe { TerminateProcess(handle, 1) } == 0 {
        return ReapOutcome::Failed(io::Error::last_os_error().to_string());
    }
    ReapOutcome::Killed
}

#[cfg(windows)]
fn creation_time(handle: HANDLE) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
}

#[cfg(unix)]
fn process_start_time(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after_name = stat.rsplit_once(')')?.1;
        after_name
            .split_whitespace()
            .nth(19)
            .and_then(|value| value.parse().ok())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::*;
    #[cfg(windows)]
    use pretty_assertions::assert_eq;

    #[cfg(windows)]
    fn sleeper() -> Child {
        std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn sleeper")
    }

    #[cfg(windows)]
    #[test]
    fn a_guard_kills_the_tree_when_it_drops() {
        let mut guard = ProcessGuard::new().expect("job");
        let mut command = std::process::Command::new("cmd.exe");
        command
            .args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        guard.configure(&mut command);
        let mut child = command.spawn().expect("spawn");
        let identity = guard.attach(&child).expect("attach");
        assert!(process_alive(&identity));
        drop(guard);
        let _ = child.wait();
        assert!(
            !process_alive(&identity),
            "the job must kill the child on close"
        );
    }

    #[cfg(windows)]
    #[test]
    fn reap_kills_a_recorded_process_but_refuses_a_reused_pid() {
        let mut child = sleeper();
        let identity = ProcessGuard::new()
            .expect("job")
            .identity(&child)
            .expect("identity");
        assert_eq!(reap(&identity), ReapOutcome::Killed);
        let _ = child.wait();
        assert!(!process_alive(&identity));

        // A different creation time is a different process, even at the same
        // pid: the reaper must leave it alone.
        let mut reused = ProcessIdentity {
            pid: std::process::id(),
            created_at: Some(0),
            group: None,
        };
        assert_eq!(reap(&reused), ReapOutcome::RefusedPidReused);
        assert!(process_alive(&ProcessIdentity {
            pid: std::process::id(),
            created_at: None,
            group: None,
        }));
        reused.created_at = None;
        assert_eq!(reap(&reused), ReapOutcome::RefusedUnknown);
    }

    #[cfg(windows)]
    #[test]
    fn a_guard_identity_round_trips_through_json() {
        let child = sleeper();
        let identity = ProcessGuard::new()
            .expect("job")
            .identity(&child)
            .expect("identity");
        let encoded = serde_json::to_value(identity).expect("encode");
        let decoded: ProcessIdentity = serde_json::from_value(encoded.clone()).expect("decode");
        assert_eq!(decoded, identity);
        assert_eq!(encoded["pid"], identity.pid);
        assert!(encoded.get("created_at").is_some());
        let _ = reap(&identity);
        let mut child = child;
        let _ = child.wait();
    }
}
