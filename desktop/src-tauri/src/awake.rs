//! Starting with the computer, and keeping it from going to sleep while a reply runs.

use std::sync::Mutex;

use tauri_plugin_autostart::ManagerExt;

/// What a start at sign-in passes, so that the app waits in the tray.
pub const BACKGROUND: &str = "--background";

/// Holds the computer awake for as long as it exists.
#[derive(Default)]
pub struct Awake(Mutex<Option<hold::Hold>>);

#[tauri::command]
pub fn keep_awake(state: tauri::State<'_, Awake>, on: bool) {
    let mut held = state.0.lock().unwrap_or_else(|err| err.into_inner());
    if on != held.is_some() {
        *held = if on { hold::Hold::new() } else { None };
    }
}

#[tauri::command]
pub fn starts_at_login(app: tauri::AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|err| err.to_string())
}

#[tauri::command]
pub fn start_at_login(app: tauri::AppHandle, on: bool) -> Result<(), String> {
    let launch = app.autolaunch();
    if on { launch.enable() } else { launch.disable() }.map_err(|err| err.to_string())
}

#[cfg(windows)]
mod hold {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Power::PowerCreateRequest;
    use windows_sys::Win32::System::Power::PowerRequestSystemRequired;
    use windows_sys::Win32::System::Power::PowerSetRequest;
    use windows_sys::Win32::System::Threading::POWER_REQUEST_CONTEXT_SIMPLE_STRING;
    use windows_sys::Win32::System::Threading::REASON_CONTEXT;
    use windows_sys::Win32::System::Threading::REASON_CONTEXT_0;

    /// A power request; Windows drops it when its handle closes. The screen may still turn off.
    pub struct Hold(isize);

    impl Hold {
        pub fn new() -> Option<Self> {
            let mut why: Vec<u16> = "ramharness is working".encode_utf16().chain([0]).collect();
            let context = REASON_CONTEXT {
                Version: 0,
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 { SimpleReasonString: why.as_mut_ptr() },
            };
            // SAFETY: `context` and the text it points to outlive the call, which copies them.
            let handle = unsafe { PowerCreateRequest(&context) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let hold = Self(handle as isize);
            // SAFETY: the handle was just made and is open.
            (unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } != 0).then_some(hold)
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            // SAFETY: the handle is ours and is closed only here.
            unsafe { CloseHandle(self.0 as _) };
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn windows_accepts_the_request() {
            assert!(super::Hold::new().is_some());
        }
    }
}

#[cfg(unix)]
mod hold {
    use std::process::Child;
    use std::process::Command;
    use std::process::Stdio;

    /// The system's own tool; it also ends by itself when this app does.
    pub struct Hold(Child);

    impl Hold {
        pub fn new() -> Option<Self> {
            let me = std::process::id().to_string();
            let mut command = if cfg!(target_os = "macos") {
                let mut command = Command::new("/usr/bin/caffeinate");
                command.args(["-i", "-w", &me]);
                command
            } else {
                let mut command = Command::new("systemd-inhibit");
                command
                    .args(["--what=idle:sleep", "--who=ramharness", "--why=A reply is running"])
                    .args(["tail", "-f", "/dev/null"])
                    .arg(format!("--pid={me}"));
                command
            };
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.spawn().ok().map(Self)
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
