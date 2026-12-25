//! Global memory-budget policy shared by both engines.
//!
//! The user's "Memory limit" setting is a **soft browser budget**, not an
//! OS-enforced cap. The browser cannot stop the operating system, the engine
//! or a page from using more memory than the selected value; instead, while
//! the measured browser footprint is above the budget, the governor suspends
//! eligible background tabs until a fresh measurement falls back below a
//! recovery threshold. Active pages, engine internals, graphics buffers and
//! other processes can still push memory past the budget.
//!
//! This module holds no engine code and no GTK widgets: callers pass an
//! engine-neutral measurement in KiB (Linux PSS, Windows private commit) and
//! a snapshot of the tabs. Both platforms therefore make the same decisions.
//! A missing or zero measurement is treated as invalid and never triggers
//! automatic unloading.

use std::time::{Duration, Instant};

/// How often the window samples memory for the governor.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(15);

/// Time after a suspension burst before a new episode may begin, and the
/// quiet period after memory returns below the recovery threshold. This is
/// the main guard against suspend/reactivate oscillation.
pub const COOLDOWN: Duration = Duration::from_secs(60);

/// Delay before re-measuring memory after suspending one tab.
pub const RECHECK_DELAY: Duration = Duration::from_secs(2);

/// Fraction of the budget the browser must fall below before an episode is
/// considered over. The gap between the budget and this recovery threshold is
/// the hysteresis band: memory hovering at the budget neither triggers nor
/// ends an episode.
pub const HYSTERESIS_PERCENT: u64 = 10;

/// Minimum spacing between two suspensions inside the same episode.
const STEP_SPACING: Duration = Duration::from_secs(1);

/// One open tab, reduced to what the governor needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSnapshot {
    pub id: usize,
    /// Seconds since the tab was last the active tab.
    pub inactive_secs: u64,
    /// False for the active tab, a suspended tab, a tab playing audio, a tab
    /// loading/navigating, or a tab with an outstanding dialog.
    pub eligible: bool,
}

/// What the policy decided on one sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GovernorDecision {
    /// The setting is Off (`None`).
    Disabled,
    /// No usable measurement (missing, zero, or refused).
    InvalidMeasurement,
    /// Memory is at or below the budget (and not below recovery yet).
    WithinBudget,
    /// Memory fell to or below the recovery threshold.
    BelowRecovery,
    /// Pressure exists, but a cooldown or step spacing defers action.
    CoolingDown,
    /// Pressure exists but no tab is safe to suspend.
    NoEligibleTabs,
    /// A tab should be suspended now.
    Suspend,
}

/// Decision plus the ordered tab ids to suspend and whether to re-measure soon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GovernorOutcome {
    pub decision: GovernorDecision,
    pub suspend: Vec<usize>,
    pub recheck_soon: bool,
}

impl GovernorOutcome {
    fn only(decision: GovernorDecision) -> Self {
        Self {
            decision,
            suspend: Vec::new(),
            recheck_soon: false,
        }
    }
}

/// Hysteresis + cooldown state for the memory-pressure policy. One instance
/// belongs to one window; the time-based inactive-tab unload stays a separate
/// policy in `browser::tabs`.
#[derive(Debug)]
pub struct MemoryGovernor {
    limit_mb: Option<usize>,
    cooldown: Duration,
    hysteresis_percent: u64,
    armed: bool,
    cooldown_until: Option<Instant>,
    last_suspend: Option<Instant>,
}

impl Default for MemoryGovernor {
    fn default() -> Self {
        Self::new(COOLDOWN, HYSTERESIS_PERCENT)
    }
}

impl MemoryGovernor {
    pub fn new(cooldown: Duration, hysteresis_percent: u64) -> Self {
        Self {
            limit_mb: None,
            cooldown,
            hysteresis_percent: hysteresis_percent.min(100),
            armed: false,
            cooldown_until: None,
            last_suspend: None,
        }
    }

    /// Clears all episode state (setting changed to Off or a new budget).
    pub fn reset(&mut self) {
        self.armed = false;
        self.cooldown_until = None;
        self.last_suspend = None;
    }

    /// Evaluates one memory sample.
    ///
    /// `measured_kb` is the browser's measured footprint in KiB, or `None`
    /// when it could not be taken. `now` is monotonic time supplied by the
    /// caller so tests can drive cooldowns directly.
    pub fn evaluate(
        &mut self,
        now: Instant,
        limit_mb: Option<usize>,
        measured_kb: Option<u64>,
        tabs: &[TabSnapshot],
    ) -> GovernorOutcome {
        let limit_mb = limit_mb.filter(|limit| *limit > 0);

        if self.limit_mb != limit_mb {
            self.limit_mb = limit_mb;
            self.reset();
        }

        let Some(limit_mb) = limit_mb else {
            self.reset();
            return GovernorOutcome::only(GovernorDecision::Disabled);
        };

        let Some(measured_kb) = measured_kb.filter(|kb| *kb > 0) else {
            // Never unload on a fabricated or missing value. Keep episode
            // state unchanged: a transient read failure is not a recovery.
            return GovernorOutcome::only(GovernorDecision::InvalidMeasurement);
        };

        let budget_kb = (limit_mb as u64).saturating_mul(1024);
        let recovery_kb = budget_kb.saturating_mul(100 - self.hysteresis_percent) / 100;

        if measured_kb <= budget_kb {
            if self.armed && measured_kb <= recovery_kb {
                self.armed = false;
                self.defer_cooldown(now);
                return GovernorOutcome::only(GovernorDecision::BelowRecovery);
            }

            return GovernorOutcome::only(if measured_kb <= recovery_kb {
                GovernorDecision::BelowRecovery
            } else {
                GovernorDecision::WithinBudget
            });
        }

        if self.armed {
            if self
                .last_suspend
                .is_some_and(|last| now.saturating_duration_since(last) < STEP_SPACING)
            {
                return GovernorOutcome::only(GovernorDecision::CoolingDown);
            }
        } else {
            if self.cooldown_until.is_some_and(|until| now < until) {
                return GovernorOutcome::only(GovernorDecision::CoolingDown);
            }

            self.armed = true;
            self.last_suspend = None;
        }

        // Deterministic least-recently-active policy: the longest-idle tab
        // first, with the tab id as a stable tie-breaker.
        let mut candidates: Vec<&TabSnapshot> = tabs.iter().filter(|tab| tab.eligible).collect();

        candidates.sort_by(|a, b| {
            b.inactive_secs
                .cmp(&a.inactive_secs)
                .then_with(|| a.id.cmp(&b.id))
        });

        let Some(first) = candidates.first() else {
            self.defer_cooldown(now);
            return GovernorOutcome::only(GovernorDecision::NoEligibleTabs);
        };

        self.last_suspend = Some(now);
        self.defer_cooldown(now);

        GovernorOutcome {
            decision: GovernorDecision::Suspend,
            suspend: vec![first.id],
            recheck_soon: true,
        }
    }

    fn defer_cooldown(&mut self, now: Instant) {
        let until = now + self.cooldown;

        self.cooldown_until = Some(match self.cooldown_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(entries: &[(usize, u64, bool)]) -> Vec<TabSnapshot> {
        entries
            .iter()
            .map(|(id, inactive_secs, eligible)| TabSnapshot {
                id: *id,
                inactive_secs: *inactive_secs,
                eligible: *eligible,
            })
            .collect()
    }

    #[test]
    fn off_disables_the_governor() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let tabs = tabs(&[(1, 600, true)]);

        for limit in [None, Some(0)] {
            let outcome = governor.evaluate(now, limit, Some(10_000_000), &tabs);

            assert_eq!(outcome.decision, GovernorDecision::Disabled);
            assert!(outcome.suspend.is_empty());
        }
    }

    #[test]
    fn memory_below_budget_does_nothing() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let tabs = tabs(&[(1, 600, true)]);

        let outcome = governor.evaluate(now, Some(512), Some(100 * 1024), &tabs);

        assert_eq!(outcome.decision, GovernorDecision::BelowRecovery);
        assert!(outcome.suspend.is_empty());
    }

    #[test]
    fn memory_exactly_at_the_budget_does_not_suspend() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let tabs = tabs(&[(1, 600, true)]);

        let outcome = governor.evaluate(now, Some(512), Some(512 * 1024), &tabs);

        assert_eq!(outcome.decision, GovernorDecision::WithinBudget);
        assert!(outcome.suspend.is_empty());
        assert!(!outcome.recheck_soon);
    }

    #[test]
    fn memory_above_budget_suspends_the_least_recently_active_tab() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let tabs = tabs(&[(1, 10, true), (2, 300, true), (3, 100, true)]);

        let outcome = governor.evaluate(now, Some(512), Some(600 * 1024), &tabs);

        assert_eq!(outcome.decision, GovernorDecision::Suspend);
        assert_eq!(outcome.suspend, vec![2]);
        assert!(outcome.recheck_soon);
        assert!(governor.armed);
    }

    #[test]
    fn ordering_is_deterministic_with_ties() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let ordered = tabs(&[(7, 120, true), (3, 120, true), (5, 400, true)]);

        let first = governor.evaluate(now, Some(256), Some(300 * 1024), &ordered);
        assert_eq!(first.suspend, vec![5]);

        // Same inactivity: lower id wins.
        let tied = tabs(&[(7, 120, true), (3, 120, true)]);
        let mut governor = MemoryGovernor::default();
        let outcome = governor.evaluate(now, Some(256), Some(300 * 1024), &tied);
        assert_eq!(outcome.suspend, vec![3]);

        // Stable across all input orders.
        let reversed = tabs(&[(3, 120, true), (7, 120, true)]);
        let mut governor = MemoryGovernor::default();
        let outcome = governor.evaluate(now, Some(256), Some(300 * 1024), &reversed);
        assert_eq!(outcome.suspend, vec![3]);
    }

    #[test]
    fn ineligible_tabs_are_never_selected() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let snapshots = tabs(&[(1, 900, false), (2, 500, true), (3, 800, false)]);

        let outcome = governor.evaluate(now, Some(256), Some(300 * 1024), &snapshots);
        assert_eq!(outcome.suspend, vec![2]);

        // No eligible tab at all.
        let mut governor = MemoryGovernor::default();
        let none = tabs(&[(1, 900, false), (2, 800, false)]);
        let outcome = governor.evaluate(now, Some(256), Some(300 * 1024), &none);
        assert_eq!(outcome.decision, GovernorDecision::NoEligibleTabs);
        assert!(outcome.suspend.is_empty());
    }

    #[test]
    fn missing_or_invalid_measurements_do_not_unload_anything() {
        let mut governor = MemoryGovernor::default();
        let now = Instant::now();
        let tabs = tabs(&[(1, 900, true)]);

        assert_eq!(
            governor.evaluate(now, Some(256), None, &tabs).decision,
            GovernorDecision::InvalidMeasurement
        );
        assert_eq!(
            governor.evaluate(now, Some(256), Some(0), &tabs).decision,
            GovernorDecision::InvalidMeasurement
        );
        assert!(!governor.armed);
    }

    #[test]
    fn cooldown_blocks_a_new_episode_after_recovery() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();
        let tabs = tabs(&[(1, 900, true)]);

        // Over budget: suspend.
        let first = governor.evaluate(t0, Some(512), Some(700 * 1024), &tabs);
        assert_eq!(first.decision, GovernorDecision::Suspend);

        // Recovered (<= 90 % of 512 MiB = 460.8 MiB): episode ends.
        let t1 = t0 + Duration::from_secs(2);
        let recovered = governor.evaluate(t1, Some(512), Some(300 * 1024), &tabs);
        assert_eq!(recovered.decision, GovernorDecision::BelowRecovery);
        assert!(!governor.armed);

        // Over budget again immediately: still cooling down.
        let t2 = t1 + Duration::from_secs(5);
        let blocked = governor.evaluate(t2, Some(512), Some(700 * 1024), &tabs);
        assert_eq!(blocked.decision, GovernorDecision::CoolingDown);
        assert!(blocked.suspend.is_empty());

        // After the cooldown a new episode may start.
        let t3 = t1 + COOLDOWN + Duration::from_secs(1);
        let later = governor.evaluate(t3, Some(512), Some(700 * 1024), &tabs);
        assert_eq!(later.decision, GovernorDecision::Suspend);
    }

    #[test]
    fn hysteresis_keeps_the_episode_armed_between_recovery_and_budget() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();
        let tabs = tabs(&[(1, 900, true)]);

        let first = governor.evaluate(t0, Some(100), Some(120 * 1024), &tabs);
        assert_eq!(first.decision, GovernorDecision::Suspend);

        // Between 90 MiB (recovery) and 100 MiB (budget): no action and the
        // episode stays armed, so it does not re-trigger in the band.
        let t1 = t0 + Duration::from_secs(5);
        let band = governor.evaluate(t1, Some(100), Some(95 * 1024), &tabs);
        assert_eq!(band.decision, GovernorDecision::WithinBudget);
        assert!(governor.armed);

        // Still above budget during the armed episode: step spacing stops an
        // immediate second suspension, but after one second it proceeds.
        let t2 = t1 + Duration::from_secs(2);
        let second = governor.evaluate(t2, Some(100), Some(110 * 1024), &tabs);
        assert_eq!(second.decision, GovernorDecision::Suspend);
        assert_eq!(second.suspend, vec![1]);
    }

    #[test]
    fn repeated_suspension_inside_an_episode_is_spaced_and_stops_when_tabs_run_out() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();
        let tabs = tabs(&[(1, 900, true), (2, 500, true)]);

        let first = governor.evaluate(t0, Some(100), Some(150 * 1024), &tabs);
        assert_eq!(first.suspend, vec![1]);

        // Same instant again: step spacing defers it.
        let again = governor.evaluate(t0, Some(100), Some(150 * 1024), &tabs);
        assert_eq!(again.decision, GovernorDecision::CoolingDown);

        // Two seconds later: the next tab is suspended (the first would be
        // marked ineligible by the caller once suspended).
        let later = t0 + Duration::from_secs(2);
        let second = governor.evaluate(later, Some(100), Some(150 * 1024), &tabs[1..]);
        assert_eq!(second.decision, GovernorDecision::Suspend);
        assert_eq!(second.suspend, vec![2]);

        // No eligible tabs left.
        let none = self::tabs(&[]);
        let t3 = later + Duration::from_secs(2);
        let exhausted = governor.evaluate(t3, Some(100), Some(150 * 1024), &none);
        assert_eq!(exhausted.decision, GovernorDecision::NoEligibleTabs);
    }

    #[test]
    fn dialog_blocked_tabs_are_skipped_while_others_remain_eligible() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();

        // Tab 1 is the least recently active but has a modal dialog open;
        // tab 2 is the only tab the governor may suspend.
        let snapshots = tabs(&[(1, 900, false), (2, 500, true)]);
        let outcome = governor.evaluate(t0, Some(100), Some(150 * 1024), &snapshots);

        assert_eq!(outcome.decision, GovernorDecision::Suspend);
        assert_eq!(outcome.suspend, vec![2]);
    }

    #[test]
    fn no_tab_is_suspended_while_dialog_blocked_tabs_wait_and_resumes_when_they_close() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();

        // Every idle tab has a dialog open: the governor must wait.
        let blocked = tabs(&[(1, 900, false), (2, 500, false)]);
        let outcome = governor.evaluate(t0, Some(100), Some(150 * 1024), &blocked);

        assert_eq!(outcome.decision, GovernorDecision::NoEligibleTabs);
        assert!(outcome.suspend.is_empty());
        assert!(!outcome.recheck_soon);

        // Once the dialog closes, the next sample suspends the least recently
        // active tab normally.
        let released = tabs(&[(1, 900, true), (2, 500, true)]);
        let t1 = t0 + Duration::from_secs(1);
        let resumed = governor.evaluate(t1, Some(100), Some(150 * 1024), &released);

        assert_eq!(resumed.decision, GovernorDecision::Suspend);
        assert_eq!(resumed.suspend, vec![1]);
        assert!(resumed.recheck_soon);
    }

    #[test]
    fn changing_the_budget_resets_the_episode() {
        let mut governor = MemoryGovernor::default();
        let t0 = Instant::now();
        let tabs = tabs(&[(1, 900, true)]);

        let first = governor.evaluate(t0, Some(100), Some(150 * 1024), &tabs);
        assert_eq!(first.decision, GovernorDecision::Suspend);
        assert!(governor.armed);

        // A new budget starts clean: no lingering cooldown from the old one.
        let changed = governor.evaluate(t0, Some(2048), Some(150 * 1024), &tabs);
        assert_eq!(changed.decision, GovernorDecision::BelowRecovery);
        assert!(!governor.armed);

        let over = governor.evaluate(t0, Some(2048), Some(4096 * 1024), &tabs);
        assert_eq!(over.decision, GovernorDecision::Suspend);
    }
}
