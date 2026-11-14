//! Guarded worker threads (audit bug 3).
//!
//! A panic in a background thread used to end that thread silently: an export
//! stayed "Running" forever, a video layer froze, a proxy build never ended.
//! Everything that runs off the UI thread goes through this module instead:
//!
//! * [`catch`] runs a closure and turns a panic into a [`Panicked`] error
//!   that the owner maps to its own "failed" state (an export phase, a job
//!   status, a per-item failure), after cleaning up its temporary files.
//! * [`spawn`] / [`spawn_with`] start a named thread whose whole body is
//!   caught; `on_panic` resets the owner's shared state.
//!
//! Every caught panic is logged, counted ([`panic_count`]) and queued as a
//! status-bar notice ([`crate::backend::push_notice`]). The process-wide panic
//! hook (`void-editor`'s `crash` module) runs before the unwind reaches the
//! guard, so a crash report is written as usual.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

static PANICS: AtomicU64 = AtomicU64::new(0);

/// Panics caught by guards since the program started (cheap: one atomic load,
/// so the UI can poll it every frame).
pub fn panic_count() -> u64 {
    PANICS.load(Ordering::Acquire)
}

/// A worker panicked. `what` names the task in the user's words ("the
/// export", "a proxy build"); `message` is the panic message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panicked {
    pub what: String,
    pub message: String,
}

impl std::fmt::Display for Panicked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "internal error in {}: {}", self.what, self.message)
    }
}

impl std::error::Error for Panicked {}

/// The text of a panic payload (`&str` or `String`; anything else is unnamed).
pub fn message(payload: &(dyn Any + Send)) -> String {
    match payload.downcast_ref::<&str>() {
        Some(s) => (*s).to_string(),
        None => payload.downcast_ref::<String>().cloned().unwrap_or_else(|| "(no message)".into()),
    }
}

/// The status-bar text for a caught panic.
pub fn notice_text(p: &Panicked) -> String {
    let mut what = p.what.clone();
    if let Some(first) = what.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    format!(
        "{what} stopped after an internal error ({}). A crash report was saved: Help > Report a bug.",
        p.message.lines().next().unwrap_or("")
    )
}

fn report(p: &Panicked) {
    log::error!("{p}");
    crate::backend::push_notice(notice_text(p));
    PANICS.fetch_add(1, Ordering::AcqRel);
}

/// Run `f`; a panic in it is reported and returned as [`Panicked`].
///
/// The closure is treated as unwind safe: callers own the state it touches
/// and reset it on `Err` (that reset is the whole point).
pub fn catch<T>(what: &str, f: impl FnOnce() -> T) -> Result<T, Panicked> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        let p = Panicked { what: what.to_string(), message: message(&*payload) };
        report(&p);
        p
    })
}

/// Start thread `name` running `f`; a panic is reported (see [`catch`]) and
/// then passed to `on_panic`, which resets whatever the thread owned (marks
/// a job failed, wakes a waiter).
pub fn spawn_with<F, P>(
    name: impl Into<String>,
    what: impl Into<String>,
    f: F,
    on_panic: P,
) -> std::io::Result<JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
    P: FnOnce(Panicked) + Send + 'static,
{
    let what = what.into();
    std::thread::Builder::new().name(name.into()).spawn(move || {
        if let Err(p) = catch(&what, f) {
            // A panic while resetting must not escape either.
            let _ = catch_unwind(AssertUnwindSafe(|| on_panic(p)));
        }
    })
}

/// [`spawn_with`] without a reset: for threads whose owner notices on its own
/// (a closed channel) or that own nothing.
pub fn spawn<F>(name: impl Into<String>, what: impl Into<String>, f: F) -> std::io::Result<JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
{
    spawn_with(name, what, f, |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_caught_panic_is_counted_noticed_and_returned() {
        let before = panic_count();
        let r: Result<u32, _> = catch("a test task", || panic!("boom {}", 7));
        let p = r.unwrap_err();
        assert_eq!(p, Panicked { what: "a test task".into(), message: "boom 7".into() });
        assert!(panic_count() > before);
        assert_eq!(p.to_string(), "internal error in a test task: boom 7");
        let n = notice_text(&p);
        assert!(n.starts_with("A test task stopped after an internal error (boom 7)"), "{n}");
        assert!(!n.contains('→') && !n.contains('←'));
        assert_eq!(catch("fine", || 5).unwrap(), 5);
    }

    #[test]
    fn a_panicking_worker_runs_its_reset_and_the_channel_closes() {
        let (tx, rx) = channel::<u32>();
        let (reset_tx, reset_rx) = channel();
        let h = spawn_with(
            "test-worker",
            "a fake worker",
            move || {
                tx.send(1).unwrap();
                panic!("worker died");
            },
            move |p| reset_tx.send(p.message).unwrap(),
        )
        .unwrap();
        h.join().expect("the guard keeps the panic inside the thread");
        assert_eq!(reset_rx.recv().unwrap(), "worker died");
        assert_eq!(rx.recv().unwrap(), 1);
        assert!(rx.recv().is_err(), "the sender was dropped with the thread");
    }

    #[test]
    fn a_panic_in_the_reset_is_contained() {
        let h = spawn_with("test-worker-2", "x", || panic!("a"), |_| panic!("b")).unwrap();
        assert!(h.join().is_ok());
    }

    #[test]
    fn payloads_without_text_are_named() {
        let r = catch("x", || std::panic::panic_any(42u8));
        assert_eq!(r.unwrap_err().message, "(no message)");
    }
}
