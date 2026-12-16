//! Cooperative cancellation for one batch of tool calls.
//!
//! The scheduler owns a token and passes a clone to every in-flight call. A
//! backend that can interrupt a process checks it while waiting; a backend that
//! cannot interrupt a blocking call checks it before launch. Cancellation is
//! advisory by design: the caller decides what to do with a call that had
//! already completed.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// How much of a command's live output a tap keeps: its last bytes.
pub const TAP_BYTES: usize = 16 * 1024;

/// A cheap, cloneable cancellation flag. A token can also carry a live
/// output tap, which a backend that streams fills while the command runs
/// (a background job reads it before the command ends).
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    tap: Option<Arc<Mutex<Vec<u8>>>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// A token whose command's output so far can be read with [`Self::tapped`].
    pub fn with_output_tap() -> Self {
        Self {
            cancelled: Arc::default(),
            tap: Some(Arc::default()),
        }
    }

    /// Whether this token carries an output tap.
    pub fn has_tap(&self) -> bool {
        self.tap.is_some()
    }

    /// Adds output to the tap, keeping its last [`TAP_BYTES`].
    pub fn tap(&self, bytes: &[u8]) {
        let Some(tap) = &self.tap else {
            return;
        };
        let mut buffer = tap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        buffer.extend_from_slice(bytes);
        if buffer.len() > TAP_BYTES {
            let cut = buffer.len() - TAP_BYTES;
            buffer.drain(..cut);
        }
    }

    /// The output tapped so far: `None` without a tap; the text may start
    /// mid-line once older output was dropped.
    pub fn tapped(&self) -> Option<String> {
        let tap = self.tap.as_ref()?;
        let buffer = tap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(String::from_utf8_lossy(&buffer).into_owned())
    }

    /// Requests cancellation. Idempotent and safe from any thread.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_shared_between_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[test]
    fn a_tap_keeps_the_last_bytes_and_is_shared() {
        assert_eq!(CancelToken::new().tapped(), None);
        let token = CancelToken::with_output_tap();
        let clone = token.clone();
        clone.tap(b"hello ");
        token.tap(b"world");
        assert_eq!(token.tapped().as_deref(), Some("hello world"));
        token.tap(&vec![b'x'; TAP_BYTES]);
        let kept = token.tapped().expect("tap");
        assert_eq!(kept.len(), TAP_BYTES);
        assert!(kept.bytes().all(|byte| byte == b'x'));
    }
}
