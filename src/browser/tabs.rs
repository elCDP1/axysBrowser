use crate::browser::engine::View;
use gtk::Stack;
use std::rc::Rc;
use std::time::Instant;

/// Opens a tab; `None` = blank new tab, `Some(uri)` = starting page.
/// Returns the new tab id.
pub type NewTabCallback = Rc<dyn Fn(Option<&str>) -> usize>;

pub struct Tab {
    pub id: usize,
    pub title: String,
    pub uri: String,
    pub content: Stack,
    /// `None` while the tab is suspended: its engine view was dropped to free
    /// the page's memory and is recreated on reactivation.
    pub web_view: Option<View>,
    /// True while the tab has no engine view and shows the placeholder.
    pub is_suspended: bool,
    /// Zoom level the page had when the tab was suspended; re-applied when its
    /// engine view is recreated.
    pub zoom_level: f64,
    /// True after the engine view was recreated by reactivation: the fresh
    /// view's native back/forward list starts at the restored URL, so history
    /// navigation must use this tab's recorded history instead.
    pub restored_history: bool,
    /// Scroll offset (CSS pixels) captured when the tab was suspended.
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// True once the suspended view's scroll offset has been read and the
    /// view has been torn down.
    pub scroll_ready: bool,
    /// Scroll offset to apply once the recreated view finishes loading; taken
    /// on the first completed load so later navigations start at the top.
    pub restore_scroll: Option<(f64, f64)>,
    /// Generation of the view currently installed in this tab. It increases
    /// each time a fresh view is installed, so an asynchronous scroll capture
    /// from an older (suspended and closed) view never overwrites the state of
    /// a reactivated or re-suspended tab.
    pub view_serial: u64,
    /// When this tab was last the active tab (for automatic unloading).
    pub last_active: Instant,
    pub history: Vec<String>,
    pub history_index: usize,
    /// Incremented on every web navigation started from the UI; lets the
    /// load watchdog tell whether it still refers to the current load.
    pub nav_serial: u64,
    /// True once the current load has committed (the page is being shown).
    pub committed: bool,
    /// True when the current web page was opened from an internal page.
    /// WebKit's own history can contain redirects but not the native New Tab
    /// page, so the first Back must use this tab's history instead.
    pub return_to_internal: bool,
    /// Number of browser dialogs (authentication prompts) open for this tab.
    /// The memory governor never suspends a tab with an outstanding prompt.
    pub pending_dialog: u32,
}

impl Tab {
    pub fn new(id: usize, content: Stack, web_view: View) -> Self {
        Self {
            id,
            title: rust_i18n::t!("app.new_tab").to_string(),
            uri: "axys://newtab".to_string(),
            content,
            web_view: Some(web_view),
            is_suspended: false,
            zoom_level: 1.0,
            restored_history: false,
            scroll_x: 0.0,
            scroll_y: 0.0,
            scroll_ready: true,
            restore_scroll: None,
            view_serial: 1,
            last_active: Instant::now(),
            history: vec!["axys://newtab".to_string()],
            history_index: 0,
            nav_serial: 0,
            committed: false,
            return_to_internal: false,
            pending_dialog: 0,
        }
    }

    /// Drops the engine view and marks the tab suspended. The caller removes
    /// the view's widget from the tab's stack and shows the placeholder.
    pub fn mark_suspended(&mut self) -> Option<View> {
        self.is_suspended = true;

        self.web_view.take()
    }

    /// Installs a freshly created view and clears the suspended state.
    pub fn mark_reactivated(&mut self, view: View) {
        self.web_view = Some(view);
        self.is_suspended = false;
        self.restored_history = true;
        self.restore_scroll = scroll_offset_to_restore(self.scroll_x, self.scroll_y);
        self.scroll_ready = true;
        self.view_serial = self.view_serial.wrapping_add(1);
        self.last_active = Instant::now();
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub fn push_history(&mut self, uri: String) {
        push_history_in(&mut self.history, &mut self.history_index, uri);
    }

    /// Keeps the tab's back/forward stack in step with engine-driven URL
    /// changes (links, redirects, pushState, native Back/Forward). Internal
    /// pages are recorded by the navigation code instead.
    pub fn sync_history(&mut self, uri: &str) {
        sync_history_in(&mut self.history, &mut self.history_index, uri);
    }

    pub fn go_back(&mut self) -> Option<String> {
        if !self.can_go_back() {
            return None;
        }

        self.history_index -= 1;

        self.history.get(self.history_index).cloned()
    }

    pub fn go_forward(&mut self) -> Option<String> {
        if !self.can_go_forward() {
            return None;
        }

        self.history_index += 1;

        self.history.get(self.history_index).cloned()
    }
}

/// Whether an open dialog must block automatic suspension. `has_pending_dialog`
/// covers prompts tied to one tab (for example authentication) and
/// `any_dialog_open` covers process-wide engine dialogs whose callbacks do not
/// identify the owning tab. Both are treated the same: a global dialog blocks
/// every tab because the owner cannot be proven.
pub fn dialog_blocks_suspension(has_pending_dialog: bool, any_dialog_open: bool) -> bool {
    has_pending_dialog || any_dialog_open
}

/// Shared state guard for every automatic suspension policy. Active tabs,
/// already suspended tabs, audio playback, a load in progress and open dialogs
/// all block automatic unloading.
fn automatic_suspension_blocked(
    is_active: bool,
    is_suspended: bool,
    is_playing_audio: bool,
    is_loading: bool,
    dialog_blocked: bool,
) -> bool {
    is_active || is_suspended || is_playing_audio || is_loading || dialog_blocked
}

/// Whether an inactive tab is due for automatic suspension. Tabs playing
/// audio, tabs loading/navigating, tabs with an open dialog (per-tab or
/// process-wide), suspended tabs and the active tab are never unloaded;
/// `None` (or `Some(0)`) disables automatic unloading. (Tabs have no pin
/// state in this browser, so only these protections keep a tab alive.)
pub fn auto_unload_due(
    inactive_secs: u64,
    limit_minutes: Option<u64>,
    is_active: bool,
    is_suspended: bool,
    is_playing_audio: bool,
    is_loading: bool,
    dialog_blocked: bool,
) -> bool {
    let Some(minutes) = limit_minutes.filter(|minutes| *minutes > 0) else {
        return false;
    };

    !automatic_suspension_blocked(
        is_active,
        is_suspended,
        is_playing_audio,
        is_loading,
        dialog_blocked,
    ) && inactive_secs >= minutes.saturating_mul(60)
}

/// Whether the memory-pressure governor may suspend a tab. The active tab,
/// suspended tabs and tabs without a view are left alone; tabs playing audio,
/// loading/navigating or showing a browser dialog (per-tab or process-wide)
/// are also never unloaded. This is separate from [`auto_unload_due`] (the
/// time-based policy) but shares the same protection rules.
pub fn memory_suspend_eligible(
    is_active: bool,
    is_suspended: bool,
    has_view: bool,
    is_playing_audio: bool,
    is_loading: bool,
    dialog_blocked: bool,
) -> bool {
    has_view
        && !automatic_suspension_blocked(
            is_active,
            is_suspended,
            is_playing_audio,
            is_loading,
            dialog_blocked,
        )
}

/// Whether an asynchronous scroll capture still belongs to the tab's
/// currently suspended view. After reactivation `view_serial` advances and a
/// view is present again, so a late callback from the old view is ignored.
pub(crate) fn scroll_capture_applies(
    callback_serial: u64,
    view_serial: u64,
    is_suspended: bool,
    has_view: bool,
) -> bool {
    callback_serial == view_serial && is_suspended && !has_view
}

/// Scroll offset to restore on a reactivated tab. Zero, negative or
/// non-finite values (a failed script read or a page at the top) queue no
/// scroll; negative components are clamped to the page origin.
fn scroll_offset_to_restore(x: f64, y: f64) -> Option<(f64, f64)> {
    if x.is_finite() && y.is_finite() && (x > 0.0 || y > 0.0) {
        Some((x.max(0.0), y.max(0.0)))
    } else {
        None
    }
}

/// Bounds per-tab memory on long sessions / SPA navigation storms.
const MAX_TAB_HISTORY: usize = 100;

/// Pushes a visited URI onto a back/forward stack, trimming the forward tail
/// and bounding the total size. Split out from [`Tab::push_history`] so the
/// cursor semantics can be unit-tested without constructing GTK widgets.
fn is_web_uri(uri: &str) -> bool {
    uri.starts_with("http://") || uri.starts_with("https://") || uri.starts_with("file://")
}

/// Records an engine-driven URL change. A URL matching the previous or next
/// entry is a Back/Forward traversal (move the cursor, no duplicate); anything
/// else is a new navigation and trims the forward tail like [`push_history_in`].
fn sync_history_in(history: &mut Vec<String>, history_index: &mut usize, uri: &str) {
    if !is_web_uri(uri) {
        return;
    }

    if history
        .get(*history_index)
        .is_some_and(|entry| entry == uri)
    {
        return;
    }

    if *history_index > 0
        && history
            .get(*history_index - 1)
            .is_some_and(|entry| entry == uri)
    {
        *history_index -= 1;

        return;
    }

    if *history_index + 1 < history.len()
        && history
            .get(*history_index + 1)
            .is_some_and(|entry| entry == uri)
    {
        *history_index += 1;

        return;
    }

    push_history_in(history, history_index, uri.to_string());
}

fn push_history_in(history: &mut Vec<String>, history_index: &mut usize, uri: String) {
    // Compare against the entry under the cursor, not just the last one:
    // after going back, re-entering the *current* entry must not add a
    // duplicate, but the forward tail must still be discarded otherwise.
    if history.get(*history_index) == Some(&uri) {
        return;
    }

    if *history_index + 1 < history.len() {
        history.truncate(*history_index + 1);
    }

    history.push(uri);

    *history_index = history.len() - 1;

    if history.len() > MAX_TAB_HISTORY {
        let excess = history.len() - MAX_TAB_HISTORY;

        history.drain(0..excess);

        *history_index = history_index.saturating_sub(excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(history: &[&str], index: usize) -> (Vec<String>, usize) {
        (
            history.iter().map(|entry| entry.to_string()).collect(),
            index,
        )
    }

    #[test]
    fn auto_unload_respects_the_limit_active_tabs_and_audio() {
        assert!(!auto_unload_due(
            3600, None, false, false, false, false, false
        ));
        assert!(!auto_unload_due(
            3600,
            Some(0),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(!auto_unload_due(
            899,
            Some(15),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(auto_unload_due(
            900,
            Some(15),
            false,
            false,
            false,
            false,
            false
        ));

        // The active tab, an already suspended tab, a tab playing audio and a
        // tab loading/navigating are never unloaded.
        assert!(!auto_unload_due(
            3600,
            Some(15),
            true,
            false,
            false,
            false,
            false
        ));
        assert!(!auto_unload_due(
            3600,
            Some(15),
            false,
            true,
            false,
            false,
            false
        ));
        assert!(!auto_unload_due(
            3600,
            Some(15),
            false,
            false,
            true,
            false,
            false
        ));
        assert!(!auto_unload_due(
            3600,
            Some(15),
            false,
            false,
            false,
            true,
            false
        ));
    }

    #[test]
    fn auto_unload_blocks_tabs_with_pending_or_global_dialogs_and_resumes_when_they_close() {
        // Per-tab pending dialog and process-wide engine dialog (owner tab
        // unknown) both block automatic unloading.
        assert!(dialog_blocks_suspension(true, false));
        assert!(dialog_blocks_suspension(false, true));
        assert!(dialog_blocks_suspension(true, true));
        assert!(!dialog_blocks_suspension(false, false));

        for dialog_blocked in [
            dialog_blocks_suspension(true, false),
            dialog_blocks_suspension(false, true),
        ] {
            assert!(!auto_unload_due(
                3600,
                Some(15),
                false,
                false,
                false,
                false,
                dialog_blocked
            ));
        }

        // Once the dialog closes the same idle tab qualifies again.
        assert!(auto_unload_due(
            3600,
            Some(15),
            false,
            false,
            false,
            false,
            false
        ));
    }

    #[test]
    fn memory_governor_skips_active_audio_loading_and_dialog_tabs() {
        // Only an ordinary, idle background tab with a live view is eligible.
        assert!(memory_suspend_eligible(
            false, false, true, false, false, false
        ));

        assert!(!memory_suspend_eligible(
            true, false, true, false, false, false
        ));
        assert!(!memory_suspend_eligible(
            false, true, true, false, false, false
        ));
        assert!(!memory_suspend_eligible(
            false, false, false, false, false, false
        ));
        assert!(!memory_suspend_eligible(
            false, false, true, true, false, false
        ));
        assert!(!memory_suspend_eligible(
            false, false, true, false, true, false
        ));
        assert!(!memory_suspend_eligible(
            false, false, true, false, false, true
        ));
    }

    #[test]
    fn late_scroll_callbacks_do_not_overwrite_a_reactivated_or_new_tab() {
        // Suspended view installed at serial 1: its capture is applied.
        assert!(scroll_capture_applies(1, 1, true, false));
        // A tab with a live view is not waiting for a suspended capture.
        assert!(!scroll_capture_applies(1, 1, false, true));

        // Reactivation installs a new view (serial 2): the old callback from
        // serial 1 must be ignored, also after a later re-suspension.
        assert!(!scroll_capture_applies(1, 2, true, false));
        assert!(!scroll_capture_applies(1, 2, false, true));
        assert!(scroll_capture_applies(2, 2, true, false));
    }

    #[test]
    fn restored_scroll_ignores_zero_invalid_and_negative_offsets() {
        assert_eq!(scroll_offset_to_restore(0.0, 0.0), None);
        assert_eq!(scroll_offset_to_restore(12.0, 340.0), Some((12.0, 340.0)));
        assert_eq!(scroll_offset_to_restore(0.0, 400.0), Some((0.0, 400.0)));
        assert_eq!(scroll_offset_to_restore(-5.0, 10.0), Some((0.0, 10.0)));
        assert_eq!(scroll_offset_to_restore(f64::NAN, 10.0), None);
        assert_eq!(scroll_offset_to_restore(10.0, f64::INFINITY), None);
    }

    #[test]
    fn history_survives_suspend_restore_and_back_forward_without_duplicates() {
        let (mut history, mut index) = state(&["axys://newtab", "https://a", "https://b"], 2);

        // Reported URI while suspending and after restoring the same page
        // must not duplicate the history entry.
        sync_history_in(&mut history, &mut index, "https://b");
        sync_history_in(&mut history, &mut index, "https://b");
        assert_eq!(history.len(), 3);
        assert_eq!(index, 2);

        // Back/forward walks the preserved entries and keeps the cursor valid.
        assert_eq!(history[index], "https://b");
        assert_eq!(
            {
                index -= 1;
                history[index].as_str()
            },
            "https://a"
        );
        assert_eq!(
            {
                index += 1;
                history[index].as_str()
            },
            "https://b"
        );
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn push_appends_and_moves_cursor() {
        let (mut history, mut index) = state(&["a"], 0);

        push_history_in(&mut history, &mut index, "b".to_string());

        assert_eq!(history, vec!["a", "b"]);
        assert_eq!(index, 1);
    }

    #[test]
    fn push_ignores_reentry_of_current_entry() {
        // Reproduces the old bug: [a, b] with the cursor on `a` re-entering
        // `a` produced [a, a] and a broken back target.
        let (mut history, mut index) = state(&["a", "b"], 0);

        push_history_in(&mut history, &mut index, "a".to_string());

        assert_eq!(history, vec!["a", "b"]);
        assert_eq!(index, 0);
    }

    #[test]
    fn push_trims_forward_tail() {
        let (mut history, mut index) = state(&["a", "b", "c"], 0);

        push_history_in(&mut history, &mut index, "d".to_string());

        assert_eq!(history, vec!["a", "d"]);
        assert_eq!(index, 1);
    }

    #[test]
    fn sync_records_new_pages_and_trims_the_forward_tail() {
        let (mut history, mut index) = state(&["axys://newtab", "https://a"], 1);

        sync_history_in(&mut history, &mut index, "https://b");

        assert_eq!(history, vec!["axys://newtab", "https://a", "https://b"]);
        assert_eq!(index, 2);

        // Back in the stack, then a new page discards the forward entry.
        sync_history_in(&mut history, &mut index, "https://a");
        assert_eq!(index, 1);

        sync_history_in(&mut history, &mut index, "https://c");
        assert_eq!(history, vec!["axys://newtab", "https://a", "https://c"]);
        assert_eq!(index, 2);
    }

    #[test]
    fn sync_moves_the_cursor_on_native_back_and_forward() {
        let (mut history, mut index) = state(&["https://a", "https://b", "https://c"], 2);

        sync_history_in(&mut history, &mut index, "https://b");
        assert_eq!(index, 1);
        assert_eq!(history.len(), 3);

        sync_history_in(&mut history, &mut index, "https://a");
        assert_eq!(index, 0);

        sync_history_in(&mut history, &mut index, "https://b");
        assert_eq!(index, 1);

        // Re-reporting the current entry is a no-op.
        sync_history_in(&mut history, &mut index, "https://b");
        assert_eq!(index, 1);
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn sync_ignores_internal_and_blank_pages() {
        let (mut history, mut index) = state(&["axys://newtab"], 0);

        sync_history_in(&mut history, &mut index, "about:blank");
        sync_history_in(&mut history, &mut index, "axys://resources");

        assert_eq!(history, vec!["axys://newtab"]);
        assert_eq!(index, 0);
    }

    #[test]
    fn push_bounds_history_and_keeps_cursor_valid() {
        let mut history: Vec<String> = (0..MAX_TAB_HISTORY).map(|i| i.to_string()).collect();

        let mut index = history.len() - 1;

        push_history_in(&mut history, &mut index, "new".to_string());

        assert_eq!(history.len(), MAX_TAB_HISTORY);
        assert_eq!(index, MAX_TAB_HISTORY - 1);
        assert_eq!(history.last().map(String::as_str), Some("new"));
    }
}
