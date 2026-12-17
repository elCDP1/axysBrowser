use gtk::Stack;
use std::rc::Rc;
use std::time::Instant;
use webkit6::WebView;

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
    pub web_view: Option<WebView>,
    /// True while the tab has no engine view and shows the placeholder.
    pub is_suspended: bool,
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
}

impl Tab {
    pub fn new(id: usize, content: Stack, web_view: WebView) -> Self {
        Self {
            id,
            title: rust_i18n::t!("app.new_tab").to_string(),
            uri: "axys://newtab".to_string(),
            content,
            web_view: Some(web_view),
            is_suspended: false,
            last_active: Instant::now(),
            history: vec!["axys://newtab".to_string()],
            history_index: 0,
            nav_serial: 0,
            committed: false,
            return_to_internal: false,
        }
    }

    /// Drops the engine view and marks the tab suspended. The caller removes
    /// the view's widget from the tab's stack and shows the placeholder.
    pub fn mark_suspended(&mut self) -> Option<WebView> {
        self.is_suspended = true;

        self.web_view.take()
    }

    /// Installs a freshly created view and clears the suspended state.
    pub fn mark_reactivated(&mut self, view: WebView) {
        self.web_view = Some(view);
        self.is_suspended = false;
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

/// Whether an inactive tab is due for automatic suspension. Tabs playing
/// audio are never unloaded; a suspended or active tab is left alone; `None`
/// (or `Some(0)`) disables automatic unloading. (Tabs have no pin state in
/// this browser, so only audio and activity keep a tab alive.)
pub fn auto_unload_due(
    inactive_secs: u64,
    limit_minutes: Option<u64>,
    is_active: bool,
    is_suspended: bool,
    is_playing_audio: bool,
) -> bool {
    let Some(minutes) = limit_minutes.filter(|minutes| *minutes > 0) else {
        return false;
    };

    !is_active && !is_suspended && !is_playing_audio && inactive_secs >= minutes.saturating_mul(60)
}

/// Bounds per-tab memory on long sessions / SPA navigation storms.
const MAX_TAB_HISTORY: usize = 100;

/// Pushes a visited URI onto a back/forward stack, trimming the forward tail
/// and bounding the total size. Split out from [`Tab::push_history`] so the
/// cursor semantics can be unit-tested without constructing GTK widgets.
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
        assert!(!auto_unload_due(3600, None, false, false, false));
        assert!(!auto_unload_due(3600, Some(0), false, false, false));
        assert!(!auto_unload_due(899, Some(15), false, false, false));
        assert!(auto_unload_due(900, Some(15), false, false, false));

        // The active tab, an already suspended tab and a tab playing audio
        // are never unloaded.
        assert!(!auto_unload_due(3600, Some(15), true, false, false));
        assert!(!auto_unload_due(3600, Some(15), false, true, false));
        assert!(!auto_unload_due(3600, Some(15), false, false, true));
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
    fn push_bounds_history_and_keeps_cursor_valid() {
        let mut history: Vec<String> = (0..MAX_TAB_HISTORY).map(|i| i.to_string()).collect();

        let mut index = history.len() - 1;

        push_history_in(&mut history, &mut index, "new".to_string());

        assert_eq!(history.len(), MAX_TAB_HISTORY);
        assert_eq!(index, MAX_TAB_HISTORY - 1);
        assert_eq!(history.last().map(String::as_str), Some("new"));
    }
}
