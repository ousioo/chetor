//! Shared change notification without retaining an event queue.
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitResult {
    Changed(u64),
    TimedOut(u64),
    Shutdown(u64),
}

#[derive(Default)]
struct State {
    revision: u64,
    shutdown: bool,
}

/// The mutex protects both the revision and shutdown flag, including the wait predicate.
#[derive(Default)]
#[allow(dead_code)] // Integration belongs to the next milestone.
pub(crate) struct RevisionNotifier {
    state: Mutex<State>,
    changed: Condvar,
    pub(crate) diagnostics: Arc<crate::diagnostics::Diagnostics>,
}

#[allow(dead_code)]
impl RevisionNotifier {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.state.lock().unwrap().revision
    }

    /// Returns None after shutdown or counter exhaustion; never wraps or repeats a revision.
    pub(crate) fn notify(&self) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        if state.shutdown {
            return None;
        }
        state.revision = state.revision.checked_add(1)?;
        let revision = state.revision;
        self.changed.notify_all();
        Some(revision)
    }

    /// Shutdown takes precedence over changes and is permanent and idempotent.
    pub(crate) fn shutdown(&self) {
        let mut state = self.state.lock().unwrap();
        state.shutdown = true;
        self.changed.notify_all();
    }

    pub(crate) fn wait_after(&self, revision: u64, timeout: Duration) -> WaitResult {
        let state = self.state.lock().unwrap();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| {
                !state.shutdown && state.revision <= revision
            })
            .unwrap();
        if state.shutdown {
            WaitResult::Shutdown(state.revision)
        } else if state.revision > revision {
            WaitResult::Changed(state.revision)
        } else {
            WaitResult::TimedOut(state.revision)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Instant;

    #[test]
    fn initial_progression_and_notification_before_wait() {
        let notifier = RevisionNotifier::new();
        assert_eq!(notifier.revision(), 0);
        assert_eq!(notifier.notify(), Some(1));
        assert_eq!(notifier.notify(), Some(2));
        assert_eq!(
            notifier.wait_after(0, Duration::ZERO),
            WaitResult::Changed(2)
        );
        assert_eq!(
            notifier.wait_after(2, Duration::ZERO),
            WaitResult::TimedOut(2)
        );
    }

    #[test]
    fn notification_reaches_concurrent_subscribers() {
        let notifier = Arc::new(RevisionNotifier::new());
        let barrier = Arc::new(Barrier::new(5));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let notifier = Arc::clone(&notifier);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    notifier.wait_after(0, Duration::from_secs(2))
                })
            })
            .collect();
        barrier.wait();
        assert_eq!(notifier.notify(), Some(1));
        for thread in threads {
            assert_eq!(thread.join().unwrap(), WaitResult::Changed(1));
        }
    }

    #[test]
    fn timeout_is_bounded() {
        let notifier = RevisionNotifier::new();
        let start = Instant::now();
        assert_eq!(
            notifier.wait_after(0, Duration::from_millis(20)),
            WaitResult::TimedOut(0)
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn shutdown_wakes_subscribers_and_rejects_notifications() {
        let notifier = Arc::new(RevisionNotifier::new());
        let barrier = Arc::new(Barrier::new(4));
        let threads: Vec<_> = (0..3)
            .map(|_| {
                let notifier = Arc::clone(&notifier);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    notifier.wait_after(0, Duration::from_secs(2))
                })
            })
            .collect();
        barrier.wait();
        notifier.shutdown();
        for thread in threads {
            assert_eq!(thread.join().unwrap(), WaitResult::Shutdown(0));
        }
        notifier.shutdown();
        assert_eq!(notifier.notify(), None);
        assert_eq!(
            notifier.wait_after(0, Duration::ZERO),
            WaitResult::Shutdown(0)
        );
    }

    #[test]
    fn concurrent_notification_and_shutdown_are_serialized() {
        let notifier = Arc::new(RevisionNotifier::new());
        let barrier = Arc::new(Barrier::new(3));
        let n = Arc::clone(&notifier);
        let b = Arc::clone(&barrier);
        let notify = thread::spawn(move || {
            b.wait();
            n.notify()
        });
        let n = Arc::clone(&notifier);
        let b = Arc::clone(&barrier);
        let shutdown = thread::spawn(move || {
            b.wait();
            n.shutdown()
        });
        barrier.wait();
        let revision = notify.join().unwrap();
        shutdown.join().unwrap();
        assert_eq!(notifier.revision(), revision.unwrap_or(0));
        assert_eq!(
            notifier.wait_after(0, Duration::ZERO),
            WaitResult::Shutdown(notifier.revision())
        );
        assert_eq!(notifier.notify(), None);
    }

    #[test]
    fn counter_exhaustion_does_not_wrap() {
        let notifier = RevisionNotifier::new();
        notifier.state.lock().unwrap().revision = u64::MAX;
        assert_eq!(notifier.notify(), None);
        assert_eq!(notifier.revision(), u64::MAX);
    }
}
