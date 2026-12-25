//! Process-wide count of open browser dialogs.
//!
//! The memory governor must not suspend a tab while a browser permission,
//! authentication or confirmation dialog is open. Some prompts live inside
//! the platform engine adapters (WebKit permission prompts), where the tab id
//! is not available, so this small counter lets the window ask whether any
//! such dialog is currently open. A guard increments on creation and
//! decrements on drop, which keeps the count balanced on every close path.

use std::sync::atomic::{AtomicUsize, Ordering};

/// One independently tracked set of open dialogs.
///
/// The process uses a single global counter; keeping the counter in its own
/// type lets tests exercise acquisition and release without sharing state.
#[derive(Debug)]
struct DialogCounter {
    open: AtomicUsize,
}

impl DialogCounter {
    const fn new() -> Self {
        Self {
            open: AtomicUsize::new(0),
        }
    }

    fn acquire(&'static self) -> DialogGuard {
        self.open.fetch_add(1, Ordering::SeqCst);

        DialogGuard { counter: self }
    }

    fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst) > 0
    }

    fn release(&self) {
        // Saturating decrement: a stray release can never wrap the counter to
        // a huge value that would keep every tab blocked forever.
        let mut current = self.open.load(Ordering::SeqCst);

        loop {
            let next = current.saturating_sub(1);

            match self
                .open
                .compare_exchange_weak(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }
}

static OPEN_DIALOGS: DialogCounter = DialogCounter::new();

/// Held for as long as the dialog exists. Dropping it decrements the count.
pub struct DialogGuard {
    counter: &'static DialogCounter,
}

impl DialogGuard {
    pub fn new() -> Self {
        OPEN_DIALOGS.acquire()
    }
}

impl Default for DialogGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DialogGuard {
    fn drop(&mut self) {
        self.counter.release();
    }
}

/// True while at least one guarded browser dialog is open.
pub fn any_open() -> bool {
    OPEN_DIALOGS.is_open()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_acquires_and_releases_cleanly() {
        static COUNTER: DialogCounter = DialogCounter::new();

        assert!(!COUNTER.is_open());

        {
            let guard = COUNTER.acquire();

            assert!(COUNTER.is_open());
            assert_eq!(COUNTER.open.load(Ordering::SeqCst), 1);

            drop(guard);
        }

        assert!(!COUNTER.is_open());
        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn simultaneous_guards_keep_the_dialog_open_until_the_last_release() {
        static COUNTER: DialogCounter = DialogCounter::new();

        let first = COUNTER.acquire();
        let second = COUNTER.acquire();
        let third = COUNTER.acquire();

        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 3);
        assert!(COUNTER.is_open());

        drop(first);
        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 2);
        assert!(COUNTER.is_open());

        drop(second);
        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 1);
        assert!(COUNTER.is_open());

        drop(third);
        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 0);
        assert!(!COUNTER.is_open());
    }

    #[test]
    fn confirmed_cancelled_and_error_paths_all_return_the_counter_to_zero() {
        static COUNTER: DialogCounter = DialogCounter::new();

        // Every dialog callback owns its guard until the callback runs, so an
        // accept, cancel or close/error answer has the same balanced drop.
        for _ in 0..3 {
            let guard = COUNTER.acquire();

            assert!(COUNTER.is_open());

            drop(guard);

            assert!(!COUNTER.is_open());
            assert_eq!(COUNTER.open.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn release_never_underflows_the_counter() {
        static COUNTER: DialogCounter = DialogCounter::new();

        COUNTER.release();

        assert_eq!(COUNTER.open.load(Ordering::SeqCst), 0);
        assert!(!COUNTER.is_open());

        // The counter still works for a dialog opened after a stray release.
        let guard = COUNTER.acquire();

        assert!(COUNTER.is_open());

        drop(guard);

        assert!(!COUNTER.is_open());
    }

    #[test]
    fn public_guard_tracks_any_open_until_every_dialog_closes() {
        use crate::browser::governor::{GovernorDecision, MemoryGovernor, TabSnapshot};

        // No other test creates the global guard, so this stays deterministic.
        assert!(!any_open());

        let auto_due = |any_open: bool| {
            let dialog_blocked = crate::browser::tabs::dialog_blocks_suspension(false, any_open);

            crate::browser::tabs::auto_unload_due(
                3600,
                Some(15),
                false,
                false,
                false,
                false,
                dialog_blocked,
            )
        };
        let governor_decision = |any_open: bool| {
            let mut governor = MemoryGovernor::default();
            let dialog_blocked = crate::browser::tabs::dialog_blocks_suspension(false, any_open);
            let snapshot = [TabSnapshot {
                id: 1,
                inactive_secs: 900,
                eligible: crate::browser::tabs::memory_suspend_eligible(
                    false,
                    false,
                    true,
                    false,
                    false,
                    dialog_blocked,
                ),
            }];

            governor
                .evaluate(
                    std::time::Instant::now(),
                    Some(100),
                    Some(150 * 1024),
                    &snapshot,
                )
                .decision
        };

        assert!(auto_due(false));
        assert_eq!(governor_decision(false), GovernorDecision::Suspend);

        {
            let first = DialogGuard::new();
            let second = DialogGuard::new();

            // Two simultaneous dialogs keep both automatic policies blocked
            // until the last dialog closes.
            assert!(any_open());
            assert!(!auto_due(any_open()));
            assert_eq!(
                governor_decision(any_open()),
                GovernorDecision::NoEligibleTabs
            );

            drop(first);
            assert!(any_open());
            assert!(!auto_due(any_open()));
            assert_eq!(
                governor_decision(any_open()),
                GovernorDecision::NoEligibleTabs
            );

            drop(second);
        }

        assert!(!any_open());
        assert!(auto_due(any_open()));
        assert_eq!(governor_decision(any_open()), GovernorDecision::Suspend);
    }
}
