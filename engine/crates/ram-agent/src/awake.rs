//! Keeps the computer from going to sleep while a goal is worked on, which
//! may take all night. The desktop app does the same for any reply when its
//! setting is on (`desktop/src-tauri/src/awake.rs`). The screen may still
//! turn off.

pub use hold::Hold;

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
                Reason: REASON_CONTEXT_0 {
                    SimpleReasonString: why.as_mut_ptr(),
                },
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
            // Without a desktop session there is nothing that sends it to
            // sleep, and asking could want a password.
            if cfg!(target_os = "linux")
                && std::env::var_os("DISPLAY").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
            {
                return None;
            }
            let me = std::process::id().to_string();
            let mut command = if cfg!(target_os = "macos") {
                let mut command = Command::new("/usr/bin/caffeinate");
                command.args(["-i", "-w", &me]);
                command
            } else {
                let mut command = Command::new("systemd-inhibit");
                command
                    .args([
                        "--what=idle:sleep",
                        "--who=ramharness",
                        "--why=A goal is being worked on",
                    ])
                    .args(["tail", "-f", "/dev/null"])
                    .arg(format!("--pid={me}"));
                command
            };
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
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
