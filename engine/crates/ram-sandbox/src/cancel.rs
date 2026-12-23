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
    tap: Option<Arc<Mutex<Tap>>>,
}

/// A tap's kept bytes, and how many it was ever given.
#[derive(Debug, Default)]
struct Tap {
    kept: Vec<u8>,
    total: u64,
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
        let mut tap = tap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tap.kept.extend_from_slice(bytes);
        tap.total += bytes.len() as u64;
        if tap.kept.len() > TAP_BYTES {
            let cut = tap.kept.len() - TAP_BYTES;
            tap.kept.drain(..cut);
        }
    }

    /// The output tapped after the first `since` bytes, with the new total
    /// and how many bytes between were dropped before they could be read.
    /// `None` without a tap.
    pub fn tapped_since(&self, since: u64) -> Option<(String, u64, u64)> {
        let tap = self.tap.as_ref()?;
        let tap = tap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let new = tap.total.saturating_sub(since);
        let kept = tap.kept.len() as u64;
        let take = usize::try_from(new.min(kept)).unwrap_or(usize::MAX);
        let start = tap.kept.len() - take;
        Some((
            String::from_utf8_lossy(&tap.kept[start..]).into_owned(),
            tap.total,
            new.saturating_sub(kept),
        ))
    }

    /// The output tapped so far: `None` without a tap; the text may start
    /// mid-line once older output was dropped.
    pub fn tapped(&self) -> Option<String> {
        let tap = self.tap.as_ref()?;
        let tap = tap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(String::from_utf8_lossy(&tap.kept).into_owned())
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

/// Reads a stream to its end; with a tap, each chunk is also copied there as
/// it arrives, so a background job's output can be read while it runs.
pub(crate) fn read_to_end(
    mut stream: impl std::io::Read,
    tap: Option<CancelToken>,
) -> std::io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    let Some(tap) = tap else {
        stream.read_to_end(&mut buffer)?;
        return Ok(buffer);
    };
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(buffer),
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                tap.tap(&chunk[..read]);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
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
    fn a_tap_reads_what_came_since_an_offset() {
        let token = CancelToken::with_output_tap();
        assert_eq!(CancelToken::new().tapped_since(0), None);
        token.tap(b"one\ntwo\n");
        assert_eq!(
            token.tapped_since(0),
            Some(("one\ntwo\n".to_string(), 8, 0))
        );
        token.tap(b"three\n");
        assert_eq!(token.tapped_since(8), Some(("three\n".to_string(), 14, 0)));
        assert_eq!(token.tapped_since(14), Some((String::new(), 14, 0)));
        // More than the tap keeps: the dropped bytes are counted.
        token.tap(&vec![b'x'; TAP_BYTES + 10]);
        let (text, total, dropped) = token.tapped_since(14).expect("tap");
        assert_eq!(text.len(), TAP_BYTES);
        assert_eq!(total, 14 + TAP_BYTES as u64 + 10);
        assert_eq!(dropped, 10);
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
