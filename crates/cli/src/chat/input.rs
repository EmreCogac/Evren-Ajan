//! Lines the user types.

use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// Lines typed by the user.
pub trait Input: Send + Sync {
    /// `None` when there will be no more input.
    fn line(&self) -> impl Future<Output = Option<String>> + Send;

    /// Drops what was typed before a question appeared, so an earlier key
    /// press can never answer it.
    fn discard_pending(&self);
}

/// Standard input, read on its own thread so waiting can be interrupted.
pub struct StdinLines {
    pub(super) lines: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>,
}

impl StdinLines {
    /// Needs a Tokio runtime, to hear about Ctrl+C.
    pub fn start() -> Self {
        let interrupts = Arc::new(AtomicU64::new(0));
        let heard = Arc::clone(&interrupts);
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                heard.fetch_add(1, Ordering::SeqCst);
            }
        });
        let (sender, lines) = tokio::sync::mpsc::unbounded_channel();
        std::thread::spawn(move || {
            read_lines(
                |line| std::io::stdin().read_line(line),
                &interrupts,
                |line| sender.send(line).is_ok(),
            );
        });
        Self {
            lines: tokio::sync::Mutex::new(lines),
        }
    }
}

/// Passes on lines until the input ends. On Windows, Ctrl+C can make a read
/// return nothing, which looks like the end of the input but is not.
pub(super) fn read_lines(
    mut read: impl FnMut(&mut String) -> std::io::Result<usize>,
    interrupts: &AtomicU64,
    mut send: impl FnMut(String) -> bool,
) {
    let mut line = String::new();
    loop {
        line.clear();
        let before = interrupts.load(Ordering::SeqCst);
        match read(&mut line) {
            Ok(0) => {
                // The signal may arrive just after the read returns.
                std::thread::sleep(Duration::from_millis(100));
                if interrupts.load(Ordering::SeqCst) == before {
                    break;
                }
            }
            Err(_) => break,
            Ok(_) => {
                if !send(line.trim().to_owned()) {
                    break;
                }
            }
        }
    }
}

impl Input for StdinLines {
    async fn line(&self) -> Option<String> {
        self.lines.lock().await.recv().await
    }

    fn discard_pending(&self) {
        if let Ok(mut lines) = self.lines.try_lock() {
            while lines.try_recv().is_ok() {}
        }
    }
}
