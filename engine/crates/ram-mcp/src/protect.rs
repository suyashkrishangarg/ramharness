//! Sealing saved sign-in tokens to the user.
//!
//! On Windows the token file's secret part is encrypted with DPAPI
//! (`CryptProtectData`), bound to the signed-in Windows user: another user,
//! or the file copied to another machine, cannot read it. This is what the
//! Credential Manager does underneath, without its 2,560-byte limit, which a
//! token set with its client registration can pass. Elsewhere the file is
//! written mode 0600 and the bytes are kept as they are.

/// Mixed into the encryption, so another program's DPAPI blobs and ours do
/// not open each other by mistake.
#[cfg(windows)]
const ENTROPY: &[u8] = b"ramharness-mcp-auth-v1";

/// Whether `seal` encrypts on this platform.
pub const SEALS: bool = cfg!(windows);

/// Encrypts `plain` for the current user (Windows); returns it unchanged
/// elsewhere.
pub fn seal(plain: &[u8]) -> std::io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        dpapi::protect(plain)
    }
    #[cfg(not(windows))]
    {
        Ok(plain.to_vec())
    }
}

/// Reverses [`seal`].
pub fn unseal(sealed: &[u8]) -> std::io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        dpapi::unprotect(sealed)
    }
    #[cfg(not(windows))]
    {
        Ok(sealed.to_vec())
    }
}

/// Lower-case hex, for keeping sealed bytes in JSON.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reverses [`to_hex`]; `None` for anything else.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB;
    use windows_sys::Win32::Security::Cryptography::CRYPTPROTECT_UI_FORBIDDEN;
    use windows_sys::Win32::Security::Cryptography::CryptProtectData;
    use windows_sys::Win32::Security::Cryptography::CryptUnprotectData;

    use super::ENTROPY;

    fn blob(bytes: &[u8]) -> std::io::Result<CRYPT_INTEGER_BLOB> {
        Ok(CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(bytes.len())
                .map_err(|_| std::io::Error::other("token data too large"))?,
            // DPAPI reads the input; it does not write through this pointer.
            pbData: bytes.as_ptr().cast_mut(),
        })
    }

    /// Copies DPAPI's output and frees it.
    ///
    /// # Safety
    /// `out` must have been filled by a successful DPAPI call.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: on success DPAPI points `pbData` at `cbData` bytes it
        // allocated with LocalAlloc; they are copied, then freed once.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            bytes
        }
    }

    pub(super) fn protect(plain: &[u8]) -> std::io::Result<Vec<u8>> {
        let input = blob(plain)?;
        let entropy = blob(ENTROPY)?;
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: the input and entropy blobs point at live slices for the
        // call; the description, reserved and prompt pointers may be null;
        // `out` is a valid place for DPAPI to write.
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the call succeeded.
        Ok(unsafe { take(out) })
    }

    pub(super) fn unprotect(sealed: &[u8]) -> std::io::Result<Vec<u8>> {
        let input = blob(sealed)?;
        let entropy = blob(ENTROPY)?;
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: as in `protect`; the description out-pointer may be null.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::other(format!(
                "the saved sign-in cannot be decrypted by this Windows user ({})",
                std::io::Error::last_os_error()
            )));
        }
        // SAFETY: the call succeeded.
        Ok(unsafe { take(out) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_bytes_open_again_and_hide_the_secret() {
        let secret = br#"{"access_token":"tok-secret-123"}"#;
        let sealed = seal(secret).unwrap_or_else(|err| panic!("seal: {err}"));
        assert_eq!(
            unseal(&sealed).unwrap_or_else(|err| panic!("unseal: {err}")),
            secret
        );
        if SEALS {
            let text = String::from_utf8_lossy(&sealed);
            assert!(!text.contains("tok-secret-123"));
            // A changed byte does not open.
            let mut broken = sealed.clone();
            let last = broken.len() - 1;
            broken[last] ^= 0xff;
            assert!(unseal(&broken).is_err());
        }
    }

    #[test]
    fn hex_round_trips_and_refuses_junk() {
        assert_eq!(
            from_hex(&to_hex(&[0, 1, 0xab, 0xff])),
            Some(vec![0, 1, 0xab, 0xff])
        );
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
    }
}
