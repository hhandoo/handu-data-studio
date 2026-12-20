//! Shared helpers for connectors.

use crate::CancelHandle;
use hds_file_engine::cells::MAX_CELL_CHARS;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Cancels a query through its cancel handle when a deadline passes.
pub(crate) struct Watchdog {
    done: mpsc::Sender<()>,
    fired: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    pub(crate) fn start(handle: Arc<dyn CancelHandle>, after: Duration) -> Self {
        let (tx, rx) = mpsc::channel::<()>();
        let fired = Arc::new(AtomicBool::new(false));
        let flag = fired.clone();
        let thread = std::thread::Builder::new()
            .name("hds-query-timeout".into())
            .spawn(move || {
                if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(after) {
                    flag.store(true, Ordering::SeqCst);
                    if let Err(e) = handle.cancel() {
                        tracing::warn!(error = %e, "query timeout: cancel request failed");
                    }
                }
            })
            .ok();
        Self {
            done: tx,
            fired,
            thread,
        }
    }

    /// Stop the watchdog; returns whether it cancelled the query.
    pub(crate) fn finish(mut self) -> bool {
        let _ = self.done.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.fired.load(Ordering::SeqCst)
    }
}

/// Truncate overly long cell text for display.
pub(crate) fn cell(mut s: String) -> String {
    if s.len() > MAX_CELL_CHARS {
        let mut cut = MAX_CELL_CHARS;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

/// Display bytes as text when they are valid UTF-8, otherwise as a hex prefix.
pub(crate) fn bytes_cell(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => cell(s.to_string()),
        Err(_) => {
            let shown: String = b.iter().take(32).map(|x| format!("{x:02x}")).collect();
            let more = if b.len() > 32 { "…" } else { "" };
            format!("\\x{shown}{more} ({} bytes)", b.len())
        }
    }
}

/// Bytes as streamed and exported: the text when it is valid UTF-8,
/// otherwise every byte as hex (`\x…`). Never shortened.
pub(crate) fn bytes_exact(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let mut out = String::with_capacity(2 + b.len() * 2);
            out.push_str("\\x");
            for x in b {
                out.push_str(&format!("{x:02x}"));
            }
            out
        }
    }
}

/// Quote a MySQL identifier.
pub(crate) fn quote_mysql_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectorResult;
    use std::sync::atomic::AtomicUsize;

    struct Count(AtomicUsize);
    impl CancelHandle for Count {
        fn cancel(&self) -> ConnectorResult<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn watchdog_fires_only_after_deadline() {
        let c = Arc::new(Count(AtomicUsize::new(0)));
        let w = Watchdog::start(c.clone(), Duration::from_secs(30));
        assert!(!w.finish());
        assert_eq!(c.0.load(Ordering::SeqCst), 0);
        let w = Watchdog::start(c.clone(), Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(80));
        assert!(w.finish());
        assert_eq!(c.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn binary_cells_are_hex() {
        assert_eq!(bytes_cell(b"abc"), "abc");
        assert_eq!(bytes_cell(&[0xff, 0x00]), "\\xff00 (2 bytes)");
        assert_eq!(quote_mysql_ident("a`b"), "`a``b`");
    }
}
