//! Windows AppContainer sandbox backend.
//!
//! Provides first-class process containment for Windows 10 (and Windows 11)
//! using an AppContainer token, explicit directory ACL grants, zero network
//! capabilities by default, and a Job Object for process tree containment
//! and resource limits.

#![cfg(windows)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, LocalFree,
    SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ACCESS_MODE, ConvertSidToStringSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW,
    GetSecurityInfo, NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS, SE_FILE_OBJECT, SE_WINDOW_OBJECT,
    SetEntriesInAclW, SetNamedSecurityInfoW, SetSecurityInfo, TRUSTEE_IS_SID,
    TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, FreeSid, OBJECT_INHERIT_ACE,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, ReadFile,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::StationsAndDesktops::{GetProcessWindowStation, GetThreadDesktop};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentThreadId,
    GetExitCodeProcess, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use crate::backend::{SandboxBackend, SandboxError};
use crate::cancel::CancelToken;
use crate::command::{CommandOutcome, CommandSpec, Denial, ExitOutcome, windows_command_line};
use crate::policy::SandboxPolicy;

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateAppContainerProfile(
        pszAppContainerName: *const u16,
        pszDisplayName: *const u16,
        pszDescription: *const u16,
        pCapabilities: *const c_void,
        dwCapabilityCount: u32,
        ppSidAppContainerSid: *mut PSID,
    ) -> i32;

    fn DeleteAppContainerProfile(pszAppContainerName: *const u16) -> i32;

    fn DeriveAppContainerSidFromAppContainerName(
        pszAppContainerName: *const u16,
        ppSidAppContainerSid: *mut PSID,
    ) -> i32;
}

const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;
const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;

#[repr(C)]
struct SecurityCapabilities {
    app_container_sid: PSID,
    capabilities: *mut c_void,
    capability_count: u32,
    reserved: u32,
}

/// Resource and process limits for the AppContainer Job Object.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppContainerLimits {
    /// Maximum number of active processes simultaneously allowed in the job.
    pub active_process_limit: Option<u32>,
    /// Hard memory limit in bytes for the entire job.
    pub job_memory_limit_bytes: Option<u64>,
    /// Hard CPU cap percentage (1-100%).
    pub cpu_rate_hard_cap_percent: Option<u32>,
}

/// AppContainer profile lifecycle manager.
pub struct AppContainerProfile {
    name: String,
    sid: PSID,
    sid_string: String,
    owned: bool,
}

// Safety: PSID is an immutable pointer allocated by the OS and freed on drop.
unsafe impl Send for AppContainerProfile {}
unsafe impl Sync for AppContainerProfile {}

impl AppContainerProfile {
    pub fn create_or_open(name: &str, display_name: &str) -> io::Result<Self> {
        let wide_name = to_wide(name);
        let wide_display = to_wide(display_name);
        let wide_desc = wide_display.clone();

        let mut sid: PSID = std::ptr::null_mut();
        let hr = unsafe {
            CreateAppContainerProfile(
                wide_name.as_ptr(),
                wide_display.as_ptr(),
                wide_desc.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };

        let sid = if hr == 0 {
            sid
        } else {
            let mut derived_sid: PSID = std::ptr::null_mut();
            let derive_hr = unsafe {
                DeriveAppContainerSidFromAppContainerName(wide_name.as_ptr(), &mut derived_sid)
            };
            if derive_hr != 0 {
                return Err(io::Error::other(format!(
                    "failed to derive AppContainer SID: hr = 0x{derive_hr:08X}"
                )));
            }
            derived_sid
        };

        let mut str_ptr: *mut u16 = std::ptr::null_mut();
        let sid_string = unsafe {
            if ConvertSidToStringSidW(sid, &mut str_ptr) != 0 && !str_ptr.is_null() {
                let mut len = 0;
                while *str_ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(str_ptr, len);
                let s = String::from_utf16_lossy(slice);
                LocalFree(str_ptr as _);
                s
            } else {
                String::new()
            }
        };

        Ok(Self {
            name: name.to_string(),
            sid,
            sid_string,
            owned: true,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn sid(&self) -> PSID {
        self.sid
    }

    pub fn sid_string(&self) -> &str {
        &self.sid_string
    }
}

impl Drop for AppContainerProfile {
    fn drop(&mut self) {
        if self.owned && !self.sid.is_null() {
            // The window station and desktop outlive the profile: an entry
            // left there for a deleted SID stays until sign-out, and many runs
            // with fresh profiles pile them up.
            AppContainerAcl::revoke_window_station_and_desktop(self.sid);
        }
        if !self.sid.is_null() {
            unsafe { FreeSid(self.sid) };
            self.sid = std::ptr::null_mut();
        }
        if self.owned {
            let wide_name = to_wide(&self.name);
            unsafe {
                let _ = DeleteAppContainerProfile(wide_name.as_ptr());
            };
        }
    }
}

/// Helper for filesystem DACL grants.
pub struct AppContainerAcl;

impl AppContainerAcl {
    /// Grants access on a path to the AppContainer SID.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn grant_path_access(path: &Path, sid: PSID, write: bool) -> io::Result<()> {
        let permissions = if write {
            FILE_ALL_ACCESS
        } else {
            FILE_GENERIC_READ | FILE_GENERIC_EXECUTE
        };
        match edit_path_access(path, sid, permissions, GRANT_ACCESS) {
            // Unelevated callers cannot change the access lists of read-only
            // system roots (like C:\\Windows), but Windows already lets every
            // app container read them.
            Err((_, 5)) if !write => Ok(()),
            result => result.map_err(|error| path_error(path, error)),
        }
    }

    /// Lets the AppContainer use the current window station and desktop, which
    /// the console, User32 and PowerShell need to start (0xC0000142 without).
    ///
    /// On a normal sign-in Windows already lets every app container in
    /// (`ALL APPLICATION PACKAGES`), and nothing is changed. That matters: an
    /// entry for one container on the interactive desktop makes Chromium's
    /// GPU process crash at start, so for as long as it is there no Chromium
    /// app (Brave, Edge, WebView2 and with it our own desktop app) can open a
    /// window. Only stations without the general entry, such as a service's,
    /// get one for this SID.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn grant_window_station_and_desktop(sid: PSID) -> io::Result<()> {
        let (station, desktop) = station_and_desktop();
        for (handle, access) in [(station, 0x0000_037F), (desktop, 0x0000_01FF)] {
            if !handle.is_null() && !handle_lists(handle, ALL_APPLICATION_PACKAGES)? {
                unsafe { set_handle_access(handle, sid, access, GRANT_ACCESS)? };
            }
        }
        Ok(())
    }

    /// Whether the current window station or desktop has an entry for the SID
    /// written as `sid` (`S-1-15-2-…`).
    pub fn window_station_lists(sid: &str) -> io::Result<bool> {
        let (station, desktop) = station_and_desktop();
        Ok(handle_lists(station, sid)? || handle_lists(desktop, sid)?)
    }

    /// Removes what [`Self::grant_path_access`] added for `sid` on `path`.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn revoke_path_access(path: &Path, sid: PSID) -> io::Result<()> {
        edit_path_access(path, sid, 0, REVOKE_ACCESS).map_err(|error| path_error(path, error))
    }

    /// Removes what [`Self::grant_window_station_and_desktop`] added for `sid`.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn revoke_window_station_and_desktop(sid: PSID) {
        let (station, desktop) = station_and_desktop();
        for handle in [station, desktop] {
            if !handle.is_null() {
                let _ = unsafe { set_handle_access(handle, sid, 0, REVOKE_ACCESS) };
            }
        }
    }
}

/// One change to a path's access list. An error names the Windows call and its code.
fn edit_path_access(
    path: &Path,
    sid: PSID,
    permissions: u32,
    mode: ACCESS_MODE,
) -> Result<(), (&'static str, u32)> {
    let wide_path = to_wide(path.as_os_str());
    let mut old_dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();

    let ret = unsafe {
        GetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut old_dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if ret != ERROR_SUCCESS {
        return Err(("GetNamedSecurityInfoW", ret));
    }

    let is_dir = path.is_dir();
    let mut explicit: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
    explicit.grfAccessPermissions = permissions;
    explicit.grfAccessMode = mode;
    explicit.grfInheritance = if is_dir {
        CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE
    } else {
        0
    };
    explicit.Trustee = TRUSTEE_W {
        pMultipleTrustee: std::ptr::null_mut(),
        MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
        TrusteeForm: TRUSTEE_IS_SID,
        TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
        ptstrName: sid as *mut u16,
    };

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let ret = unsafe { SetEntriesInAclW(1, &explicit, old_dacl, &mut new_dacl) };
    if ret != ERROR_SUCCESS {
        unsafe { LocalFree(sd as _) };
        return Err(("SetEntriesInAclW", ret));
    }

    let ret = unsafe {
        SetNamedSecurityInfoW(
            wide_path.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_dacl,
            std::ptr::null_mut(),
        )
    };

    unsafe {
        LocalFree(new_dacl as _);
        LocalFree(sd as _);
    }

    if ret != ERROR_SUCCESS {
        return Err(("SetNamedSecurityInfoW", ret));
    }

    Ok(())
}

fn path_error(path: &Path, (call, code): (&str, u32)) -> io::Error {
    let reason = io::Error::from_raw_os_error(code as i32);
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{call} failed: {code} ({reason}) on {}", path.display()),
    )
}

/// The SID Windows gives every app container.
const ALL_APPLICATION_PACKAGES: &str = "S-1-15-2-1";

fn station_and_desktop() -> (HANDLE, HANDLE) {
    unsafe {
        (
            GetProcessWindowStation(),
            GetThreadDesktop(GetCurrentThreadId()),
        )
    }
}

/// Whether the access list of a window station or desktop names `sid`.
fn handle_lists(handle: HANDLE, sid: &str) -> io::Result<bool> {
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        ACE_HEADER, ACL_SIZE_INFORMATION, AclSizeInformation, EqualSid, GetAce, GetAclInformation,
    };
    let wide = to_wide(sid);
    let mut psid: PSID = std::ptr::null_mut();
    if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut psid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let ret = unsafe {
        GetSecurityInfo(
            handle,
            SE_WINDOW_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if ret != ERROR_SUCCESS {
        unsafe { LocalFree(psid as _) };
        return Err(io::Error::from_raw_os_error(ret as i32));
    }
    let mut found = false;
    let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
    let size = u32::try_from(std::mem::size_of::<ACL_SIZE_INFORMATION>()).unwrap_or(0);
    if !dacl.is_null()
        && unsafe { GetAclInformation(dacl, (&raw mut info).cast(), size, AclSizeInformation) } != 0
    {
        for i in 0..info.AceCount {
            let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
            if unsafe { GetAce(dacl, i, &mut ace) } == 0 {
                continue;
            }
            // Every ACCESS_ALLOWED/DENIED ACE is a header, a mask, then the SID.
            let ace_sid = unsafe {
                ace.cast::<u8>()
                    .add(std::mem::size_of::<ACE_HEADER>() + std::mem::size_of::<u32>())
            };
            if unsafe { EqualSid(ace_sid.cast(), psid) } != 0 {
                found = true;
                break;
            }
        }
    }
    unsafe {
        LocalFree(sd as _);
        LocalFree(psid as _);
    }
    Ok(found)
}

/// Serializes changes to the window station's and desktop's access lists.
/// Each change reads the list, edits it and writes it back: two at once (two
/// sandboxed commands starting or ending together) could write back an entry
/// the other had just removed, or drop one it had just added.
static STATION_ACL: std::sync::Mutex<()> = std::sync::Mutex::new(());

unsafe fn set_handle_access(
    handle: HANDLE,
    sid: PSID,
    permissions: u32,
    mode: ACCESS_MODE,
) -> io::Result<()> {
    let _serial = STATION_ACL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut old_dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();

    let ret = unsafe {
        GetSecurityInfo(
            handle,
            SE_WINDOW_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut old_dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if ret != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(ret as i32));
    }

    let mut explicit: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
    explicit.grfAccessPermissions = permissions;
    explicit.grfAccessMode = mode;
    explicit.grfInheritance = 0;
    explicit.Trustee = TRUSTEE_W {
        pMultipleTrustee: std::ptr::null_mut(),
        MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
        TrusteeForm: TRUSTEE_IS_SID,
        TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
        ptstrName: sid as *mut u16,
    };

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let ret = unsafe { SetEntriesInAclW(1, &explicit, old_dacl, &mut new_dacl) };
    if ret != ERROR_SUCCESS {
        unsafe { LocalFree(sd as _) };
        return Err(io::Error::from_raw_os_error(ret as i32));
    }

    let ret = unsafe {
        SetSecurityInfo(
            handle,
            SE_WINDOW_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_dacl,
            std::ptr::null_mut(),
        )
    };

    unsafe {
        LocalFree(new_dacl as _);
        LocalFree(sd as _);
    }

    if ret != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(ret as i32));
    }
    Ok(())
}

/// Windows Job Object managing lifetime, cancellation, and resource caps.
pub struct JobObject {
    handle: HANDLE,
}

// Safety: JobObject handle can be sent across threads.
unsafe impl Send for JobObject {}
unsafe impl Sync for JobObject {}

impl JobObject {
    pub fn new() -> io::Result<Self> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;

        let ret = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                    .unwrap_or(u32::MAX),
            )
        };
        if ret == 0 {
            let err = io::Error::last_os_error();
            unsafe { CloseHandle(handle) };
            return Err(err);
        }

        Ok(Self { handle })
    }

    pub fn set_limits(&self, limits: &AppContainerLimits) -> io::Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;

        if let Some(active_proc) = limits.active_process_limit {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = active_proc;
        }

        if let Some(mem_bytes) = limits.job_memory_limit_bytes {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = mem_bytes as usize;
        }

        let ret = unsafe {
            SetInformationJobObject(
                self.handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                    .unwrap_or(u32::MAX),
            )
        };
        if ret == 0 {
            return Err(io::Error::last_os_error());
        }

        if let Some(cpu_cap) = limits.cpu_rate_hard_cap_percent {
            let cpu_info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                    | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                Anonymous: windows_sys::Win32::System::JobObjects::JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                    CpuRate: (cpu_cap.min(100) * 100),
                },
            };
            let ret = unsafe {
                SetInformationJobObject(
                    self.handle,
                    JobObjectCpuRateControlInformation,
                    std::ptr::from_ref(&cpu_info).cast(),
                    u32::try_from(std::mem::size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>())
                        .unwrap_or(u32::MAX),
                )
            };
            if ret == 0 {
                return Err(io::Error::last_os_error());
            }
        }

        Ok(())
    }

    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn assign_process(&self, process: HANDLE) -> io::Result<()> {
        let ret = unsafe { AssignProcessToJobObject(self.handle, process) };
        if ret == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn terminate(&self, exit_code: u32) -> io::Result<()> {
        let ret = unsafe { TerminateJobObject(self.handle, exit_code) };
        if ret == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn as_raw_handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

/// The AppContainer backend for Windows 10 (and Windows 11).
pub struct AppContainerBackend {
    profile: Arc<AppContainerProfile>,
    limits: AppContainerLimits,
    allow_network: bool,
    /// Paths whose access list names this container's SID, to undo at the end:
    /// a deleted profile's entries would otherwise stay on the user's folders.
    granted: Mutex<BTreeSet<PathBuf>>,
}

impl Drop for AppContainerBackend {
    fn drop(&mut self) {
        let granted = self
            .granted
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for path in granted.iter().filter(|path| path.exists()) {
            let _ = AppContainerAcl::revoke_path_access(path, self.profile.sid());
        }
    }
}

impl std::fmt::Debug for AppContainerBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppContainerBackend")
            .field("profile_name", &self.profile.name())
            .field("sid", &self.profile.sid_string())
            .field("limits", &self.limits)
            .field("allow_network", &self.allow_network)
            .finish()
    }
}

impl AppContainerBackend {
    pub fn new(profile_name: impl Into<String>) -> io::Result<Self> {
        let name = profile_name.into();
        let display_name = format!("ramharness AppContainer ({name})");
        let profile = AppContainerProfile::create_or_open(&name, &display_name)?;
        Ok(Self {
            profile: Arc::new(profile),
            limits: AppContainerLimits::default(),
            allow_network: false,
            granted: Mutex::default(),
        })
    }

    pub fn with_limits(mut self, limits: AppContainerLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_network(mut self, allow: bool) -> Self {
        self.allow_network = allow;
        self
    }

    pub fn profile(&self) -> &AppContainerProfile {
        &self.profile
    }

    fn grant(&self, path: &Path, write: bool) -> io::Result<()> {
        AppContainerAcl::grant_path_access(path, self.profile.sid(), write)?;
        self.granted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.to_path_buf());
        Ok(())
    }

    fn run(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<CommandOutcome, SandboxError> {
        policy.validate()?;

        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Ok(CommandOutcome::cancelled(self.name()));
        }

        let started = Instant::now();

        // 1. Apply DACL grants for all policy writable roots
        for root in &policy.writable_roots {
            if root.exists() {
                self.grant(root, true)?;
            }
        }

        // 2. Apply DACL grants for all policy readonly roots
        for root in &policy.readonly_roots {
            if root.exists() {
                self.grant(root, false)?;
            }
        }

        // 3. Grant working directory. Its long form: an 8.3 short name such
        // as `C:\Users\JOHNSM~1\...` (a `TEMP` folder can be one) would
        // have to be expanded inside the container, which cannot list the
        // folders above it.
        let cwd = dunce::canonicalize(spec.cwd()).unwrap_or_else(|_| spec.cwd().to_path_buf());
        if cwd.exists() {
            let write = policy.allows_write(&cwd);
            self.grant(&cwd, write)?;
        }

        // 4. Grant WindowStation and Desktop access for Console/PowerShell User32 initialization
        let _ = AppContainerAcl::grant_window_station_and_desktop(self.profile.sid());

        // 5. Create Job Object
        let job = JobObject::new()?;
        job.set_limits(&self.limits)?;

        // 5. Create stdio pipes
        let sa = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(u32::MAX),
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };

        let mut stdin_read: HANDLE = std::ptr::null_mut();
        let mut stdin_write: HANDLE = std::ptr::null_mut();
        let mut stdout_read: HANDLE = std::ptr::null_mut();
        let mut stdout_write: HANDLE = std::ptr::null_mut();
        let mut stderr_read: HANDLE = std::ptr::null_mut();
        let mut stderr_write: HANDLE = std::ptr::null_mut();

        unsafe {
            if CreatePipe(&mut stdin_read, &mut stdin_write, &sa, 0) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            if SetHandleInformation(stdin_write, HANDLE_FLAG_INHERIT, 0) == 0 {
                CloseHandle(stdin_read);
                CloseHandle(stdin_write);
                return Err(io::Error::last_os_error().into());
            }

            if CreatePipe(&mut stdout_read, &mut stdout_write, &sa, 0) == 0 {
                CloseHandle(stdin_read);
                CloseHandle(stdin_write);
                return Err(io::Error::last_os_error().into());
            }
            if SetHandleInformation(stdout_read, HANDLE_FLAG_INHERIT, 0) == 0 {
                CloseHandle(stdin_read);
                CloseHandle(stdin_write);
                CloseHandle(stdout_read);
                CloseHandle(stdout_write);
                return Err(io::Error::last_os_error().into());
            }

            if CreatePipe(&mut stderr_read, &mut stderr_write, &sa, 0) == 0 {
                CloseHandle(stdin_read);
                CloseHandle(stdin_write);
                CloseHandle(stdout_read);
                CloseHandle(stdout_write);
                return Err(io::Error::last_os_error().into());
            }
            if SetHandleInformation(stderr_read, HANDLE_FLAG_INHERIT, 0) == 0 {
                CloseHandle(stdin_read);
                CloseHandle(stdin_write);
                CloseHandle(stdout_read);
                CloseHandle(stdout_write);
                CloseHandle(stderr_read);
                CloseHandle(stderr_write);
                return Err(io::Error::last_os_error().into());
            }
        }

        // 6. Setup PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES and HANDLE_LIST
        let mut attr_size: usize = 0;
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut attr_size);
        }
        let mut attr_buf = vec![0u8; attr_size];
        let attr_list = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if unsafe { InitializeProcThreadAttributeList(attr_list, 2, 0, &mut attr_size) } == 0 {
            close_pipe_handles(
                stdin_read,
                stdin_write,
                stdout_read,
                stdout_write,
                stderr_read,
                stderr_write,
            );
            return Err(io::Error::last_os_error().into());
        }

        let mut sec_caps = SecurityCapabilities {
            app_container_sid: self.profile.sid(),
            capabilities: std::ptr::null_mut(),
            capability_count: 0,
            reserved: 0,
        };

        if unsafe {
            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                std::ptr::from_mut(&mut sec_caps).cast(),
                std::mem::size_of::<SecurityCapabilities>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            unsafe { DeleteProcThreadAttributeList(attr_list) };
            close_pipe_handles(
                stdin_read,
                stdin_write,
                stdout_read,
                stdout_write,
                stderr_read,
                stderr_write,
            );
            return Err(io::Error::last_os_error().into());
        }

        let mut handles = [stdin_read, stdout_write, stderr_write];
        if unsafe {
            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.as_mut_ptr() as *mut c_void,
                std::mem::size_of_val(&handles),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            unsafe { DeleteProcThreadAttributeList(attr_list) };
            close_pipe_handles(
                stdin_read,
                stdin_write,
                stdout_read,
                stdout_write,
                stderr_read,
                stderr_write,
            );
            return Err(io::Error::last_os_error().into());
        }

        let mut siex: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        siex.StartupInfo.cb =
            u32::try_from(std::mem::size_of::<STARTUPINFOEXW>()).unwrap_or(u32::MAX);
        siex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        siex.StartupInfo.hStdInput = stdin_read;
        siex.StartupInfo.hStdOutput = stdout_write;
        siex.StartupInfo.hStdError = stderr_write;
        siex.lpAttributeList = attr_list;

        let command_line = windows_command_line(spec.argv());
        let mut wide_cmd = to_wide(&command_line);
        let wide_cwd = to_wide(cwd.as_os_str());
        let env_block = create_environment_block(&policy.environment);

        let creation_flags = EXTENDED_STARTUPINFO_PRESENT
            | CREATE_SUSPENDED
            | CREATE_NO_WINDOW
            | CREATE_UNICODE_ENVIRONMENT;

        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                std::ptr::null(),
                wide_cmd.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // bInheritHandles
                creation_flags,
                env_block.as_ptr() as *const c_void,
                wide_cwd.as_ptr(),
                &siex.StartupInfo,
                &mut pi,
            )
        };

        unsafe {
            DeleteProcThreadAttributeList(attr_list);
            CloseHandle(stdin_read);
            CloseHandle(stdin_write);
            CloseHandle(stdout_write);
            CloseHandle(stderr_write);
        }

        if ok == 0 {
            let err = io::Error::last_os_error();
            unsafe {
                CloseHandle(stdout_read);
                CloseHandle(stderr_read);
            }
            return Err(SandboxError::Backend {
                backend: "appcontainer",
                message: format!("CreateProcessW failed: {err} (cmd: {command_line})"),
            });
        }

        // 7. Assign process to Job Object before resuming
        if let Err(err) = job.assign_process(pi.hProcess) {
            unsafe {
                let _ = TerminateJobObject(job.as_raw_handle(), 1);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                CloseHandle(stdout_read);
                CloseHandle(stderr_read);
            }
            return Err(SandboxError::Backend {
                backend: "appcontainer",
                message: format!("AssignProcessToJobObject failed: {err}"),
            });
        }

        // 8. Resume main thread
        unsafe {
            ResumeThread(pi.hThread);
            CloseHandle(pi.hThread);
        }

        // 9. Read stdout and stderr in background threads
        let stdout_handle = PipeHandle(stdout_read);
        let stderr_handle = PipeHandle(stderr_read);

        // With an output tap, chunks are copied there as they arrive, so a
        // background job's output can be read while it runs.
        let tap = cancel.filter(|token| token.has_tap()).cloned();
        let stderr_tap = tap.clone();
        let stdout_thread = thread::spawn(move || stdout_handle.read_to_end(tap.as_ref()));
        let stderr_thread = thread::spawn(move || stderr_handle.read_to_end(stderr_tap.as_ref()));

        // 10. Wait loop with cancellation and timeout polling
        let timeout = spec.timeout();
        let outcome = loop {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                let _ = job.terminate(1);
                unsafe { WaitForSingleObject(pi.hProcess, 5000) };
                break ExitOutcome::Killed;
            }

            if started.elapsed() >= timeout {
                let _ = job.terminate(1);
                unsafe { WaitForSingleObject(pi.hProcess, 5000) };
                break ExitOutcome::TimedOut;
            }

            let wait_res = unsafe { WaitForSingleObject(pi.hProcess, 25) };
            if wait_res == WAIT_OBJECT_0 {
                let mut code: u32 = 0;
                unsafe { GetExitCodeProcess(pi.hProcess, &mut code) };
                break ExitOutcome::Exited(code as i32);
            }
        };

        unsafe { CloseHandle(pi.hProcess) };

        let stdout = stdout_thread.join().unwrap_or_default();
        let stderr = stderr_thread.join().unwrap_or_default();

        let denials = denials_from_output(&stdout, &stderr, outcome);

        Ok(CommandOutcome {
            outcome,
            stdout,
            stderr,
            duration: started.elapsed(),
            denials,
            warnings: Vec::new(),
            backend: self.name().to_string(),
        })
    }
}

impl SandboxBackend for AppContainerBackend {
    fn name(&self) -> &str {
        "appcontainer"
    }

    fn available(&self) -> bool {
        true
    }

    fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<CommandOutcome, SandboxError> {
        self.run(spec, policy, None)
    }

    fn execute_cancellable(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
        cancel: &CancelToken,
    ) -> Result<CommandOutcome, SandboxError> {
        self.run(spec, policy, Some(cancel))
    }
}

struct PipeHandle(HANDLE);
// Safety: PipeHandle owns the Windows pipe handle across threads.
unsafe impl Send for PipeHandle {}

impl PipeHandle {
    fn read_to_end(self, tap: Option<&CancelToken>) -> Vec<u8> {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut bytes_read: u32 = 0;

        loop {
            let ret = unsafe {
                ReadFile(
                    self.0,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut bytes_read,
                    std::ptr::null_mut(),
                )
            };
            if ret == 0 || bytes_read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..bytes_read as usize]);
            if let Some(tap) = tap {
                tap.tap(&chunk[..bytes_read as usize]);
            }
        }

        unsafe { CloseHandle(self.0) };
        buffer
    }
}

fn close_pipe_handles(
    stdin_r: HANDLE,
    stdin_w: HANDLE,
    stdout_r: HANDLE,
    stdout_w: HANDLE,
    stderr_r: HANDLE,
    stderr_w: HANDLE,
) {
    unsafe {
        CloseHandle(stdin_r);
        CloseHandle(stdin_w);
        CloseHandle(stdout_r);
        CloseHandle(stdout_w);
        CloseHandle(stderr_r);
        CloseHandle(stderr_w);
    }
}

fn to_wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

fn create_environment_block(env: &BTreeMap<String, String>) -> Vec<u16> {
    let mut block = Vec::new();
    for (k, v) in env {
        let entry = format!("{k}={v}\0");
        block.extend(entry.encode_utf16());
    }
    block.push(0);
    block
}

fn denials_from_output(stdout: &[u8], stderr: &[u8], outcome: ExitOutcome) -> Vec<Denial> {
    let mut denials = Vec::new();
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );

    // PowerShell wraps an error at the console width, so "is denied" can sit
    // on a line without the command, and the quoted path can be split over
    // two lines. A denial is read with the line before it (to rejoin a split
    // path) and classified by its whole error record (the few lines after it:
    // position, command, CategoryInfo).
    let lines: Vec<&str> = combined.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        // `+ CategoryInfo ...` and the other `+` lines annotate the record
        // above them; they are not a second denial.
        if line.trim_start().starts_with("+ ") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("access is denied")
            || lower.contains("is denied")
            || lower.contains("unauthorizedaccessexception")
            || lower.contains("permission denied")
        {
            let unwrapped = if index > 0 && line.matches('\'').count() % 2 == 1 {
                format!("{}{}", lines[index - 1], line)
            } else {
                (*line).to_string()
            };
            let record = lines[index.saturating_sub(1)..(index + 5).min(lines.len())]
                .join("\n")
                .to_ascii_lowercase();
            let access = if record.contains("write")
                || record.contains("create")
                || record.contains("set-content")
                || record.contains("out-file")
            {
                "write"
            } else if record.contains("read") || record.contains("get-content") {
                "read"
            } else {
                "other"
            };

            let path = extract_path_from_denial(&unwrapped);
            denials.push(Denial::new(path, access, unwrapped.trim().to_string()));
        } else if lower.contains("wsaeacces")
            || lower.contains("actively refused")
            || lower.contains("forbidden by its access permissions")
        {
            denials.push(Denial::new(
                None,
                "network",
                "network connection refused: AppContainer token has no network capabilities"
                    .to_string(),
            ));
        }
    }

    if denials.is_empty() && outcome.code() != Some(0) {
        // Check for common error 5 (Access Denied)
        if outcome.code() == Some(5) {
            denials.push(Denial::new(
                None,
                "other",
                "process exited with STATUS_ACCESS_DENIED (5)".to_string(),
            ));
        }
    }

    denials
}

fn extract_path_from_denial(line: &str) -> Option<String> {
    if let Some(start) = line.find('\'')
        && let Some(end) = line[start + 1..].find('\'')
    {
        return Some(line[start + 1..start + 1 + end].to_string());
    }
    if let Some(start) = line.find('"')
        && let Some(end) = line[start + 1..].find('"')
    {
        return Some(line[start + 1..start + 1 + end].to_string());
    }
    None
}

#[cfg(test)]
mod denial_tests {
    use super::*;

    #[test]
    fn a_wrapped_powershell_denial_keeps_its_path_and_kind() {
        // Real output: PowerShell wrapped the message inside the quoted path.
        let stderr = "Set-Content : Access to the path 'C:\\Users\\me\\long directory \n\
name here\\.tmp2b6NeV\\forbidden.txt' is denied.\n\
At line:1 char:1\n\
+ Set-Content -Path 'C:\\Users\\me\\long directory name here\\.tmp ...\n\
+ ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\n\
    + CategoryInfo          : PermissionDenied: (C:\\Users\\me...V\\forbidden.txt:String) [Set-Content], Unauthorized \n\
   AccessException\n";
        let denials = denials_from_output(b"", stderr.as_bytes(), ExitOutcome::Exited(1));
        assert_eq!(denials.len(), 1, "{denials:?}");
        assert_eq!(denials[0].access, "write");
        assert_eq!(
            denials[0].path.as_deref(),
            Some("C:\\Users\\me\\long directory name here\\.tmp2b6NeV\\forbidden.txt")
        );
    }

    #[test]
    fn a_read_denial_on_one_line_is_a_read() {
        let stderr = "Get-Content : Access to the path 'C:\\secret.txt' is denied.\n\
    + CategoryInfo          : PermissionDenied: (C:\\secret.txt:String) [Get-Content], UnauthorizedAccessException\n";
        let denials = denials_from_output(b"", stderr.as_bytes(), ExitOutcome::Exited(1));
        assert_eq!(denials.len(), 1, "{denials:?}");
        assert_eq!(denials[0].access, "read");
        assert_eq!(denials[0].path.as_deref(), Some("C:\\secret.txt"));
    }
}
