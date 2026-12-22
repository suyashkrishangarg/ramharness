//! Lines for the person at the screen that belong to no session's log: a
//! retried request, an MCP server that did not start.
//!
//! They go to stderr, unless the program has a better place ([`send_to`]): a
//! terminal UI must show them itself, as anything written past it breaks its
//! picture.

use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::RwLock;

type Sink = Arc<dyn Fn(String) + Send + Sync>;

static SINK: RwLock<Option<Sink>> = RwLock::new(None);

/// Hands later notices to `sink`; `None` puts them back on stderr.
pub fn send_to(sink: Option<Sink>) {
    *SINK.write().unwrap_or_else(PoisonError::into_inner) = sink;
}

/// Shows `text`; use the [`notice!`](crate::notice!) macro.
pub fn say(text: String) {
    let sink = SINK.read().unwrap_or_else(PoisonError::into_inner).clone();
    match sink {
        Some(sink) => sink(text),
        None => eprintln!("ramharness: {text}"),
    }
}

/// Shows a line to the person at the screen, formatted like `println!`.
#[macro_export]
macro_rules! notice {
    ($($arg:tt)*) => { $crate::notice::say(::std::format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_goes_where_the_program_wants_it() {
        let (tx, rx) = std::sync::mpsc::channel();
        send_to(Some(Arc::new(move |text| {
            let _ = tx.send(text);
        })));
        crate::notice!("try {}", 2);
        send_to(None);
        crate::notice!("on stderr");
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["try 2"]);
    }
}
