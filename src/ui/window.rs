use gtk::prelude::*;
use gtk::{
    Application, ApplicationWindow, Box, Orientation, Stack, StackTransitionType, gdk, gio,
    glib::Propagation, style_context_add_provider_for_display,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::app_state::AppState;
use crate::browser::address::SearchConfig;
use crate::browser::engine::{
    BrowserEngine, LoadState, MenuItem, Session, View, ViewConfig, WeakView,
};
use crate::browser::tabs::{NewTabCallback, Tab};
use crate::internal::pages::resources::TabRow;
use crate::internal::pages::tools::ToolAction;
use crate::internal::router;
use crate::internal::router::PageCallbacks;

use super::actions::{WindowActions, register_window_actions};
use super::bookmarks::BookmarkBar;
use super::findbar::FindBar;
use super::menu::{ShowPicker, TabAction, TabMenuState, tab_menu_entries};
use super::navigation::{address_text_for, begin_web_load, is_tab_target, resolve_target};
use super::tabs::TabBar;
use super::toolbar::{Toolbar, ToolbarOptions};

fn maximize_window(window: &ApplicationWindow) {
    window.maximize();
}

type TabIdSlot = Rc<RefCell<Option<Rc<dyn Fn(usize)>>>>;
type FreeMemorySlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

#[cfg(target_os = "linux")]
type RelatedTabCallback = Rc<dyn Fn(&View, Option<String>) -> Option<View>>;

#[cfg(target_os = "linux")]
type OpenPopup = Rc<dyn Fn(&View, Option<String>) -> Option<View>>;

type OpenTab = Rc<dyn Fn(Option<&str>, Option<View>, bool) -> (usize, View)>;
/// Eligibility check shared by the governor and user-requested suspensions
/// ("Free memory now" and the per-tab suspend button on `axys://resources`).
/// It applies the same protections so no route drops a view behind an open
/// dialog, while loading/navigating or while playing audio.
fn tab_suspend_eligible(tab: &Tab, active_id: usize, dialog_open: bool) -> bool {
    let playing = tab
        .web_view
        .as_ref()
        .is_some_and(|view| view.is_playing_audio());
    let loading = tab.web_view.as_ref().is_some_and(|view| view.is_loading());
    let dialog_blocked =
        crate::browser::tabs::dialog_blocks_suspension(tab.pending_dialog > 0, dialog_open);

    crate::browser::tabs::memory_suspend_eligible(
        tab.id == active_id,
        tab.is_suspended,
        tab.web_view.is_some(),
        playing,
        loading,
        dialog_blocked,
    )
}

#[cfg(target_os = "windows")]
type PageHit = (View, f64, f64);
#[cfg(target_os = "windows")]
type PressInterceptor = Rc<dyn Fn(f64, f64) -> bool>;
#[cfg(target_os = "windows")]
type RightClickHandler = Rc<dyn Fn(f64, f64)>;

/// Finds the popup an engine uses for its context menu. WebKitGTK attaches a
/// `GtkPopoverMenu` to the view; Servo attaches a `GtkPopover` to its picture.
fn find_context_popover(widget: &gtk::Widget) -> Option<gtk::Popover> {
    let mut child = widget.first_child();

    while let Some(current) = child {
        if let Some(popover) = current.downcast_ref::<gtk::Popover>() {
            return Some(popover.clone());
        }

        if let Some(found) = find_context_popover(&current) {
            return Some(found);
        }

        child = current.next_sibling();
    }

    None
}

/// Attaches the window's gesture tracker to the context-menu popup. The menu
/// is created just after the engine asks for its entries, so a few short
/// retries cover that delay. Motion that passes the drag threshold closes the
/// popup and lets the normal gesture run.
fn attach_popover_gesture(
    view: WeakView,
    handle_slot: Rc<RefCell<Option<super::gestures::GestureHandle>>>,
    attached: Rc<RefCell<Option<gtk::glib::WeakRef<gtk::Popover>>>>,
    attempts: u8,
) {
    let delay_ms = if attempts == 5 { 0 } else { 10 };

    gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
        let Some(view) = view.upgrade() else {
            return;
        };
        let Some(popover) = find_context_popover(view.widget()) else {
            if attempts > 0 {
                attach_popover_gesture(view.downgrade(), handle_slot, attached, attempts - 1);
            }

            return;
        };

        let already_attached = {
            attached
                .borrow()
                .as_ref()
                .and_then(|weak| weak.upgrade())
                .is_some_and(|old| old == popover)
        };

        if already_attached {
            return;
        }

        let Some(handle) = handle_slot.borrow().clone() else {
            return;
        };

        let popover_for_close = popover.clone();

        handle.attach_closing_on_drag(&popover, Rc::new(move || popover_for_close.popdown()));
        *attached.borrow_mut() = Some(popover.downgrade());
    });
}

/// Process-wide counter for web-notification ids. Per-window counters reused
/// the same ids across windows, so dismissing one notification also wiped
/// every other window's notification with that id.
static NEXT_WEB_NOTIFICATION: AtomicU64 = AtomicU64::new(1);

/// Schemes whose loaded page makes a tab a real "web" page (as opposed to
/// an internal `axys://` page). Used to decide what the page-scoped tools
/// (view source, inspector, zoom) should act on.
fn is_web_uri(uri: &str) -> bool {
    uri.starts_with("http://") || uri.starts_with("https://") || uri.starts_with("file://")
}

const MIN_ZOOM_LEVEL: f64 = 0.25;
const MAX_ZOOM_LEVEL: f64 = 5.0;

/// The one zoom step used by the menu, keyboard shortcuts and Ctrl+wheel.
fn adjusted_zoom_level(current: f64, delta: f64) -> f64 {
    (current + delta).clamp(MIN_ZOOM_LEVEL, MAX_ZOOM_LEVEL)
}

/// The zoom level an action produces. A zero delta is Reset (Ctrl+0 and the
/// menu's Reset button): it restores the configured default zoom, never a
/// hard-coded 100%.
fn zoom_for_action(current: f64, delta: f64, default_zoom: f64) -> f64 {
    if delta == 0.0 {
        default_zoom
    } else {
        adjusted_zoom_level(current, delta)
    }
}

/// Whether a view may be the target of a page action (Print…, Save page as…).
///
/// A background tab keeps its `WebView` alive but unmapped, and a tab closed
/// while a file dialog was open may still be referenced: acting on either
/// would print or export a page the user is not looking at. Only a mapped
/// view that holds a real document qualifies.
fn page_action_target(is_mapped: bool, uri: Option<&str>) -> bool {
    is_mapped && uri.is_some_and(is_web_uri)
}

/// Whether Ctrl+wheel may zoom a view: only the active tab showing real web
/// content qualifies. A background tab keeps its view mapped or unmapped, and
/// an internal `axys://` tab still owns a hidden web view, so neither may be
/// zoomed by a wheel event.
fn zoom_wheel_target(is_active: bool, is_mapped: bool, uri: Option<&str>) -> bool {
    is_active && page_action_target(is_mapped, uri)
}

/// Whether Back should delegate to WebKit's history.
///
/// A web page opened from a native internal page (New Tab, About, …) has an
/// internal entry in the tab history that WebKit cannot see. Prefer that
/// entry for the first Back, even when WebKit reports a redirect as its
/// back target; otherwise the user would have to press Back twice to leave
/// the site.
fn use_webkit_back(on_web_page: bool, return_to_internal: bool, can_go_back: bool) -> bool {
    on_web_page && !return_to_internal && can_go_back
}

/// Back/Forward state for the toolbar. The tab's recorded history is
/// authoritative; the engine's own stack is ignored after the view was
/// recreated by reactivation (its first entry is just the restored URL).
fn combined_navigation_state(
    tab_can_go_back: bool,
    tab_can_go_forward: bool,
    restored_history: bool,
    view_can_go_back: bool,
    view_can_go_forward: bool,
) -> (bool, bool) {
    let engine_back = !restored_history && view_can_go_back;
    let engine_forward = !restored_history && view_can_go_forward;

    (
        tab_can_go_back || engine_back,
        tab_can_go_forward || engine_forward,
    )
}

/// Whether an asynchronous "Save page as…" may still export.
///
/// The file dialog is modal but the browser is not frozen: the user can close
/// the tab, switch away from it or navigate while the dialog is open. Only a
/// still-mapped view holding the very document the dialog was opened for may
/// be written out; anything else would export a page nobody asked for.
fn save_target_unchanged(
    is_mapped: bool,
    current_uri: Option<&str>,
    expected_uri: Option<&str>,
) -> bool {
    is_mapped && current_uri == expected_uri
}

/// Window title, Chromium style: the active page's title plus the app name.
///
/// Private windows name themselves, so a private page can never be mistaken
/// for a normal one from the task switcher.
fn window_title_for(page_title: &str, private_mode: bool) -> String {
    let app = if private_mode {
        rust_i18n::t!("privacy.title").to_string()
    } else {
        "axysBrowser".to_string()
    };

    let page_title = page_title.trim();

    if page_title.is_empty() {
        app
    } else {
        format!("{page_title} — {app}")
    }
}

/// The placeholder a suspended tab shows in place of its engine view. It uses
/// the existing theme classes only (no new CSS), and a click anywhere on it
/// asks the tab to reactivate.
fn suspended_placeholder(message: &str, on_click: Rc<dyn Fn()>) -> gtk::Widget {
    let page = Box::new(Orientation::Vertical, 8);

    page.set_halign(gtk::Align::Center);
    page.set_valign(gtk::Align::Center);
    page.set_hexpand(true);
    page.set_vexpand(true);

    let label = gtk::Label::new(Some(message));

    label.add_css_class("dim-label");
    label.set_halign(gtk::Align::Center);
    label.set_wrap(true);

    page.append(&label);

    let click = gtk::GestureClick::new();

    click.connect_released(move |_, _, _, _| {
        on_click();
    });

    page.add_controller(click);

    page.upcast()
}

#[cfg(test)]
mod page_export_tests {
    use super::{page_action_target, save_target_unchanged};

    #[test]
    fn an_async_save_follows_the_document_the_dialog_was_opened_for() {
        let page = Some("https://example.com/a");

        assert!(save_target_unchanged(true, page, page));

        // Navigated while the file dialog was open: export the wrong page?
        assert!(!save_target_unchanged(
            true,
            Some("https://example.com/b"),
            page
        ));

        // Tab closed (its view is gone) or switched away from (unmapped).
        assert!(!save_target_unchanged(false, page, page));
        assert!(!save_target_unchanged(true, None, page));
    }

    #[test]
    fn the_window_title_names_the_page_and_the_browser() {
        assert_eq!(
            super::window_title_for("Rust — Learn", false),
            "Rust — Learn — axysBrowser"
        );

        // No page title yet (a fresh tab): just the app name.
        assert_eq!(super::window_title_for("", false), "axysBrowser");
        assert_eq!(super::window_title_for("   ", false), "axysBrowser");

        // Private windows say so instead of posing as a normal window.
        let private = super::window_title_for("Inbox", true);

        assert!(private.starts_with("Inbox — "), "got {private:?}");
        assert!(!private.contains("axysBrowser"), "got {private:?}");
    }

    #[test]
    fn page_tools_only_act_on_a_mapped_web_page() {
        assert!(page_action_target(true, Some("https://example.com")));
        assert!(page_action_target(true, Some("file:///tmp/a.html")));

        // Internal pages are not documents a print/export action can use.
        assert!(!page_action_target(true, Some("axys://newtab")));

        // A background tab keeps its WebView alive but unmapped.
        assert!(!page_action_target(false, Some("https://example.com")));
        assert!(!page_action_target(true, None));
    }
}

pub fn build_window(app: &Application, state: Rc<AppState>) {
    build_window_with_url(app, state, None);
}

/// Opens a normal window, navigating its first tab to `url` when given.
/// Used for URLs handed by the system (default-browser launches,
/// `xdg-open`), which plain activation would otherwise drop.
pub fn build_window_with_url(app: &Application, state: Rc<AppState>, url: Option<String>) {
    let session = state.session.clone();
    let search = state.search.clone();

    build_browser_window(
        app,
        state.clone(),
        session,
        search,
        false,
        state.downloads.clone(),
        url,
    );
}

pub fn build_private_window(app: &Application, state: Rc<AppState>) {
    let session = Session::ephemeral(state.settings.borrow().tracking_prevention);

    // Private downloads get their own manager: they never appear in normal
    // windows and die with this window. Desktop toasts are muted so
    // filenames don't linger in the shell.
    let downloads = crate::browser::downloads::DownloadManager::new(app.clone());
    downloads.set_private();
    downloads.watch(&session);

    // The search engine follows the profile setting (Chromium-like). Private
    // windows used to force Brave on a private copy, which then silently
    // ignored any engine the user picked while the window was open.
    let search = state.search.clone();

    build_browser_window(app, state, session, search, true, downloads, None);
}

fn build_browser_window(
    app: &Application,
    state: Rc<AppState>,
    session: Session,
    search: Rc<RefCell<SearchConfig>>,
    private_mode: bool,
    downloads: crate::browser::downloads::DownloadManager,
    initial_url: Option<String>,
) {
    let window_title = if private_mode {
        rust_i18n::t!("privacy.title").to_string()
    } else {
        "axysBrowser".to_string()
    };

    let window = ApplicationWindow::builder()
        .application(app)
        .title(window_title)
        .icon_name("axysbrowser")
        .resizable(true)
        .default_width(1100)
        .default_height(720)
        .build();

    // The host's titlebar (WSLg draws one outside the GTK surface) would
    // otherwise show unstyled system buttons above the browser chrome. The
    // tab strip carries our own themed controls instead.
    window.set_decorated(false);

    // Private windows have no banner; this class drives a visible (purple)
    // accent so they can never be mistaken for a normal window.
    if private_mode {
        window.add_css_class("private-window");
    }

    // Shared by the menu row and the `axys://privacy` landing page: entering
    // private mode always opens a separate window, and "exit" closes this one
    // only after the normal window exists (never leaving the user with none).
    let open_private_toggle: Rc<dyn Fn()> = {
        let app = app.clone();
        let state = state.clone();
        let window = window.downgrade();

        Rc::new(move || {
            if private_mode {
                build_window(&app, state.clone());

                if let Some(window) = window.upgrade() {
                    window.close();
                }
            } else {
                build_private_window(&app, state.clone());
            }
        })
    };

    if !state.css_installed.get()
        && let Some(display) = gdk::Display::default()
    {
        style_context_add_provider_for_display(
            &display,
            &state.css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        state.css_installed.set(true);
    }

    let root = Box::new(Orientation::Vertical, 0);

    root.set_hexpand(true);
    root.set_vexpand(true);

    let chrome = Box::new(Orientation::Vertical, 0);

    chrome.add_css_class("browser-chrome");

    // Note: private mode is a window mode toggled from the menu — there is
    // deliberately no top banner (it wasted space and clipped its text).

    let tabs = Rc::new(RefCell::new(Vec::<Tab>::new()));

    let active_id = Rc::new(Cell::new(usize::MAX));
    let next_id = Rc::new(Cell::new(0usize));

    // Late-bound suspension callbacks: navigation and internal pages reach
    // them before the view factory and closures below are built.
    let suspend_slot: TabIdSlot = Rc::new(RefCell::new(None));
    let reactivate_slot: TabIdSlot = Rc::new(RefCell::new(None));
    let free_memory_slot: FreeMemorySlot = Rc::new(RefCell::new(None));

    /// URIs (plus titles) of recently closed tabs, for Ctrl+Shift+T reopen.
    /// Per window, so private restores stay inside the private window.
    const MAX_CLOSED_TABS: usize = 25;

    let closed_tabs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));

    // Per-tab factories that build an `axys://` page on first use. Pages are
    // expensive (history/bookmark rows, favicon loads, /proc scans), so they
    // are no longer prebuilt for every tab: only the page a tab actually
    // shows is constructed. Entries are dropped when the tab closes.
    type PageBuilder = Rc<dyn Fn(&str) -> Option<gtk::Widget>>;

    let page_builders: Rc<RefCell<HashMap<usize, PageBuilder>>> =
        Rc::new(RefCell::new(HashMap::new()));

    // The window's own session honours the profile's cookie policy. Private
    // windows used to hardcode "no third-party" and silently ignored a profile
    // set to "block all cookies": a privacy setting must not stop applying
    // just because the window is private.
    session.apply_cookie_policy(&state.settings.borrow().cookie_policy);

    // One seam session per window: it is what creates pages, so "which engine
    // and which cookie jar" is decided once, not per tab. Cloning it shares
    // the same engine session, so every tab of a window sees one cookie jar.
    let engine_session = session.clone();

    // One permission manager per window: private windows share a single
    // ephemeral one across all their tabs (never persisted), normal
    // windows share the profile-wide persisted one. Absent on the backend
    // that cannot ask a page for a decision at all.
    #[cfg(target_os = "linux")]
    let window_permissions = if private_mode {
        crate::browser::permissions::PermissionManager::ephemeral()
    } else {
        state.permissions.clone()
    };

    // Read live for every request, so toggling the setting applies to tabs
    // that are already open.
    let clipboard_reads: Rc<dyn Fn() -> bool> = {
        let state = state.clone();

        Rc::new(move || state.settings.borrow().allow_clipboard_reads)
    };

    // One history store per window: private windows get an ephemeral one so
    // the session's visits never touch disk *and* their `axys://history`
    // page cannot expose the profile's real, persisted history.
    let window_history = if private_mode {
        crate::browser::history::HistoryManager::ephemeral()
    } else {
        state.history.clone()
    };

    // "Clear browsing data" must act on *this window's* session/history: a
    // private window has to clear its own ephemeral data and must never wipe
    // the profile's cookies, website data, history or on-disk cache.
    let window_clear: crate::app_state::ClearBrowsingData = {
        let state = state.clone();
        let session = session.clone();
        let window_history = window_history.clone();
        let wipe_disk_cache = !private_mode;

        Rc::new(move |done| {
            state.clear_browsing_data(&session, &window_history, wipe_disk_cache, Some(done));
        })
    };

    let top_stack = Stack::new();

    top_stack.set_hexpand(true);
    top_stack.set_vexpand(true);
    top_stack.set_halign(gtk::Align::Fill);
    top_stack.set_valign(gtk::Align::Fill);
    top_stack.set_transition_type(StackTransitionType::None);

    let current_web_view = Rc::new(RefCell::new(None::<View>));

    // Filled once the window root has its gesture tracker. The context-menu
    // popup needs the same tracker to notice a right-drag while it has the
    // pointer.
    let gesture_handle_slot: Rc<RefCell<Option<super::gestures::GestureHandle>>> =
        Rc::new(RefCell::new(None));

    let tabbar_slot: Rc<RefCell<Option<TabBar>>> = Rc::new(RefCell::new(None));

    let toolbar_slot: Rc<RefCell<Option<Toolbar>>> = Rc::new(RefCell::new(None));

    let bookmark_bar_slot: Rc<RefCell<Option<BookmarkBar>>> = Rc::new(RefCell::new(None));

    let findbar_slot: Rc<RefCell<Option<FindBar>>> = Rc::new(RefCell::new(None));

    // Invisible full-size click-catcher for the menu panels (see ui::menu):
    // visible while any panel is open, so any click outside a panel closes
    // everything instead of leaving it hidden under the UI.
    let catcher = gtk::Button::new();

    catcher.set_hexpand(true);
    catcher.set_vexpand(true);
    catcher.set_opacity(0.0);
    catcher.set_can_focus(false);
    catcher.set_visible(false);

    let sync_panels: Rc<dyn Fn()> = {
        let toolbar_slot = toolbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let catcher = catcher.clone();

        Rc::new(move || {
            let any_open = toolbar_slot
                .borrow()
                .as_ref()
                .is_some_and(|toolbar| toolbar.any_panel_open())
                || bookmark_bar_slot
                    .borrow()
                    .as_ref()
                    .is_some_and(|bar| bar.overflow_panel.is_visible());

            catcher.set_visible(any_open);
        })
    };

    let select_tab: Rc<dyn Fn(usize)> = {
        let window_weak = window.downgrade();
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let current_web_view = current_web_view.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let findbar_slot = findbar_slot.clone();

        Rc::new(move |id| {
            let tab = {
                let tabs = tabs.borrow();

                tabs.iter().find(|tab| tab.id == id).map(|tab| {
                    (
                        tab.content.clone(),
                        tab.web_view.clone(),
                        tab.uri.clone(),
                        tab.can_go_back(),
                        tab.can_go_forward(),
                        tab.restored_history,
                    )
                })
            };

            let Some((content, web_view, uri, can_go_back, can_go_forward, restored_history)) = tab
            else {
                return;
            };

            active_id.set(id);

            if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                tab.last_active = std::time::Instant::now();
            }

            top_stack.set_visible_child(&content);

            // An internal page is a native GTK child; the tab's WebView may
            // still hold a previous page (and keep loading it). Only expose it
            // as current when it is actually the visible child, or reload,
            // zoom and the bookmark star would act on a hidden page. A
            // suspended tab has no view at all until it is reactivated.
            let showing_web =
                content.visible_child_name().as_deref() == Some("web") && web_view.is_some();

            // Clear the previous tab's find highlights before switching.
            if let Some(findbar) = findbar_slot.borrow().as_ref()
                && let Some(previous) = current_web_view.borrow().as_ref()
            {
                findbar.stop_in(previous);
            }

            // Switching tabs always dismisses menu panels.
            if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                toolbar.close_panels();
            }

            if let Some(bar) = bookmark_bar_slot.borrow().as_ref() {
                bar.close_panels();
            }

            *current_web_view.borrow_mut() = if showing_web { web_view.clone() } else { None };

            // There is nothing to find on an internal page: close the bar
            // instead of leaving it over the page with a stale count.
            if !showing_web {
                if let Some(findbar) = findbar_slot.borrow().as_ref() {
                    findbar.hide();
                }
            } else if let Some(findbar) = findbar_slot.borrow().as_ref()
                && let Some(view) = web_view.as_ref()
            {
                // Keep an open findbar searching in the newly shown tab.
                findbar.research_in(view);
            }

            if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                let shown_view = if showing_web { web_view.as_ref() } else { None };

                toolbar.address.set_text(address_text_for(&uri));

                toolbar.set_loading(shown_view.is_some_and(|view| view.is_loading()));

                let (back, forward) = combined_navigation_state(
                    can_go_back,
                    can_go_forward,
                    restored_history,
                    shown_view.is_some_and(|view| view.can_go_back()),
                    shown_view.is_some_and(|view| view.can_go_forward()),
                );

                toolbar.set_navigation_state(back, forward);

                toolbar.refresh_bookmark();

                // The hamburger menu's zoom readout follows the tab now
                // shown, not the tab that was active before the switch.
                toolbar.refresh_zoom();
            }

            if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                tabbar.refresh(&tabs.borrow(), id);
            }

            if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                bookmark_bar.refresh();
            }

            // The task switcher used to keep the title of the tab that was
            // active when the window opened: update it on every switch.
            if let Some(window) = window_weak.upgrade() {
                let page_title = tabs
                    .borrow()
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.title.clone())
                    .unwrap_or_default();

                window.set_title(Some(&window_title_for(&page_title, private_mode)));
            }
        })
    };

    // Late-bound slot for `new_tab` (filled once it exists); shared with
    // close_tab (replaces a closed last tab) and the popup opener.
    let new_tab_slot: Rc<RefCell<Option<NewTabCallback>>> = Rc::new(RefCell::new(None));

    // Late-bound adopter for a WebKit-created related view (window.open /
    // target=_blank). It runs synchronously inside the engine's create signal
    // so it can return the new view to WebKit.
    #[cfg(target_os = "linux")]
    let related_tab_slot: Rc<RefCell<Option<RelatedTabCallback>>> = Rc::new(RefCell::new(None));

    let close_tab: Rc<dyn Fn(usize)> = {
        let new_tab_slot = Rc::downgrade(&new_tab_slot);
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let tabbar_slot = tabbar_slot.clone();
        let select_tab = select_tab.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let closed_tabs = closed_tabs.clone();
        let findbar_slot = findbar_slot.clone();
        let page_builders = page_builders.clone();

        Rc::new(move |id| {
            // Closing the last tab: open a fresh blank tab first and then
            // close the old one through the normal path below. Reusing the
            // old WebView (load_html("")) kept its web process, page cache
            // and back/forward list — i.e. the closed page's memory and
            // history — alive; a new view lets WebKit release all of it.
            if tabs.borrow().len() == 1 {
                if !tabs.borrow().iter().any(|tab| tab.id == id) {
                    return;
                }

                let Some(new_tab) = new_tab_slot
                    .upgrade()
                    .and_then(|slot| slot.borrow().clone())
                else {
                    return;
                };

                new_tab(None);
            }

            let was_active = active_id.get() == id;

            let removed = {
                let mut tabs_ref = tabs.borrow_mut();

                tabs_ref
                    .iter()
                    .position(|tab| tab.id == id)
                    .map(|index| tabs_ref.remove(index))
            };

            let Some(removed) = removed else {
                return;
            };

            page_builders.borrow_mut().remove(&id);

            top_stack.remove(&removed.content);

            // Each tab owns its web process (views are never "related"), so
            // ending the page also ends it: otherwise WebKit may keep the
            // closed page's process, and the page's memory with it, alive in
            // its process cache. TerminatedByApi is ignored by the crash
            // handler.
            // A suspended tab has no view to close; a live one owns its web
            // process (views are never "related"), so ending the page also
            // ends it: otherwise WebKit may keep the closed page's process,
            // and the page's memory with it, alive in its process cache.
            if let Some(view) = &removed.web_view {
                view.close();

                // Drop find hooks so the closed tab's controller (and view)
                // can be freed; they re-hook lazily on the next search.
                if let Some(findbar) = findbar_slot.borrow().as_ref() {
                    findbar.forget_hook(view);
                }
            }

            // Remember for Ctrl+Shift+T reopen (skip blank new tabs).
            if removed.uri != "axys://newtab" {
                let mut closed = closed_tabs.borrow_mut();

                closed.push((removed.uri.clone(), removed.title.clone()));

                if closed.len() > MAX_CLOSED_TABS {
                    closed.remove(0);
                }
            }

            if was_active {
                let new_id = tabs.borrow().last().map(|tab| tab.id);

                if let Some(new_id) = new_id {
                    select_tab(new_id);
                }
            }

            if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                tabbar.refresh(&tabs.borrow(), active_id.get());
            }

            if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                bookmark_bar.refresh();
            }
        })
    };

    // Page-scoped tools (view source, zoom) only act on the visible tab's
    // real web page. Native `axys://` pages and background tabs are never
    // targets, so a shortcut cannot zoom or inspect a hidden page.
    let target_view: Rc<dyn Fn() -> Option<View>> = {
        let current_web_view = current_web_view.clone();

        Rc::new(move || {
            current_web_view
                .borrow()
                .as_ref()
                .filter(|view| view.is_mapped() && view.uri().is_some_and(|uri| is_web_uri(&uri)))
                .cloned()
        })
    };

    // Strictly the visible tab. Print and Save must never fall back to a
    // hidden page: on an internal page that would print or save a page from
    // another tab.
    let current_page_view: Rc<dyn Fn() -> Option<View>> = {
        let current_web_view = current_web_view.clone();

        Rc::new(move || {
            current_web_view
                .borrow()
                .as_ref()
                // A hidden tab keeps its WebView alive but unmapped; print
                // and save must only ever act on the page the user sees.
                .filter(|view| page_action_target(view.is_mapped(), view.uri().as_deref()))
                .cloned()
        })
    };

    let tab_rows: Rc<dyn Fn() -> Vec<TabRow>> = {
        // Weak: `tabs` reaches every tab's content Stack, which is the parent
        // of the pages that store this callback. A strong ref would be a
        // `page -> tab_rows -> tabs -> content -> page` cycle.
        let tabs = Rc::downgrade(&tabs);
        let active_id = active_id.clone();

        Rc::new(move || {
            let Some(tabs) = tabs.upgrade() else {
                return Vec::new();
            };

            tabs.borrow()
                .iter()
                .map(|tab| TabRow {
                    id: tab.id,
                    title: tab.title.clone(),
                    url: tab.uri.clone(),
                    active: tab.id == active_id.get(),
                    suspended: tab.is_suspended,
                })
                .collect()
        })
    };

    let zoom_level: Rc<dyn Fn() -> Option<f64>> = {
        let target_view = target_view.clone();

        Rc::new(move || target_view().map(|view| view.zoom_level()))
    };

    // Settings/Welcome option pickers float above the page (in the window
    // overlay) instead of expanding in place and reflowing the content.
    // Pages only own their toggle, so they ask the window to place the list.
    let show_picker: ShowPicker = {
        // Weak: every internal page stores this callback, and the stack owns
        // those pages; a strong capture would be a page <-> stack cycle that
        // keeps the closed window's WebViews alive.
        let toolbar_slot = Rc::downgrade(&toolbar_slot);

        Rc::new(
            move |anchor: gtk::Button,
                  options: Vec<String>,
                  selected: usize,
                  on_pick: Rc<dyn Fn(usize) -> bool>| {
                let Some(toolbar_slot) = toolbar_slot.upgrade() else {
                    return;
                };

                let toolbar = toolbar_slot.borrow();

                let Some(toolbar) = toolbar.as_ref() else {
                    return;
                };

                toolbar
                    .picker_panel
                    .show(&anchor, &options, selected, on_pick);
            },
        )
    };

    let on_tool: Rc<dyn Fn(ToolAction)> = {
        // Weak: this callback is stored inside every internal page, which is
        // a child of the window. Holding the window strongly would make
        // `page -> on_tool -> window -> page` a cycle that never finalizes.
        let window = window.downgrade();

        Rc::new(move |action| {
            let Some(window) = window.upgrade() else {
                return;
            };

            let name = match action {
                ToolAction::Bookmarks => "win.bookmarks",
                ToolAction::Resources => "win.resources",
                ToolAction::DownloadsFolder => "win.open-downloads-folder",
            };

            let _ = gtk::prelude::WidgetExt::activate_action(&window, name, None);
        })
    };

    let navigate_tab: Rc<dyn Fn(usize, String)> = {
        let tabs = tabs.clone();
        let top_stack = top_stack.clone();
        let active_id = active_id.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let current_web_view = current_web_view.clone();
        let search = search.clone();
        let page_builders = page_builders.clone();
        let reactivate_slot = reactivate_slot.clone();

        Rc::new(move |id, input| {
            // A suspended tab has no view yet: recreate one before navigating.
            let reactivate = {
                let suspended = tabs
                    .borrow()
                    .iter()
                    .any(|tab| tab.id == id && tab.is_suspended);

                if suspended {
                    reactivate_slot.borrow().clone()
                } else {
                    None
                }
            };

            if let Some(reactivate) = reactivate {
                reactivate(id);
            }

            let target = {
                let config = search.borrow();

                resolve_target(&input, &config)
            };

            // A navigation started from the toolbar or a shortcut replaces
            // the page under any open panel, so dismiss them for the active
            // tab (background tabs must not close the visible tab's panels).
            if active_id.get() == id {
                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.close_panels();
                }

                if let Some(bar) = bookmark_bar_slot.borrow().as_ref() {
                    bar.close_panels();
                }
            }

            if let Some(page) = router::page_name(&target) {
                let (content, web_view, can_go_back, can_go_forward) = {
                    let mut tabs_ref = tabs.borrow_mut();

                    let Some(tab) = tabs_ref.iter_mut().find(|tab| tab.id == id) else {
                        return;
                    };

                    if tab.uri.starts_with("http://") || tab.uri.starts_with("https://") {
                        let current = tab.uri.clone();

                        tab.push_history(current);
                    }

                    tab.uri = target.clone();

                    tab.title = router::page_title(&target);

                    tab.restore_scroll = None;

                    tab.return_to_internal = false;

                    tab.push_history(target.clone());

                    // Invalidate the watchdog of any load left behind: the
                    // page is hidden now and must not be replaced by a
                    // timeout page after the user navigated away.
                    tab.nav_serial += 1;

                    (
                        tab.content.clone(),
                        tab.web_view.clone(),
                        tab.can_go_back(),
                        tab.can_go_forward(),
                    )
                };

                if active_id.get() == id {
                    *current_web_view.borrow_mut() = None;
                }

                if let Some(view) = &web_view {
                    view.stop_loading();
                }

                // Switching to an internal page maps it synchronously, and a
                // map handler (axys://resources) reads the tab list. Running this
                // outside the `tabs` borrow avoids a re-entrant borrow panic.
                // The page is built on first use.
                if content.child_by_name(page).is_none() {
                    let builder = page_builders.borrow().get(&id).cloned();

                    if let Some(builder) = builder
                        && let Some(widget) = builder(&target)
                    {
                        content.add_named(&widget, Some(page));
                    }
                }

                content.set_visible_child_name(page);

                if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                    tabbar.refresh(&tabs.borrow(), active_id.get());
                }

                if active_id.get() == id {
                    top_stack.set_visible_child(&content);

                    if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                        toolbar.address.set_text(address_text_for(&target));

                        toolbar.set_loading(false);

                        toolbar.set_navigation_state(can_go_back, can_go_forward);
                    }

                    if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                        bookmark_bar.refresh();
                    }
                }

                return;
            }

            if !is_tab_target(&target) {
                // External targets typed in the address bar (mailto:, tel:,
                // sms:) have no page to show: hand them to the desktop and
                // leave the current tab alone. In-page links take the same
                // route through the policy handler.
                if BrowserEngine::is_external_scheme(&target) {
                    let web_view = tabs
                        .borrow()
                        .iter()
                        .find(|tab| tab.id == id)
                        .and_then(|tab| tab.web_view.clone());

                    if let Some(web_view) = web_view {
                        BrowserEngine::open_external(&web_view, &target);
                    }
                }

                return;
            }

            let (content, web_view, can_go_back, can_go_forward, restored_history, zoom) = {
                let mut tabs_ref = tabs.borrow_mut();

                let Some(tab) = tabs_ref.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };

                let from_internal = router::page_name(&tab.uri).is_some();

                if tab.uri != target {
                    tab.push_history(target.clone());
                }

                tab.uri = target.clone();

                tab.committed = false;

                tab.restore_scroll = None;

                tab.return_to_internal = from_internal && is_web_uri(&target);

                tab.content.set_visible_child_name("web");

                (
                    tab.content.clone(),
                    tab.web_view.clone(),
                    tab.can_go_back(),
                    tab.can_go_forward(),
                    tab.restored_history,
                    tab.zoom_level,
                )
            };

            let Some(web_view) = web_view else {
                return;
            };

            if active_id.get() == id {
                top_stack.set_visible_child(&content);

                *current_web_view.borrow_mut() = Some(web_view.clone());

                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.address.set_text(address_text_for(&target));

                    toolbar.set_loading(true);

                    let (back, forward) = combined_navigation_state(
                        can_go_back,
                        can_go_forward,
                        restored_history,
                        web_view.can_go_back(),
                        web_view.can_go_forward(),
                    );

                    toolbar.set_navigation_state(back, forward);
                }

                if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                    bookmark_bar.refresh();
                }
            }

            BrowserEngine::load(&web_view, &target);

            // Re-apply the tab's own zoom after handing over the new page: a
            // tab keeps its zoom across navigations, independent of others.
            web_view.set_zoom_level(zoom);

            begin_web_load(&tabs, id, &web_view, &target);
        })
    };

    let go_back: Rc<dyn Fn()> = {
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let current_web_view = current_web_view.clone();
        let reactivate_slot = reactivate_slot.clone();

        Rc::new(move || {
            let id = active_id.get();

            let reactivate = {
                let suspended = tabs
                    .borrow()
                    .iter()
                    .any(|tab| tab.id == id && tab.is_suspended);

                if suspended {
                    reactivate_slot.borrow().clone()
                } else {
                    None
                }
            };

            if let Some(reactivate) = reactivate {
                reactivate(id);
            }

            // For real web pages (e.g. Discord, an SPA using pushState),
            // WebKit's own back-stack is authoritative. A full load_uri here
            // would discard all JS state and force a heavy reload that can
            // OOM the web process — so prefer native navigation. The tab's
            // recorded history serves the first page opened from a native
            // internal page, and every page after reactivation recreated the
            // engine view.
            let (on_web_page, return_to_internal, restored_history) = tabs
                .borrow()
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| {
                    (
                        router::page_name(&tab.uri).is_none(),
                        tab.return_to_internal,
                        tab.restored_history,
                    )
                })
                .unwrap_or((false, false, false));

            if on_web_page
                && !restored_history
                && use_webkit_back(
                    on_web_page,
                    return_to_internal,
                    current_web_view
                        .borrow()
                        .as_ref()
                        .is_some_and(|view| view.can_go_back()),
                )
                && let Some(view) = current_web_view.borrow().as_ref()
            {
                view.go_back();

                return;
            }

            let target = {
                let mut tabs_ref = tabs.borrow_mut();

                let Some(tab) = tabs_ref.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };

                tab.go_back()
            };

            let Some(target) = target else {
                return;
            };

            if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                tab.uri = target.clone();

                tab.return_to_internal = false;

                tab.restore_scroll = None;

                // Any watchdog still armed for the load we are leaving must
                // not replace the hidden page after navigating through the
                // custom history.
                tab.nav_serial += 1;

                if router::page_name(&target).is_some() {
                    tab.title = router::page_title(&target);
                }
            }

            let tab_data = {
                let tabs_ref = tabs.borrow();

                tabs_ref.iter().find(|tab| tab.id == id).map(|tab| {
                    (
                        tab.content.clone(),
                        tab.web_view.clone(),
                        tab.can_go_back(),
                        tab.can_go_forward(),
                    )
                })
            };

            let Some((content, web_view, can_go_back, can_go_forward)) = tab_data else {
                return;
            };

            let Some(web_view) = web_view else {
                return;
            };

            if let Some(page) = router::page_name(&target) {
                content.set_visible_child_name(page);

                *current_web_view.borrow_mut() = None;

                web_view.stop_loading();

                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.address.set_text(address_text_for(&target));

                    toolbar.set_loading(false);

                    toolbar.set_navigation_state(can_go_back, can_go_forward);
                }

                if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                    tabbar.refresh(&tabs.borrow(), active_id.get());
                }

                if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                    bookmark_bar.refresh();
                }

                top_stack.set_visible_child(&content);
            } else {
                content.set_visible_child_name("web");

                *current_web_view.borrow_mut() = Some(web_view.clone());

                BrowserEngine::load(&web_view, &target);

                begin_web_load(&tabs, id, &web_view, &target);
            }
        })
    };

    let go_forward: Rc<dyn Fn()> = {
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let current_web_view = current_web_view.clone();
        let reactivate_slot = reactivate_slot.clone();

        Rc::new(move || {
            let id = active_id.get();

            let reactivate = {
                let suspended = tabs
                    .borrow()
                    .iter()
                    .any(|tab| tab.id == id && tab.is_suspended);

                if suspended {
                    reactivate_slot.borrow().clone()
                } else {
                    None
                }
            };

            if let Some(reactivate) = reactivate {
                reactivate(id);
            }

            let (on_web_page, restored_history) = tabs
                .borrow()
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| (router::page_name(&tab.uri).is_none(), tab.restored_history))
                .unwrap_or((false, false));

            if on_web_page
                && !restored_history
                && let Some(view) = current_web_view.borrow().as_ref()
                && view.can_go_forward()
            {
                view.go_forward();

                return;
            }

            let target = {
                let mut tabs_ref = tabs.borrow_mut();

                let Some(tab) = tabs_ref.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };

                tab.go_forward()
            };

            let Some(target) = target else {
                return;
            };

            if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                tab.uri = target.clone();

                tab.committed = false;

                tab.restore_scroll = None;

                tab.return_to_internal = !on_web_page && is_web_uri(&target);

                // Any watchdog still armed for the load we are leaving must
                // not replace the hidden page after navigating through the
                // custom history.
                tab.nav_serial += 1;

                if router::page_name(&target).is_some() {
                    tab.title = router::page_title(&target);
                }
            }

            let tab_data = {
                let tabs_ref = tabs.borrow();

                tabs_ref.iter().find(|tab| tab.id == id).map(|tab| {
                    (
                        tab.content.clone(),
                        tab.web_view.clone(),
                        tab.can_go_back(),
                        tab.can_go_forward(),
                    )
                })
            };

            let Some((content, web_view, can_go_back, can_go_forward)) = tab_data else {
                return;
            };

            let Some(web_view) = web_view else {
                return;
            };

            if let Some(page) = router::page_name(&target) {
                content.set_visible_child_name(page);

                *current_web_view.borrow_mut() = None;

                web_view.stop_loading();

                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.address.set_text(address_text_for(&target));

                    toolbar.set_loading(false);

                    toolbar.set_navigation_state(can_go_back, can_go_forward);
                }

                if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                    tabbar.refresh(&tabs.borrow(), active_id.get());
                }

                if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                    bookmark_bar.refresh();
                }

                top_stack.set_visible_child(&content);
            } else {
                content.set_visible_child_name("web");

                *current_web_view.borrow_mut() = Some(web_view.clone());

                BrowserEngine::load(&web_view, &target);

                begin_web_load(&tabs, id, &web_view, &target);
            }
        })
    };

    // Servo has no popup creation path yet, so its `wire_view` keeps the old
    // URL callback. Linux uses `open_popup` below instead.
    #[cfg(not(target_os = "linux"))]
    let open_in_new_tab: Rc<dyn Fn(String)> = {
        // Weak: new_tab owns this closure, and the slot owns new_tab.
        let new_tab_slot = Rc::downgrade(&new_tab_slot);

        Rc::new(move |url: String| {
            let new_tab_slot = new_tab_slot.clone();

            gtk::glib::idle_add_local_once(move || {
                if let Some(slot) = new_tab_slot.upgrade()
                    && let Some(new_tab) = slot.borrow().clone()
                {
                    new_tab(Some(&url));
                }
            });
        })
    };

    // Adopts a WebKit-created related view as a tab synchronously from the
    // create signal. The callback itself must not load the URL: WebKit
    // continues the original navigation (GET, POST body, headers) in the
    // related view it receives back.
    #[cfg(target_os = "linux")]
    let open_popup: OpenPopup = {
        // Weak: the slot owns the adopter, which owns make_view; a strong
        // edge here would keep every closed window alive.
        let related_tab_slot = Rc::downgrade(&related_tab_slot);

        Rc::new(move |opener: &View, uri: Option<String>| {
            let slot = related_tab_slot.upgrade()?;
            let adopter = slot.borrow().clone()?;
            adopter(opener, uri)
        })
    };

    // Forwards web notifications (Discord mentions, …) to the desktop.
    // Private windows stay silent: title and body would linger in the
    // desktop notification history.
    let show_notification: Rc<dyn Fn(String, String)> = {
        let app = app.clone();

        Rc::new(move |title: String, body: String| {
            if private_mode {
                return;
            }

            let id = NEXT_WEB_NOTIFICATION.fetch_add(1, Ordering::Relaxed);

            let notification = gio::Notification::new(&title);

            if !body.trim().is_empty() {
                notification.set_body(Some(&body));
            }

            app.send_notification(Some(&format!("axys-web-{id}")), &notification);
        })
    };

    // Captured by `new_tab` below: using `window` directly there would move
    // the only strong handle into that closure.
    let window_weak = window.downgrade();

    // Creates and wires one tab's engine view. Shared by `new_tab` and by
    // reactivating a suspended tab: both need the same page configuration,
    // input hooks and signal handlers bound to that tab's id.
    let make_view: Rc<dyn Fn(usize, Option<View>) -> View> = {
        let state = state.clone();
        let gesture_handle_slot = gesture_handle_slot.clone();
        let engine_session = engine_session.clone();
        #[cfg(not(target_os = "linux"))]
        let open_in_new_tab = open_in_new_tab.clone();
        #[cfg(target_os = "linux")]
        let open_popup = open_popup.clone();
        #[cfg(target_os = "linux")]
        let close_tab = Rc::downgrade(&close_tab);
        let show_notification = show_notification.clone();
        let clipboard_reads = clipboard_reads.clone();
        #[cfg(target_os = "linux")]
        let window_permissions = window_permissions.clone();
        let window_weak = window_weak.clone();
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let current_web_view = current_web_view.clone();
        let toolbar_slot = Rc::downgrade(&toolbar_slot);
        let tabbar_slot = Rc::downgrade(&tabbar_slot);
        let window_history = window_history.clone();

        Rc::new(move |id: usize, prebuilt: Option<View>| -> View {
            let (developer_tools, hardware_acceleration, default_zoom) = {
                let settings = state.settings.borrow();

                (
                    settings.developer_tools && !private_mode,
                    settings.hardware_acceleration,
                    settings.default_zoom,
                )
            };

            // The page is built by the session, not by the window: this is the
            // seam's creation point, and the only place the interface used to
            // assemble an engine view itself. A related view was already built
            // by the session and is only wired here.
            let web_view = match prebuilt {
                Some(view) => view,
                None => engine_session.view(&ViewConfig {
                    developer_tools,
                    hardware_acceleration,
                }),
            };

            // New web pages start at the configured default zoom (100% by
            // default). Reactivation overrides this with the tab's saved zoom.
            web_view.set_zoom_level(default_zoom);

            web_view.set_hexpand(true);
            web_view.set_vexpand(true);
            web_view.set_halign(gtk::Align::Fill);
            web_view.set_valign(gtk::Align::Fill);

            // Ctrl+wheel is the zoom gesture users expect from Chromium.
            // Capture it before WebKit scrolls the page, but leave an
            // ordinary wheel untouched. High-resolution wheels emit many
            // fractional deltas, so accumulate one full notch before
            // changing the level; otherwise a single gesture would race
            // straight to the clamp.
            {
                let weak = web_view.downgrade();
                let accumulated = Cell::new(0.0_f64);
                let wheel_tabs = tabs.clone();
                let wheel_toolbar = toolbar_slot.clone();
                let wheel_active_id = active_id.clone();
                let zoom_wheel =
                    gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);

                zoom_wheel.set_propagation_phase(gtk::PropagationPhase::Capture);

                zoom_wheel.connect_scroll(move |controller, _dx, dy| {
                    let Some(view) = weak.upgrade() else {
                        return Propagation::Proceed;
                    };

                    if !controller
                        .current_event_state()
                        .contains(gdk::ModifierType::CONTROL_MASK)
                    {
                        return Propagation::Proceed;
                    }

                    if !zoom_wheel_target(
                        wheel_active_id.get() == id,
                        view.is_mapped(),
                        view.uri().as_deref(),
                    ) {
                        return Propagation::Proceed;
                    }

                    if dy == 0.0 {
                        return Propagation::Stop;
                    }

                    let pending = accumulated.get();
                    let total = if pending != 0.0 && pending.signum() != dy.signum() {
                        dy
                    } else {
                        pending + dy
                    };

                    if total.abs() < 1.0 {
                        accumulated.set(total);

                        return Propagation::Stop;
                    }

                    accumulated.set(0.0);

                    let delta = if total < 0.0 { 0.1 } else { -0.1 };
                    let level = adjusted_zoom_level(view.zoom_level(), delta);

                    view.set_zoom_level(level);

                    // Read the level back from the engine so the stored tab
                    // zoom matches what is actually applied (Servo stores an
                    // f32, WebKit may round).
                    let level = view.zoom_level();

                    if let Some(tab) = wheel_tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                        tab.zoom_level = level;
                    }

                    if let Some(slot) = wheel_toolbar.upgrade()
                        && let Some(toolbar) = slot.borrow().as_ref()
                    {
                        toolbar.refresh_zoom();
                    }

                    Propagation::Stop
                });

                web_view.add_controller(zoom_wheel);
            }

            #[cfg(target_os = "linux")]
            let permissions = window_permissions.clone();

            let on_authenticate: crate::browser::engine::AuthenticateHandler = {
                let tabs = tabs.clone();

                Rc::new(move |view, prompt| {
                    if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                        tab.pending_dialog = tab.pending_dialog.saturating_add(1);
                    }

                    let tabs = tabs.clone();

                    crate::ui::auth::prompt_with_done(
                        view,
                        prompt,
                        Rc::new(move || {
                            if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id)
                            {
                                tab.pending_dialog = tab.pending_dialog.saturating_sub(1);
                            }
                        }),
                    );
                })
            };

            #[cfg(target_os = "linux")]
            let close_page: Rc<dyn Fn()> = {
                let close_tab = close_tab.clone();

                Rc::new(move || {
                    if let Some(close_tab) = close_tab.upgrade() {
                        close_tab(id);
                    }
                })
            };

            #[cfg(target_os = "linux")]
            BrowserEngine::wire_view(
                &web_view,
                open_popup.clone(),
                close_page,
                show_notification.clone(),
                on_authenticate,
                permissions,
                clipboard_reads.clone(),
            );

            // Servo has no permission store to hand over: it denies every
            // request itself, so the seam takes one argument less there.
            #[cfg(not(target_os = "linux"))]
            BrowserEngine::wire_view(
                &web_view,
                open_in_new_tab.clone(),
                show_notification.clone(),
                on_authenticate,
                clipboard_reads.clone(),
            );

            // WebKit's default menu already contains the usual navigation,
            // link/image and "Inspect Element" entries (the latter when
            // developer extras are enabled). Append the Chromium-style
            // "View page source" entry instead of replacing that menu.
            {
                let state_for_menu = state.clone();
                let web_view_weak = web_view.downgrade();
                let gesture_handle_slot = gesture_handle_slot.clone();
                let attached_popover =
                    Rc::new(RefCell::new(None::<gtk::glib::WeakRef<gtk::Popover>>));

                web_view.on_context_menu(move || {
                    if state_for_menu.settings.borrow().enable_mouse_gestures {
                        attach_popover_gesture(
                            web_view_weak.clone(),
                            gesture_handle_slot.clone(),
                            attached_popover.clone(),
                            5,
                        );
                    }

                    vec![
                        MenuItem::Separator,
                        MenuItem::Action {
                            label: rust_i18n::t!("tools.view_source").to_string(),
                            action: "win.view-source".to_string(),
                        },
                    ]
                });
            }

            if private_mode {
                web_view.set_developer_extras(false);
            }

            {
                let tabs = tabs.clone();
                let active_id = active_id.clone();
                let toolbar_slot = toolbar_slot.clone();

                web_view.on_uri_changed(move |uri| {
                    let Some(uri) = uri.map(str::to_string) else {
                        return;
                    };

                    // A freshly created view reports an empty document before
                    // the requested URL commits; never let it replace the
                    // tab's real URL.
                    if uri.is_empty() {
                        return;
                    }

                    let showing_web = {
                        let mut tabs = tabs.borrow_mut();

                        let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) else {
                            return;
                        };

                        let showing_web =
                            tab.content.visible_child_name().as_deref() == Some("web");

                        if showing_web && !(uri == "about:blank" && is_web_uri(&tab.uri)) {
                            tab.uri = uri.clone();
                            tab.sync_history(&uri);
                        }

                        showing_web
                    };

                    if !showing_web {
                        return;
                    }

                    // Neither the tab bar (titles only) nor the bookmark bar
                    // (bookmark list) depend on the URI â€” just update the
                    // address and the bookmark star.
                    if active_id.get() == id
                        && let Some(slot) = toolbar_slot.upgrade()
                        && let Some(toolbar) = slot.borrow().as_ref()
                    {
                        toolbar.address.set_text(address_text_for(&uri));
                        toolbar.refresh_bookmark();
                    }
                });
            }

            {
                let window_weak = window_weak.clone();
                let tabs = tabs.clone();
                let active_id = active_id.clone();
                let tabbar_slot = tabbar_slot.clone();

                let self_view = web_view.downgrade();

                web_view.on_title_changed(move |page_title| {
                    // Collapse whitespace: page titles can contain newlines
                    // or control runs that would blow up the tab button.
                    let title = page_title
                        .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
                        .filter(|title| !title.trim().is_empty())
                        .unwrap_or_else(|| {
                            if private_mode {
                                rust_i18n::t!("privacy.title").to_string()
                            } else {
                                self_view
                                    .upgrade()
                                    .and_then(|view| view.uri())
                                    .and_then(|uri| crate::browser::address::title_from_uri(&uri))
                                    .unwrap_or_else(|| rust_i18n::t!("app.new_tab").to_string())
                            }
                        });

                    if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                        if tab.content.visible_child_name().as_deref() != Some("web") {
                            return;
                        }

                        tab.title = title.clone();
                    }

                    if let Some(slot) = tabbar_slot.upgrade()
                        && let Some(tabbar) = slot.borrow().as_ref()
                    {
                        tabbar.refresh(&tabs.borrow(), active_id.get());
                    }

                    if active_id.get() == id
                        && let Some(window) = window_weak.upgrade()
                    {
                        window.set_title(Some(&window_title_for(&title, private_mode)));
                    }
                });
            }

            {
                let active_id = active_id.clone();
                let toolbar_slot = toolbar_slot.clone();
                let current_web_view = current_web_view.clone();

                let self_view = web_view.downgrade();

                web_view.on_loading_changed(move |loading| {
                    if active_id.get() != id
                        || current_web_view
                            .borrow()
                            .as_ref()
                            .is_some_and(|current| Some(current) != self_view.upgrade().as_ref())
                    {
                        return;
                    }

                    if let Some(slot) = toolbar_slot.upgrade()
                        && let Some(toolbar) = slot.borrow().as_ref()
                    {
                        toolbar.set_loading(loading);
                    }
                });
            }

            {
                let tabs = tabs.clone();

                web_view.on_load(move |state| {
                    if state == LoadState::Started
                        && let Ok(mut tabs) = tabs.try_borrow_mut()
                        && let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id)
                        && tab.return_to_internal
                        && tab.committed
                    {
                        // The first page has finished; any later load is an
                        // in-site navigation and must use WebKit's history.
                        tab.return_to_internal = false;
                    }

                    if state == LoadState::Committed
                        && let Ok(mut tabs) = tabs.try_borrow_mut()
                        && let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id)
                    {
                        tab.committed = true;
                    }
                });
            }

            {
                // WebKit can send `finished` before the document title is
                // published, leaving the visit saved under its URL. Fill the
                // real title in as soon as it arrives.
                let window_history = window_history.clone();

                let self_view = web_view.downgrade();

                web_view.on_title_changed(move |title| {
                    let Some(view) = self_view.upgrade() else {
                        return;
                    };

                    let Some(uri) = view.uri() else {
                        return;
                    };

                    let Some(title) = title else {
                        return;
                    };

                    if uri.starts_with("http://") || uri.starts_with("https://") {
                        window_history.retitle(&uri, title);
                    }
                });
            }

            {
                let active_id = active_id.clone();
                let toolbar_slot = toolbar_slot.clone();
                let window_history = window_history.clone();
                let current_web_view = current_web_view.clone();
                let tabs = tabs.clone();
                let tabbar_slot = tabbar_slot.clone();

                let self_view = web_view.downgrade();

                web_view.on_load(move |state| {
                    let Some(view) = self_view.upgrade() else {
                        return;
                    };

                    // Reactivation: the recreated view starts at the top, so
                    // re-apply the scroll offset captured at suspension once
                    // the restored page has finished loading.
                    if state == LoadState::Finished {
                        // Only consume the saved offset on the restored page's
                        // own load: a fresh view can report its blank document
                        // finishing first, and that must not eat the offset.
                        let restore = tabs
                            .borrow_mut()
                            .iter_mut()
                            .find(|tab| tab.id == id && view.uri().as_ref() == Some(&tab.uri))
                            .and_then(|tab| tab.restore_scroll.take());

                        if let Some((x, y)) = restore {
                            view.scroll_to(x, y);
                        }
                    }

                    // A page without a `<title>` never fires a title change,
                    // so the tab kept its "New tab" placeholder: name it
                    // after the address once the load is over.
                    if state == LoadState::Finished
                        && !private_mode
                        && view.title().is_none_or(|title| title.trim().is_empty())
                        && let Some(title) = view
                            .uri()
                            .and_then(|uri| crate::browser::address::title_from_uri(&uri))
                    {
                        let mut changed = false;

                        if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id)
                            && tab.content.visible_child_name().as_deref() == Some("web")
                        {
                            tab.title = title;
                            changed = true;
                        }

                        if changed
                            && let Some(slot) = tabbar_slot.upgrade()
                            && let Some(tabbar) = slot.borrow().as_ref()
                        {
                            tabbar.refresh(&tabs.borrow(), active_id.get());
                        }
                    }

                    // History is per-window, not per-visible-tab: a page
                    // finishing in the background must still be recorded.
                    // Private windows use an ephemeral manager, so this
                    // stays in memory only.
                    if state == LoadState::Finished
                        && let Some(uri) = view.uri()
                        && (uri.starts_with("http://") || uri.starts_with("https://"))
                        && !BrowserEngine::take_error_page(&view, &uri)
                        && !BrowserEngine::take_source_view(&view)
                    {
                        let title = view
                            .title()
                            .map(|title| title.to_string())
                            .filter(|title| !title.trim().is_empty())
                            .unwrap_or_else(|| uri.clone());

                        window_history.add_visit(title, uri);
                    }

                    if active_id.get() != id
                        || current_web_view
                            .borrow()
                            .as_ref()
                            .is_some_and(|current| Some(current) != self_view.upgrade().as_ref())
                    {
                        return;
                    }

                    if let Some(slot) = toolbar_slot.upgrade()
                        && let Some(toolbar) = slot.borrow().as_ref()
                    {
                        toolbar.set_loading(view.is_loading());

                        let (tab_back, tab_forward, restored_history) = tabs
                            .borrow()
                            .iter()
                            .find(|tab| tab.id == id)
                            .map(|tab| {
                                (
                                    tab.can_go_back(),
                                    tab.can_go_forward(),
                                    tab.restored_history,
                                )
                            })
                            .unwrap_or((false, false, false));
                        let (back, forward) = combined_navigation_state(
                            tab_back,
                            tab_forward,
                            restored_history,
                            view.can_go_back(),
                            view.can_go_forward(),
                        );

                        match state {
                            #[cfg(target_os = "linux")]
                            LoadState::Started | LoadState::Committed | LoadState::Redirected => {
                                toolbar.set_navigation_state(back, forward);
                            }

                            // The backend that reports no redirect stage names
                            // the two it does report.
                            #[cfg(not(target_os = "linux"))]
                            LoadState::Started | LoadState::Committed => {
                                toolbar.set_navigation_state(back, forward);
                            }

                            LoadState::Finished => {
                                toolbar.set_navigation_state(back, forward);

                                toolbar.refresh_bookmark();
                            }
                        }
                    }
                });
            }

            web_view
        })
    };

    // Recreates a suspended tab's engine view and puts it back in the tab's
    // stack (the same wiring as a new tab, bound to the same tab id).
    let reactivate_tab: Rc<dyn Fn(usize)> = {
        let tabs = tabs.clone();
        let top_stack = top_stack.clone();
        let active_id = active_id.clone();
        let current_web_view = current_web_view.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let page_builders = page_builders.clone();
        let make_view = make_view.clone();

        Rc::new(move |id: usize| {
            let (content, uri, was_suspended, zoom, can_go_back, can_go_forward) = {
                let tabs_ref = tabs.borrow();

                let Some(tab) = tabs_ref.iter().find(|tab| tab.id == id) else {
                    return;
                };

                (
                    tab.content.clone(),
                    tab.uri.clone(),
                    tab.is_suspended,
                    tab.zoom_level,
                    tab.can_go_back(),
                    tab.can_go_forward(),
                )
            };

            if !was_suspended {
                return;
            }

            if let Some(placeholder) = content.child_by_name("suspended") {
                content.remove(&placeholder);
            }

            let view = make_view(id, None);

            content.add_named(view.widget(), Some("web"));

            if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                tab.mark_reactivated(view.clone());
                tab.committed = false;
            }

            let internal_page = router::page_name(&uri);

            if let Some(page) = internal_page {
                if content.child_by_name(page).is_none() {
                    let builder = page_builders.borrow().get(&id).cloned();

                    if let Some(builder) = builder
                        && let Some(widget) = builder(&uri)
                    {
                        content.add_named(&widget, Some(page));
                    }
                }

                content.set_visible_child_name(page);
            } else {
                content.set_visible_child_name("web");
            }

            let active = active_id.get() == id;

            if active {
                top_stack.set_visible_child(&content);

                if internal_page.is_none() {
                    *current_web_view.borrow_mut() = Some(view.clone());
                } else {
                    *current_web_view.borrow_mut() = None;
                }

                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.address.set_text(address_text_for(&uri));
                    toolbar.set_loading(false);
                    toolbar.set_navigation_state(can_go_back, can_go_forward);
                    toolbar.refresh_bookmark();
                    toolbar.refresh_zoom();
                }

                if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                    bookmark_bar.refresh();
                }
            }

            if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                tabbar.refresh(&tabs.borrow(), active_id.get());
            }

            if internal_page.is_none() {
                BrowserEngine::load(&view, &uri);

                // Apply the tab's saved zoom once on the recreated view, after
                // the load is handed over. An absolute level is set, never a
                // relative factor, so reactivating cannot compound the zoom.
                view.set_zoom_level(zoom);

                begin_web_load(&tabs, id, &view, &uri);
            }
        })
    };

    *reactivate_slot.borrow_mut() = Some(reactivate_tab.clone());

    // Drops an inactive tab's view, removes its widget from the stack and
    // shows the themed placeholder. The active tab is never suspended.
    let suspend_tab: Rc<dyn Fn(usize)> = {
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let tabbar_slot = tabbar_slot.clone();
        let findbar_slot = findbar_slot.clone();
        let reactivate_slot = Rc::downgrade(&reactivate_slot);

        Rc::new(move |id: usize| {
            let (content, view, view_serial) = {
                let mut tabs_ref = tabs.borrow_mut();

                let Some(tab) = tabs_ref.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };

                if tab.is_suspended || tab.id == active_id.get() {
                    return;
                }

                let view = tab.mark_suspended();

                if view.is_some() {
                    tab.scroll_ready = false;
                }

                if let Some(view) = &view {
                    tab.zoom_level = view.zoom_level();

                    if router::page_name(&tab.uri).is_none()
                        && let Some(uri) = view.uri()
                        && is_web_uri(&uri)
                    {
                        tab.uri = uri.clone();
                        tab.sync_history(&uri);
                    }
                }

                (tab.content.clone(), view, tab.view_serial)
            };

            if let Some(view) = view {
                if let Some(widget) = content.child_by_name("web") {
                    content.remove(&widget);
                }

                // Read the scroll offset before tearing the view down. The
                // read is asynchronous, so teardown happens in its callback
                // (with a timeout fallback so suspension always completes).
                let tabs_weak = Rc::downgrade(&tabs);
                let findbar_slot = findbar_slot.clone();
                let finished = Rc::new(Cell::new(false));
                let view_for_finish = view.clone();

                let finish: Rc<dyn Fn(f64, f64)> = Rc::new(move |x: f64, y: f64| {
                    if finished.replace(true) {
                        return;
                    }

                    if let Some(tabs) = tabs_weak.upgrade()
                        && let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id)
                        && crate::browser::tabs::scroll_capture_applies(
                            view_serial,
                            tab.view_serial,
                            tab.is_suspended,
                            tab.web_view.is_some(),
                        )
                    {
                        tab.scroll_x = x;
                        tab.scroll_y = y;
                    }

                    // Tear down on the next main-loop turn: Servo holds its
                    // JavaScript-evaluator borrow while it invokes this
                    // callback, so calling back into the engine here would
                    // re-enter it.
                    let view_for_finish = view_for_finish.clone();
                    let findbar_slot = findbar_slot.clone();
                    let tabs_weak = tabs_weak.clone();

                    gtk::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(0),
                        move || {
                            view_for_finish.stop_loading();
                            view_for_finish.close();

                            // Drop find hooks so the suspended view can be freed.
                            if let Some(findbar) = findbar_slot.borrow().as_ref() {
                                findbar.forget_hook(&view_for_finish);
                            }

                            if let Some(tabs) = tabs_weak.upgrade()
                                && let Some(tab) =
                                    tabs.borrow_mut().iter_mut().find(|tab| tab.id == id)
                                && crate::browser::tabs::scroll_capture_applies(
                                    view_serial,
                                    tab.view_serial,
                                    tab.is_suspended,
                                    tab.web_view.is_some(),
                                )
                            {
                                tab.scroll_ready = true;
                            }
                        },
                    );
                });

                let on_scroll = finish.clone();

                view.scroll_position(move |x, y| on_scroll(x, y));

                let fallback = finish.clone();

                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(750),
                    move || fallback(0.0, 0.0),
                );
            }

            let reactivate_slot = reactivate_slot.clone();
            let placeholder = suspended_placeholder(
                &rust_i18n::t!("tab.suspended"),
                Rc::new(move || {
                    if let Some(slot) = reactivate_slot.upgrade()
                        && let Some(reactivate) = slot.borrow().clone()
                    {
                        reactivate(id);
                    }
                }),
            );

            content.add_named(&placeholder, Some("suspended"));
            content.set_visible_child_name("suspended");

            if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                tabbar.refresh(&tabs.borrow(), active_id.get());
            }
        })
    };

    *suspend_slot.borrow_mut() = Some(suspend_tab.clone());

    // "Free memory now": suspends every inactive tab that can be suspended.
    let free_memory: Rc<dyn Fn()> = {
        let tabs = Rc::downgrade(&tabs);
        let active_id = active_id.clone();
        let suspend_tab = suspend_tab.clone();

        Rc::new(move || {
            let Some(tabs) = tabs.upgrade() else {
                return;
            };

            let active = active_id.get();
            let dialog_open = crate::browser::dialogs::any_open();
            let ids: Vec<usize> = {
                let tabs_ref = tabs.borrow();

                tabs_ref
                    .iter()
                    .filter(|tab| tab_suspend_eligible(tab, active, dialog_open))
                    .map(|tab| tab.id)
                    .collect()
            };

            for id in ids {
                suspend_tab(id);
            }
        })
    };

    *free_memory_slot.borrow_mut() = Some(free_memory.clone());

    // Core tab creation shared by normal new tabs and popup/adopted related
    // views. `prebuilt` is an already-constructed related view; `load_uri` is
    // false then because WebKit itself continues the original navigation
    // (including a POST body) in that view.
    let open_tab: OpenTab = {
        let tabs = tabs.clone();
        let next_id = next_id.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let current_web_view = current_web_view.clone();
        let make_view = make_view.clone();

        let tabbar_slot = Rc::downgrade(&tabbar_slot);
        let toolbar_slot = Rc::downgrade(&toolbar_slot);
        let bookmark_bar_slot = Rc::downgrade(&bookmark_bar_slot);

        // Weak: pages keep these callbacks alive, and they reach `top_stack`
        // /the window, so strong captures here would leak every closed
        // window's WebViews.
        let navigate_tab = Rc::downgrade(&navigate_tab);
        let state = state.clone();
        let downloads = downloads.clone();
        let close_tab = Rc::downgrade(&close_tab);
        let window_history = window_history.clone();
        let window_clear = window_clear.clone();
        let tab_rows = tab_rows.clone();
        let on_tool = on_tool.clone();
        let show_picker = show_picker.clone();
        let page_builders = page_builders.clone();
        #[cfg(target_os = "linux")]
        let window_permissions = window_permissions.clone();
        let on_private = open_private_toggle.clone();
        let suspend_tab = Rc::downgrade(&suspend_tab);
        let free_memory = Rc::downgrade(&free_memory);
        let tabs_weak = Rc::downgrade(&tabs);
        let active_id_weak = Rc::downgrade(&active_id);

        Rc::new(
            move |starting_uri: Option<&str>,
                  prebuilt: Option<View>,
                  load_starting_uri: bool|
                  -> (usize, View) {
                let id = next_id.get();

                next_id.set(id + 1);

                let content = Stack::new();

                content.set_hexpand(true);
                content.set_vexpand(true);
                content.set_halign(gtk::Align::Fill);
                content.set_valign(gtk::Align::Fill);
                content.set_transition_type(StackTransitionType::None);

                let web_view = make_view(id, prebuilt);

                content.add_named(web_view.widget(), Some("web"));

                // Wrapped once: pages store these, so they must not hold
                // `navigate_tab` (-> `top_stack`) or `close_tab` strongly.
                let local_navigate_tab: Rc<dyn Fn(usize, String)> = {
                    let navigate_tab = navigate_tab.clone();

                    Rc::new(move |id, input| {
                        if let Some(navigate_tab) = navigate_tab.upgrade() {
                            navigate_tab(id, input);
                        }
                    })
                };

                let local_close_tab: Rc<dyn Fn(usize)> = {
                    let close_tab = close_tab.clone();

                    Rc::new(move |id| {
                        if let Some(close_tab) = close_tab.upgrade() {
                            close_tab(id);
                        }
                    })
                };

                let local_search = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move |input: String| {
                        navigate_tab(id, input);
                    })
                };

                let local_about = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://about".to_string());
                    })
                };

                let local_downloads = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://downloads".to_string());
                    })
                };

                let local_history = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://history".to_string());
                    })
                };

                let local_clear_browsing_data = window_clear.clone();

                let build_page: PageBuilder = {
                    let local_search = local_search.clone();
                    let local_about = local_about.clone();
                    let local_downloads = local_downloads.clone();
                    let local_history = local_history.clone();
                    let local_clear_browsing_data = local_clear_browsing_data.clone();
                    let local_close_tab = local_close_tab.clone();
                    let window_history = window_history.clone();
                    let tab_rows = tab_rows.clone();
                    let on_tool = on_tool.clone();
                    let show_picker = show_picker.clone();
                    #[cfg(target_os = "linux")]
                    let window_permissions = window_permissions.clone();
                    let state = state.clone();
                    let downloads = downloads.clone();
                    let on_private = on_private.clone();
                    let suspend_tab = suspend_tab.clone();
                    let free_memory = free_memory.clone();
                    let tabs_weak = tabs_weak.clone();
                    let active_id_weak = active_id_weak.clone();

                    Rc::new(move |uri: &str| {
                        let local_suspend_tab: Rc<dyn Fn(usize)> = {
                            let suspend_tab = suspend_tab.clone();
                            let tabs_weak = tabs_weak.clone();
                            let active_id_weak = active_id_weak.clone();

                            Rc::new(move |id| {
                                let Some(tabs) = tabs_weak.upgrade() else {
                                    return;
                                };
                                let Some(active_id) = active_id_weak.upgrade() else {
                                    return;
                                };
                                let eligible = {
                                    let tabs_ref = tabs.borrow();

                                    tabs_ref.iter().find(|tab| tab.id == id).is_some_and(|tab| {
                                        tab_suspend_eligible(
                                            tab,
                                            active_id.get(),
                                            crate::browser::dialogs::any_open(),
                                        )
                                    })
                                };

                                if !eligible {
                                    return;
                                }

                                if let Some(suspend) = suspend_tab.upgrade() {
                                    suspend(id);
                                }
                            })
                        };
                        let local_free_memory: Rc<dyn Fn()> = {
                            let free_memory = free_memory.clone();

                            Rc::new(move || {
                                if let Some(free_memory) = free_memory.upgrade() {
                                    free_memory();
                                }
                            })
                        };

                        router::route(
                            uri,
                            PageCallbacks {
                                on_search: local_search.clone(),
                                on_private: on_private.clone(),
                                on_about: local_about.clone(),
                                on_downloads: local_downloads.clone(),
                                on_history: local_history.clone(),
                                on_clear_browsing_data: local_clear_browsing_data.clone(),
                                history: window_history.clone(),
                                #[cfg(target_os = "linux")]
                                permissions: window_permissions.clone(),
                                tab_rows: tab_rows.clone(),
                                on_close_tab: local_close_tab.clone(),
                                on_suspend_tab: local_suspend_tab.clone(),
                                on_free_memory: local_free_memory.clone(),
                                on_tool: on_tool.clone(),
                                show_picker: show_picker.clone(),
                            },
                            state.clone(),
                            downloads.clone(),
                        )
                    })
                };

                page_builders.borrow_mut().insert(id, build_page.clone());

                // Private windows open a normal new tab too; private mode is
                // indicated by the window title and menu, not a landing page.
                let first_uri = starting_uri
                    .map(|uri| uri.to_string())
                    .unwrap_or_else(|| "axys://newtab".to_string());

                // A non-internal starting URI (popup, `window.open`, reopened
                // tab) must actually load in the web child; otherwise the tab
                // would sit on the blank New Tab page and never navigate.
                let internal_page = router::page_name(&first_uri);

                let first_page = internal_page.unwrap_or("web");

                // Only the initial internal page is built now; the rest are
                // constructed lazily by `navigate_tab` on first visit.
                if let Some(page) = internal_page
                    && let Some(widget) = build_page(&first_uri)
                {
                    content.add_named(&widget, Some(page));
                }

                content.set_visible_child_name(first_page);

                let tab_name = format!("tab-{id}");

                top_stack.add_named(&content, Some(&tab_name));

                let mut tab = Tab::new(id, content.clone(), web_view.clone());

                tab.uri = first_uri.clone();

                tab.title = router::page_title(&first_uri);

                // The tab's own zoom starts at the configured default (100% on a
                // fresh profile), read back from the engine so it is exact.
                tab.zoom_level = web_view.zoom_level();

                tab.history = vec![first_uri.clone()];

                tab.history_index = 0;

                tabs.borrow_mut().push(tab);

                active_id.set(id);

                top_stack.set_visible_child(&content);

                if internal_page.is_none() {
                    *current_web_view.borrow_mut() = Some(web_view.clone());

                    if load_starting_uri {
                        BrowserEngine::load(&web_view, &first_uri);
                    }

                    begin_web_load(&tabs, id, &web_view, &first_uri);
                } else {
                    *current_web_view.borrow_mut() = None;
                }

                if let Some(slot) = toolbar_slot.upgrade()
                    && let Some(toolbar) = slot.borrow().as_ref()
                {
                    toolbar.address.set_text(address_text_for(&first_uri));

                    toolbar.set_loading(false);

                    toolbar.set_navigation_state(false, false);
                }

                if let Some(slot) = bookmark_bar_slot.upgrade()
                    && let Some(bookmark_bar) = slot.borrow().as_ref()
                {
                    bookmark_bar.refresh();
                }

                if let Some(slot) = tabbar_slot.upgrade()
                    && let Some(tabbar) = slot.borrow().as_ref()
                {
                    tabbar.refresh(&tabs.borrow(), id);
                }

                (id, web_view)
            },
        )
    };

    let new_tab: NewTabCallback = {
        let open_tab = open_tab.clone();

        Rc::new(move |starting_uri: Option<&str>| open_tab(starting_uri, None, true).0)
    };

    *new_tab_slot.borrow_mut() = Some(new_tab.clone());

    // Adopter registered for WebKit's create signal: builds the related view
    // from the originating view, wires it as a real tab and returns it
    // synchronously. It never loads the target URI itself, so the engine keeps
    // the original request method, body and headers.
    #[cfg(target_os = "linux")]
    {
        let open_tab = open_tab.clone();
        let engine_session = engine_session.clone();
        let state = state.clone();

        let adopter: RelatedTabCallback = Rc::new(move |opener: &View, uri: Option<String>| {
            let (developer_tools, hardware_acceleration) = {
                let settings = state.settings.borrow();

                (
                    settings.developer_tools && !private_mode,
                    settings.hardware_acceleration,
                )
            };

            let related = engine_session.related_view(
                opener,
                &ViewConfig {
                    developer_tools,
                    hardware_acceleration,
                },
            );
            let first_uri = uri.unwrap_or_else(|| "about:blank".to_string());
            let (_, view) = open_tab(Some(&first_uri), Some(related), false);

            Some(view)
        });

        *related_tab_slot.borrow_mut() = Some(adopter);
    }

    // Page-scoped tool callbacks (`win.view-source`, `win.zoom-*`) and the
    // system "open downloads folder" action.
    let view_source: Rc<dyn Fn()> = {
        let target_view = target_view.clone();
        let new_tab = new_tab.clone();
        let tabs = tabs.clone();
        let toolbar_slot = Rc::downgrade(&toolbar_slot);
        let active_id = active_id.clone();
        let current_web_view = current_web_view.clone();

        Rc::new(move || {
            let Some(view) = target_view() else {
                return;
            };

            let base = view.uri().map(|uri| uri.to_string());

            let new_tab = new_tab.clone();
            let tabs = tabs.clone();
            let toolbar_slot = toolbar_slot.clone();
            let active_id = active_id.clone();
            let base_for_load = base.clone();
            let current_web_view = current_web_view.clone();

            // Show the raw bytes the server sent, not the live DOM: the
            // serialized DOM drops the doctype and rewrites attributes.
            let show: Rc<dyn Fn(String)> = Rc::new(move |source: String| {
                let document = crate::internal::pages::tools::source_document(&source);

                let id = new_tab(None);

                let tab_data = tabs
                    .borrow()
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| (tab.content.clone(), tab.web_view.clone()));

                if let Some((content, Some(web_view))) = tab_data {
                    // new_tab(None) lands on the New Tab child; switch
                    // to the web child or the source document would be
                    // loaded invisibly.
                    content.set_visible_child_name("web");

                    if active_id.get() == id {
                        *current_web_view.borrow_mut() = Some(web_view.clone());
                    }

                    if base_for_load.as_deref().is_some_and(is_web_uri) {
                        BrowserEngine::mark_source_view(&web_view);
                    }

                    web_view.load_html(&document, base_for_load.as_deref());
                }

                // Mark the tab like Chromium's view-source: address.
                let label = base_for_load
                    .as_ref()
                    .map(|base| format!("view-source:{base}"))
                    .unwrap_or_else(|| "view-source:".to_string());

                if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                    tab.uri = label.clone();
                    tab.title = rust_i18n::t!("tools.view_source").to_string();
                }

                if active_id.get() == id
                    && let Some(slot) = toolbar_slot.upgrade()
                    && let Some(toolbar) = slot.borrow().as_ref()
                {
                    toolbar.address.set_text(&label);
                }
            });

            {
                let show = show.clone();

                view.source(move |text| show(text));
            }
        })
    };

    let adjust_zoom: Rc<dyn Fn(f64)> = {
        let target_view = target_view.clone();
        let state = state.clone();
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let toolbar_slot = Rc::downgrade(&toolbar_slot);

        Rc::new(move |delta| {
            if let Some(view) = target_view() {
                let default_zoom = state.settings.borrow().default_zoom;
                let level = zoom_for_action(view.zoom_level(), delta, default_zoom);

                view.set_zoom_level(level);

                // Store the engine's value, not the requested one: Servo keeps
                // an f32 and WebKit may round, and the tab must restore exactly
                // what the page was showing.
                let level = view.zoom_level();

                if let Some(tab) = tabs
                    .borrow_mut()
                    .iter_mut()
                    .find(|tab| tab.id == active_id.get())
                {
                    tab.zoom_level = level;
                }

                if let Some(slot) = toolbar_slot.upgrade()
                    && let Some(toolbar) = slot.borrow().as_ref()
                {
                    toolbar.refresh_zoom();
                }
            }
        })
    };

    let zoom_in = {
        let adjust_zoom = adjust_zoom.clone();

        Rc::new(move || adjust_zoom(0.1))
    };

    let zoom_out = {
        let adjust_zoom = adjust_zoom.clone();

        Rc::new(move || adjust_zoom(-0.1))
    };

    let zoom_reset = {
        let adjust_zoom = adjust_zoom.clone();

        Rc::new(move || adjust_zoom(0.0))
    };

    let open_downloads_folder: Rc<dyn Fn()> = Rc::new(move || {
        let dir = crate::browser::downloads::DownloadManager::downloads_dir();

        let file = gio::File::for_path(&dir);

        let launcher = gtk::FileLauncher::new(Some(&file));

        launcher.launch(None::<&gtk::Window>, gio::Cancellable::NONE, |result| {
            if let Err(error) = result {
                eprintln!("Could not open downloads folder: {error}");
            }
        });
    });

    let reopen_closed_tab: Rc<dyn Fn()> = {
        let closed_tabs = closed_tabs.clone();
        let new_tab = new_tab.clone();

        Rc::new(move || {
            let Some((uri, _title)) = closed_tabs.borrow_mut().pop() else {
                return;
            };

            // `new_tab` renders internal pages *and* loads web URIs, so a
            // single call restores either kind (no double load).
            new_tab(Some(&uri));
        })
    };

    // Right-click on a tab: build the menu for that tab and show it under it.
    let on_tab_context: Rc<dyn Fn(usize, f64)> = {
        let tabs = tabs.clone();
        let toolbar_slot = toolbar_slot.clone();
        let new_tab = new_tab.clone();
        let close_tab = close_tab.clone();
        let select_tab = select_tab.clone();

        Rc::new(move |id: usize, left: f64| {
            let (state, uri, others, to_the_right) = {
                let tabs = tabs.borrow();

                let Some(position) = tabs.iter().position(|tab| tab.id == id) else {
                    return;
                };

                let tab = &tabs[position];

                let ids = |range: &[Tab]| range.iter().map(|tab| tab.id).collect::<Vec<_>>();

                let others = [ids(&tabs[..position]), ids(&tabs[position + 1..])].concat();
                let to_the_right = ids(&tabs[position + 1..]);

                (
                    TabMenuState {
                        muted: tab.web_view.as_ref().is_some_and(|view| view.is_muted()),
                        is_web_page: tab.uri.starts_with("http://")
                            || tab.uri.starts_with("https://")
                            || tab.uri.starts_with("file://"),
                        others: others.len(),
                        to_the_right: to_the_right.len(),
                    },
                    tab.uri.clone(),
                    others,
                    to_the_right,
                )
            };

            let toolbar = toolbar_slot.borrow();

            let Some(toolbar) = toolbar.as_ref() else {
                return;
            };

            // Reaching the toolbar again from the action would make the
            // panel own a strong path back to itself; go through the slot
            // at action time instead.
            let run: Rc<dyn Fn(TabAction)> = {
                let tabs = tabs.clone();
                let toolbar_slot = toolbar_slot.clone();
                let new_tab = new_tab.clone();
                let close_tab = close_tab.clone();
                let select_tab = select_tab.clone();

                Rc::new(move |action| match action {
                    TabAction::Reload => {
                        select_tab(id);

                        if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                            toolbar.reload();
                        }
                    }
                    TabAction::Duplicate => {
                        new_tab(Some(&uri));
                    }
                    TabAction::ToggleMute => {
                        if let Some(tab) = tabs.borrow().iter().find(|tab| tab.id == id)
                            && let Some(view) = tab.web_view.as_ref()
                        {
                            view.set_muted(!view.is_muted());
                        }
                    }
                    TabAction::Close => close_tab(id),
                    TabAction::CloseOthers => {
                        for other in &others {
                            close_tab(*other);
                        }
                    }
                    TabAction::CloseToTheRight => {
                        for other in &to_the_right {
                            close_tab(*other);
                        }
                    }
                })
            };

            toolbar
                .tab_menu
                .show(left as i32, &tab_menu_entries(&state), run);
        })
    };

    let tabbar = TabBar::new(
        {
            let new_tab = new_tab.clone();

            Rc::new(move || {
                new_tab(None);
            })
        },
        select_tab.clone(),
        close_tab.clone(),
        on_tab_context,
        {
            let navigate_tab = navigate_tab.clone();
            let active_id = active_id.clone();

            Rc::new(move || {
                navigate_tab(active_id.get(), "axys://about".to_string());
            })
        },
    );

    *tabbar_slot.borrow_mut() = Some(tabbar);

    let toolbar = Toolbar::new(
        current_web_view.clone(),
        {
            let navigate_tab = navigate_tab.clone();
            let active_id = active_id.clone();

            Rc::new(move |input: String| {
                navigate_tab(active_id.get(), input);
            })
        },
        {
            let tabs = tabs.clone();
            let active_id = active_id.clone();
            let navigate_tab = navigate_tab.clone();
            let current_web_view = current_web_view.clone();

            Rc::new(move || {
                let id = active_id.get();

                let uri = tabs
                    .borrow()
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.uri.clone());

                if let Some(uri) = uri
                    && router::page_name(&uri).is_some()
                {
                    navigate_tab(id, uri);

                    return;
                }

                if let Some(view) = current_web_view.borrow().as_ref() {
                    if view.is_loading() {
                        view.stop_loading();
                    } else {
                        // A reload is a fresh load for watchdog purposes.
                        if let Some(uri) = view.uri().map(|uri| uri.to_string()) {
                            begin_web_load(&tabs, id, view, &uri);
                        }

                        BrowserEngine::reload(view);
                    }
                }
            })
        },
        go_back.clone(),
        go_forward.clone(),
        ToolbarOptions {
            state: state.clone(),
            search: search.clone(),
            private_mode,
            downloads: downloads.clone(),
            on_panel_toggled: sync_panels.clone(),
            zoom_level: zoom_level.clone(),
        },
    );

    *toolbar_slot.borrow_mut() = Some(toolbar);

    let bookmark_bar = BookmarkBar::new(
        state.clone(),
        {
            let navigate_tab = navigate_tab.clone();
            let active_id = active_id.clone();

            Rc::new(move |url: String| {
                navigate_tab(active_id.get(), url);
            })
        },
        sync_panels.clone(),
    );

    *bookmark_bar_slot.borrow_mut() = Some(bookmark_bar);

    if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
        tabbar.root.append(&super::window_controls::build(&window));

        // With the host decoration gone, the tab strip is the titlebar:
        // WindowHandle keeps drag-to-move and double-click-to-maximize.
        let handle = gtk::WindowHandle::new();

        handle.add_css_class("tab-row");
        handle.set_hexpand(true);
        handle.set_child(Some(&tabbar.root));

        chrome.append(&handle);
    }

    if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
        chrome.append(&toolbar.root);
    }

    root.append(&chrome);

    if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
        root.append(&bookmark_bar.root);
    }

    // Menu panels live in an overlay above the page content: they paint as
    // normal widgets (immune to popup-surface bugs) and reflow with the
    // window, so they can never end up misplaced or hidden behind the UI.
    // (top_stack moves from root into the overlay here.)
    let content_overlay = gtk::Overlay::new();

    content_overlay.set_child(Some(&top_stack));

    content_overlay.add_overlay(&catcher);

    if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
        for panel in [&toolbar.menu_panel.container, &toolbar.downloads_panel] {
            panel.set_halign(gtk::Align::End);
            panel.set_valign(gtk::Align::Start);
            panel.set_margin_top(4);
            panel.set_margin_end(8);

            content_overlay.add_overlay(panel);
        }

        // The tab menu opens under the clicked tab (left edge set on show).
        let tab_menu = &toolbar.tab_menu.container;

        tab_menu.set_halign(gtk::Align::Start);
        tab_menu.set_valign(gtk::Align::Start);
        tab_menu.set_margin_top(4);

        content_overlay.add_overlay(tab_menu);

        // Settings/Welcome option lists: their position is set when they
        // open, under (or above) the toggle that asked for them.
        let picker = &toolbar.picker_panel.container;

        picker.set_halign(gtk::Align::Start);
        picker.set_valign(gtk::Align::Start);

        content_overlay.add_overlay(picker);
    }

    if let Some(bar) = bookmark_bar_slot.borrow().as_ref() {
        let panel = &bar.overflow_panel;

        panel.set_halign(gtk::Align::End);
        panel.set_valign(gtk::Align::Start);
        panel.set_margin_top(4);
        panel.set_margin_end(8);

        content_overlay.add_overlay(panel);
    }

    {
        // Contract item 4: resizing the window closes any open panel instead
        // of leaving it anchored to the old layout.
        let resize_toolbar_slot = toolbar_slot.clone();
        let resize_bookmark_slot = bookmark_bar_slot.clone();
        let click_toolbar_slot = toolbar_slot.clone();
        let click_bookmark_slot = bookmark_bar_slot.clone();

        catcher.connect_clicked(move |_| {
            if let Some(toolbar) = click_toolbar_slot.borrow().as_ref() {
                toolbar.close_panels();
            }

            if let Some(bar) = click_bookmark_slot.borrow().as_ref() {
                bar.close_panels();
            }
        });

        super::menu::close_panels_on_resize(
            &content_overlay,
            Rc::new(move || {
                if let Some(toolbar) = resize_toolbar_slot.borrow().as_ref() {
                    toolbar.close_panels();
                }

                if let Some(bar) = resize_bookmark_slot.borrow().as_ref() {
                    bar.close_panels();
                }
            }),
        );
    }

    root.append(&content_overlay);

    // Drag and drop onto the page content navigates the active tab
    // (links, files or plain text, like Chromium).
    {
        // Weak: `navigate_tab` reaches `top_stack`, which owns these
        // controllers; a strong capture would leak the whole content tree.
        let nav_urls = Rc::downgrade(&navigate_tab);
        let id_urls = active_id.clone();

        let drop_urls = gtk::DropTarget::new(String::static_type(), gtk::gdk::DragAction::COPY);

        drop_urls.connect_drop(move |_, value, _, _| {
            let Ok(text) = value.get::<String>() else {
                return false;
            };

            if let Some(input) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
                let Some(nav) = nav_urls.upgrade() else {
                    return false;
                };

                nav(id_urls.get(), input.to_string());

                true
            } else {
                false
            }
        });

        top_stack.add_controller(drop_urls);

        let nav_files = Rc::downgrade(&navigate_tab);
        let id_files = active_id.clone();

        let drop_files =
            gtk::DropTarget::new(gtk::gio::File::static_type(), gtk::gdk::DragAction::COPY);

        drop_files.connect_drop(move |_, value, _, _| {
            let Ok(file) = value.get::<gtk::gio::File>() else {
                return false;
            };

            let Some(nav) = nav_files.upgrade() else {
                return false;
            };

            nav(id_files.get(), file.uri().to_string());

            true
        });

        top_stack.add_controller(drop_files);
    }

    // Floating findbar lives in an overlay above the whole window content.
    let findbar = FindBar::new(current_web_view.clone());

    *findbar_slot.borrow_mut() = Some(findbar);

    let overlay = gtk::Overlay::new();

    overlay.set_child(Some(&root));

    if let Some(findbar) = findbar_slot.borrow().as_ref() {
        overlay.add_overlay(&findbar.container);
    }

    super::window_controls::add_resize_grips(&overlay, &window);

    window.set_child(Some(&overlay));

    // Right-button drag gestures on the window root. The setting is read live,
    // so toggling it in Settings takes effect without reopening the window.
    {
        let state = state.clone();
        let go_back = go_back.clone();
        let go_forward = go_forward.clone();
        let close_tab = close_tab.clone();
        let active_id = active_id.clone();
        let toolbar_slot = Rc::downgrade(&toolbar_slot);

        let enabled: Rc<dyn Fn() -> bool> =
            Rc::new(move || state.settings.borrow().enable_mouse_gestures);

        let on_action: Rc<dyn Fn(super::gestures::GestureAction)> = Rc::new(move |action| {
            use super::gestures::GestureAction;

            match action {
                GestureAction::Back => go_back(),
                GestureAction::Forward => go_forward(),
                GestureAction::CloseTab => close_tab(active_id.get()),
                GestureAction::Reload => {
                    if let Some(slot) = toolbar_slot.upgrade()
                        && let Some(toolbar) = slot.borrow().as_ref()
                    {
                        toolbar.reload();
                    }
                }
            }
        });

        // WebKitGTK opens its native context menu on press; leaving the press
        // unclaimed keeps that menu intact and the tracker attached to its
        // popover closes it when the drag passes the threshold.
        #[cfg(target_os = "linux")]
        let intercept_press: Rc<dyn Fn(f64, f64) -> bool> = Rc::new(|_, _| false);

        #[cfg(target_os = "linux")]
        let on_right_click: Rc<dyn Fn(f64, f64)> = Rc::new(|_, _| {});

        // Servo opens its context menu on the secondary-button press too, so
        // the press over the page is withheld until release: a drag runs the
        // gesture, and a short click opens the engine's menu with a synthetic
        // secondary click at the same point.
        #[cfg(target_os = "windows")]
        let (intercept_press, on_right_click): (PressInterceptor, RightClickHandler) = {
            let hit_page: Rc<dyn Fn(f64, f64) -> Option<PageHit>> = {
                let root = root.clone();
                let current_web_view = current_web_view.clone();

                Rc::new(move |x, y| {
                    let view = current_web_view.borrow().clone()?;
                    let widget = view.widget();
                    let (px, py) = root.translate_coordinates(widget, x, y)?;
                    let width = widget.width() as f64;
                    let height = widget.height() as f64;

                    if px < 0.0 || py < 0.0 || px >= width || py >= height {
                        return None;
                    }

                    Some((view, px, py))
                })
            };

            let intercept_press: PressInterceptor = {
                let hit_page = hit_page.clone();

                Rc::new(move |x, y| hit_page(x, y).is_some())
            };

            let on_right_click: RightClickHandler = Rc::new(move |x, y| {
                if let Some((view, px, py)) = hit_page(x, y) {
                    view.context_click(px, py);
                }
            });

            (intercept_press, on_right_click)
        };

        let handle =
            super::gestures::install(&root, enabled, intercept_press, on_right_click, on_action);

        *gesture_handle_slot.borrow_mut() = Some(handle);
    }

    // Memory governor: one window-owned instance of the shared policy.
    // It samples the existing platform memory probe (PSS on Linux, private
    // commit on Windows) only while a budget is configured.
    let governor_state: Rc<RefCell<crate::browser::governor::MemoryGovernor>> = Rc::new(
        RefCell::new(crate::browser::governor::MemoryGovernor::default()),
    );
    type GovernorTick = Rc<dyn Fn(Option<u64>)>;
    type GovernorTickSlot = Rc<RefCell<Option<GovernorTick>>>;
    let governor_tick_slot: GovernorTickSlot = Rc::new(RefCell::new(None));
    let governor_recheck_pending = Rc::new(Cell::new(false));

    let run_governor: Rc<dyn Fn(Option<u64>)> = {
        let tabs = Rc::downgrade(&tabs);
        let state = state.clone();
        let active_id = active_id.clone();
        let suspend_slot = Rc::downgrade(&suspend_slot);
        let governor_state = governor_state.clone();
        let tick_slot = governor_tick_slot.clone();
        let recheck_pending = governor_recheck_pending.clone();

        Rc::new(move |forced_kb: Option<u64>| {
            let Some(tabs_rc) = tabs.upgrade() else {
                return;
            };

            let limit = state.settings.borrow().global_memory_limit_mb;

            // Off means no memory scan at all: the main loop stays idle.
            let measured = if limit.is_none() {
                0
            } else {
                forced_kb.unwrap_or_else(crate::ui::memprobe::tree_memory_kb)
            };

            let now = std::time::Instant::now();
            let dialog_open = crate::browser::dialogs::any_open();

            let snapshots: Vec<crate::browser::governor::TabSnapshot> = {
                let tabs_ref = tabs_rc.borrow();

                tabs_ref
                    .iter()
                    .map(|tab| {
                        let eligible = tab_suspend_eligible(tab, active_id.get(), dialog_open);

                        crate::browser::governor::TabSnapshot {
                            id: tab.id,
                            inactive_secs: now.duration_since(tab.last_active).as_secs(),
                            eligible,
                        }
                    })
                    .collect()
            };

            let outcome =
                governor_state
                    .borrow_mut()
                    .evaluate(now, limit, Some(measured), &snapshots);

            if !outcome.suspend.is_empty() {
                let suspend = suspend_slot
                    .upgrade()
                    .and_then(|slot| slot.borrow().clone());

                if let Some(suspend) = suspend {
                    for id in outcome.suspend {
                        suspend(id);
                    }
                }
            }

            if outcome.recheck_soon && !recheck_pending.replace(true) {
                let tick_slot = tick_slot.clone();
                let recheck_pending = recheck_pending.clone();

                gtk::glib::timeout_add_local_once(
                    crate::browser::governor::RECHECK_DELAY,
                    move || {
                        recheck_pending.set(false);

                        if let Some(tick) = tick_slot.borrow().clone() {
                            tick(None);
                        }
                    },
                );
            }
        })
    };

    *governor_tick_slot.borrow_mut() = Some(run_governor.clone());

    // Tab maintenance: one window-owned timer runs the time-based inactive
    // unload and the memory governor. Both policies stay distinguishable:
    // the first uses idle minutes, the second measured memory against the
    // configured soft budget. The timer ends when the window's tabs are gone.
    {
        let tabs = Rc::downgrade(&tabs);
        let state = state.clone();
        let active_id = active_id.clone();
        let suspend_slot = Rc::downgrade(&suspend_slot);
        let run_governor = run_governor.clone();

        gtk::glib::timeout_add_seconds_local(
            u32::try_from(crate::browser::governor::SAMPLE_INTERVAL.as_secs())
                .expect("sample interval fits u32"),
            move || {
                let Some(tabs) = tabs.upgrade() else {
                    return gtk::glib::ControlFlow::Break;
                };

                if let Some(minutes) = state
                    .settings
                    .borrow()
                    .auto_unload_tabs_minutes
                    .filter(|minutes| *minutes > 0)
                {
                    let now = std::time::Instant::now();
                    let dialog_open = crate::browser::dialogs::any_open();

                    let due: Vec<usize> = {
                        let tabs_ref = tabs.borrow();

                        tabs_ref
                            .iter()
                            .filter(|tab| {
                                let playing = tab
                                    .web_view
                                    .as_ref()
                                    .is_some_and(|view| view.is_playing_audio());
                                let loading =
                                    tab.web_view.as_ref().is_some_and(|view| view.is_loading());

                                let dialog_blocked = crate::browser::tabs::dialog_blocks_suspension(
                                    tab.pending_dialog > 0,
                                    dialog_open,
                                );

                                crate::browser::tabs::auto_unload_due(
                                    now.duration_since(tab.last_active).as_secs(),
                                    Some(minutes),
                                    tab.id == active_id.get(),
                                    tab.is_suspended,
                                    playing,
                                    loading,
                                    dialog_blocked,
                                )
                            })
                            .map(|tab| tab.id)
                            .collect()
                    };

                    let suspend = suspend_slot
                        .upgrade()
                        .and_then(|slot| slot.borrow().clone());

                    if let Some(suspend) = suspend {
                        for id in due {
                            suspend(id);
                        }
                    }
                }

                run_governor(None);

                gtk::glib::ControlFlow::Continue
            },
        );
    }

    let window_weak = window.downgrade();

    let language_refresh: Rc<dyn Fn()> = {
        let tabs = tabs.clone();
        let active_id = active_id.clone();
        let top_stack = top_stack.clone();
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let findbar_slot = findbar_slot.clone();
        // Weak: the rebuilt internal pages store these callbacks (see new_tab).
        let navigate_tab = Rc::downgrade(&navigate_tab);
        let state = state.clone();
        let window_weak = window_weak.clone();
        let close_tab = Rc::downgrade(&close_tab);
        let window_history = window_history.clone();
        let window_clear = window_clear.clone();
        let tab_rows = tab_rows.clone();
        let on_tool = on_tool.clone();
        let show_picker = show_picker.clone();
        #[cfg(target_os = "linux")]
        let window_permissions = window_permissions.clone();
        let on_private = open_private_toggle.clone();
        let suspend_tab = Rc::downgrade(&suspend_slot);
        let free_memory = Rc::downgrade(&free_memory);
        let tabs_weak = Rc::downgrade(&tabs);
        let active_id_weak = Rc::downgrade(&active_id);

        Rc::new(move || {
            // Rebuilding pages drops the toggles the picker may point at.
            if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                toolbar.close_panels();
            }

            let tab_data = {
                let tabs_ref = tabs.borrow();

                tabs_ref
                    .iter()
                    .map(|tab| (tab.id, tab.uri.clone(), tab.content.clone()))
                    .collect::<Vec<_>>()
            };

            for (id, uri, content) in tab_data {
                // Rebuild every tab's internal pages: a tab currently on a
                // web page still holds prebuilt `axys://` pages that must
                // pick up the new locale. `current_page` only decides which
                // child stays visible.
                let current_page = router::page_name(&uri);

                let local_navigate_tab: Rc<dyn Fn(usize, String)> = {
                    let navigate_tab = navigate_tab.clone();

                    Rc::new(move |id, input| {
                        if let Some(navigate_tab) = navigate_tab.upgrade() {
                            navigate_tab(id, input);
                        }
                    })
                };

                let local_close_tab: Rc<dyn Fn(usize)> = {
                    let close_tab = close_tab.clone();

                    Rc::new(move |id| {
                        if let Some(close_tab) = close_tab.upgrade() {
                            close_tab(id);
                        }
                    })
                };

                let local_search = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move |input: String| {
                        navigate_tab(id, input);
                    })
                };

                let local_about = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://about".to_string());
                    })
                };

                let local_downloads = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://downloads".to_string());
                    })
                };

                let local_history = {
                    let navigate_tab = local_navigate_tab.clone();

                    Rc::new(move || {
                        navigate_tab(id, "axys://history".to_string());
                    })
                };

                let local_clear_browsing_data = window_clear.clone();

                let local_suspend_tab: Rc<dyn Fn(usize)> = {
                    let suspend_tab = suspend_tab.clone();
                    let tabs_weak = tabs_weak.clone();
                    let active_id_weak = active_id_weak.clone();

                    Rc::new(move |id| {
                        let Some(tabs) = tabs_weak.upgrade() else {
                            return;
                        };
                        let Some(active_id) = active_id_weak.upgrade() else {
                            return;
                        };
                        let eligible = {
                            let tabs_ref = tabs.borrow();

                            tabs_ref.iter().find(|tab| tab.id == id).is_some_and(|tab| {
                                tab_suspend_eligible(
                                    tab,
                                    active_id.get(),
                                    crate::browser::dialogs::any_open(),
                                )
                            })
                        };

                        if !eligible {
                            return;
                        }

                        let suspend = suspend_tab.upgrade().and_then(|slot| slot.borrow().clone());

                        if let Some(suspend) = suspend {
                            suspend(id);
                        }
                    })
                };
                let local_free_memory: Rc<dyn Fn()> = {
                    let free_memory = free_memory.clone();

                    Rc::new(move || {
                        if let Some(free_memory) = free_memory.upgrade() {
                            free_memory();
                        }
                    })
                };

                for page_uri in [
                    "axys://welcome",
                    "axys://newtab",
                    "axys://privacy",
                    "axys://about",
                    "axys://settings",
                    "axys://tools",
                    "axys://downloads",
                    "axys://history",
                    "axys://bookmarks",
                    "axys://resources",
                ] {
                    let Some(page_name) = router::page_name(page_uri) else {
                        continue;
                    };

                    // Pages are built lazily: only rebuild the ones this tab
                    // has actually instantiated (unbuilt ones will pick up the
                    // new locale when first shown).
                    if content.child_by_name(page_name).is_none() {
                        continue;
                    }

                    let Some(widget) = router::route(
                        page_uri,
                        PageCallbacks {
                            on_search: local_search.clone(),
                            on_private: on_private.clone(),
                            on_about: local_about.clone(),
                            on_downloads: local_downloads.clone(),
                            on_history: local_history.clone(),
                            on_clear_browsing_data: local_clear_browsing_data.clone(),
                            history: window_history.clone(),
                            #[cfg(target_os = "linux")]
                            permissions: window_permissions.clone(),
                            tab_rows: tab_rows.clone(),
                            on_close_tab: local_close_tab.clone(),
                            on_suspend_tab: local_suspend_tab.clone(),
                            on_free_memory: local_free_memory.clone(),
                            on_tool: on_tool.clone(),
                            show_picker: show_picker.clone(),
                        },
                        state.clone(),
                        downloads.clone(),
                    ) else {
                        continue;
                    };

                    if let Some(old) = content.child_by_name(page_name) {
                        content.remove(&old);
                    }

                    content.add_named(&widget, Some(page_name));
                }

                if let Some(current_page) = current_page {
                    content.set_visible_child_name(current_page);

                    if let Some(tab) = tabs.borrow_mut().iter_mut().find(|tab| tab.id == id) {
                        tab.title = router::page_title(&uri);
                    }
                }
            }

            if let Some(tabbar) = tabbar_slot.borrow().as_ref() {
                tabbar.refresh(&tabs.borrow(), active_id.get());
                tabbar.refresh_labels();
            }

            if let Some(bookmark_bar) = bookmark_bar_slot.borrow().as_ref() {
                bookmark_bar.refresh();
            }

            if let Some(findbar) = findbar_slot.borrow().as_ref() {
                findbar.refresh_labels();
            }

            if let Some(tab) = tabs.borrow().iter().find(|tab| tab.id == active_id.get()) {
                top_stack.set_visible_child(&tab.content);

                if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                    toolbar.address.set_text(address_text_for(&tab.uri));
                }
            }

            if let Some(window) = window_weak.upgrade() {
                // The active page's title, so the task switcher says which
                // page this window is showing.
                let page_title = tabs
                    .borrow()
                    .iter()
                    .find(|tab| tab.id == active_id.get())
                    .map(|tab| tab.title.clone())
                    .unwrap_or_default();

                window.set_title(Some(&window_title_for(&page_title, private_mode)));
            }
        })
    };

    state.subscribe_language(&language_refresh);

    // Live-apply appearance/developer settings to every open tab of this
    // window (private windows never enable dev extras).
    let settings_refresh: Rc<dyn Fn()> = {
        let tabs = tabs.clone();
        let state = state.clone();
        let session = session.clone();

        Rc::new(move || {
            let (developer_tools, hardware_acceleration) = {
                let settings = state.settings.borrow();

                (
                    settings.developer_tools && !private_mode,
                    settings.hardware_acceleration,
                )
            };

            // Cookie policy changes must reach this window's session too: a
            // private window owns an ephemeral one that `set_cookie_policy`
            // (which only knows the profile session) cannot reach.
            session.apply_cookie_policy(&state.settings.borrow().cookie_policy);

            // A private window's ephemeral session is not the profile session
            // updated by `set_tracking_prevention`, so re-apply ITP here too.
            session.set_itp(state.settings.borrow().tracking_prevention);

            for tab in tabs.borrow().iter() {
                if let Some(view) = &tab.web_view {
                    view.set_developer_extras(developer_tools);
                    view.set_hardware_acceleration(hardware_acceleration);
                }
            }
        })
    };

    state.subscribe_settings(&settings_refresh);

    {
        let language_refresh = language_refresh.clone();
        let settings_refresh = settings_refresh.clone();

        let tabs = tabs.clone();

        // Strong owner of the `new_tab` slot. Everything else (popup opener,
        // close_tab) only holds a Weak to it, so without an owner that lives
        // as long as the window the slot died when this function returned
        // and window.open() / target=_blank / OAuth popups could never open
        // a tab. Released on close to break the ownership cycle.
        let new_tab_slot = new_tab_slot.clone();
        #[cfg(target_os = "linux")]
        let related_tab_slot = related_tab_slot.clone();

        // The chrome widgets store callbacks that close over their own
        // slots (TabBar.on_select -> select_tab -> tabbar_slot, Toolbar's
        // panel toggle -> sync_panels -> toolbar_slot, …), forming strong
        // reference cycles. Left alone they keep the whole chrome and every
        // tab's WebView alive after the window closes, so empty them here.
        let toolbar_slot = toolbar_slot.clone();
        let tabbar_slot = tabbar_slot.clone();
        let bookmark_bar_slot = bookmark_bar_slot.clone();
        let findbar_slot = findbar_slot.clone();
        let current_web_view = current_web_view.clone();
        let top_stack = top_stack.clone();
        let suspend_slot = suspend_slot.clone();
        let reactivate_slot = reactivate_slot.clone();
        let free_memory_slot = free_memory_slot.clone();

        window.connect_close_request(move |_| {
            let _keep_alive = language_refresh.clone();
            let _keep_alive_settings = settings_refresh.clone();

            new_tab_slot.borrow_mut().take();
            #[cfg(target_os = "linux")]
            related_tab_slot.borrow_mut().take();
            suspend_slot.borrow_mut().take();
            reactivate_slot.borrow_mut().take();
            free_memory_slot.borrow_mut().take();

            toolbar_slot.borrow_mut().take();
            tabbar_slot.borrow_mut().take();
            bookmark_bar_slot.borrow_mut().take();
            findbar_slot.borrow_mut().take();

            // The pages' `zoom_level` callback reaches the active WebView
            // through this slot; drop it so nothing keeps the last tab alive.
            *current_web_view.borrow_mut() = None;

            // Every WebView signal handler holds `tabs`, and `tabs` holds the
            // WebViews: without this the web processes of a closed window
            // (and any audio they play) would stay alive.
            let closed = std::mem::take(&mut *tabs.borrow_mut());

            for tab in closed {
                // Detach from the stack too: a parent holds a strong ref to
                // its children, and WebKit keeps a view alive while its web
                // process runs, so both edges must go.
                top_stack.remove(&tab.content);

                if let Some(view) = &tab.web_view {
                    view.stop_loading();
                    view.close();
                }
            }

            Propagation::Proceed
        });
    }

    super::shortcuts::install_keyboard_shortcuts(
        &window,
        super::shortcuts::ShortcutContext {
            new_tab: new_tab.clone(),
            close_tab: close_tab.clone(),
            reopen_closed_tab: reopen_closed_tab.clone(),
            select_tab: select_tab.clone(),
            tabs: tabs.clone(),
            active_id: active_id.clone(),
            toolbar_slot: toolbar_slot.clone(),
            current_web_view: current_web_view.clone(),
            go_back: go_back.clone(),
            go_forward: go_forward.clone(),
            navigate_tab: navigate_tab.clone(),
            app: app.clone(),
            state: state.clone(),
            private_mode,
            window_weak: window_weak.clone(),
            findbar_slot: findbar_slot.clone(),
            bookmark_bar_slot: bookmark_bar_slot.clone(),
        },
    );

    let print: Rc<dyn Fn()> = {
        let current_page_view = current_page_view.clone();
        let window_weak = window_weak.clone();

        Rc::new(move || {
            if let Some(view) = current_page_view() {
                let _ = view.print(window_weak.upgrade().as_ref());
            }
        })
    };

    let save_page: Rc<dyn Fn()> = {
        let current_page_view = current_page_view.clone();
        let window_weak = window_weak.clone();

        Rc::new(move || {
            let Some(view) = current_page_view() else {
                return;
            };

            let Some(parent) = window_weak.upgrade() else {
                return;
            };

            // Only real documents: internal axys:// pages are not web content.
            if !view.uri().is_some_and(|uri| is_web_uri(&uri)) {
                return;
            }

            let title = view
                .title()
                .map(|title| title.to_string())
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| "page".to_string());

            // Remember which page the dialog was opened for: an async save
            // must not export a different document if the page navigates.
            let expected_uri = view.uri();

            // Sanitizing can leave nothing (a title made only of control
            // characters or separators), which would suggest ".mhtml".
            let mut name = crate::browser::downloads::sanitize_download_name(&title);

            if name.is_empty() {
                name = "page".to_string();
            }

            // The sanitized title may already use the whole 255-byte limit
            // of a file name; the `.mhtml` suffix is added on top of it.
            let name = crate::browser::downloads::cap_filename_bytes(&name, 240);

            let dialog = gtk::FileDialog::builder()
                .title(rust_i18n::t!("menu.save_page").to_string())
                .initial_name(format!("{name}.mhtml"))
                .build();

            dialog.set_initial_folder(Some(&gio::File::for_path(
                crate::browser::downloads::DownloadManager::downloads_dir(),
            )));

            dialog.save(Some(&parent), gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else {
                    return;
                };

                // The dialog is asynchronous: the user may have switched,
                // navigated or closed the tab while it was open. Saving then
                // would export a page that is no longer the visible one.
                if !save_target_unchanged(
                    view.is_mapped(),
                    view.uri().as_deref(),
                    expected_uri.as_deref(),
                ) {
                    return;
                }

                let _ = view.save_mhtml(&file, |result| {
                    if let Err(error) = result {
                        eprintln!("Could not save the page: {error}");
                    }
                });
            });
        })
    };

    let find: Rc<dyn Fn()> = {
        let findbar_slot = findbar_slot.clone();

        Rc::new(move || {
            if let Some(findbar) = findbar_slot.borrow().as_ref() {
                findbar.show();
            }
        })
    };

    let fullscreen: Rc<dyn Fn()> = {
        let window_weak = window_weak.clone();

        Rc::new(move || {
            if let Some(window) = window_weak.upgrade() {
                if window.is_fullscreen() {
                    window.unfullscreen();
                } else {
                    window.fullscreen();
                }
            }
        })
    };

    let bookmark_page: Rc<dyn Fn()> = {
        let toolbar_slot = toolbar_slot.clone();

        Rc::new(move || {
            if let Some(toolbar) = toolbar_slot.borrow().as_ref() {
                toolbar.activate_bookmark();
            }
        })
    };

    let focus_settings: Rc<dyn Fn()> = {
        let tabs = tabs.clone();
        let select_tab = select_tab.clone();
        let new_tab = new_tab.clone();

        Rc::new(move || {
            let existing = tabs
                .borrow()
                .iter()
                .find(|tab| tab.uri == "axys://settings")
                .map(|tab| tab.id);

            match existing {
                Some(id) => select_tab(id),
                None => {
                    new_tab(Some("axys://settings"));
                }
            }
        })
    };

    register_window_actions(
        &window,
        WindowActions {
            new_tab: new_tab.clone(),
            reopen_closed_tab: reopen_closed_tab.clone(),
            open_window: {
                let app = app.clone();
                let state = state.clone();

                Rc::new(move || {
                    build_window(&app, state.clone());
                })
            },
            open_private_toggle: open_private_toggle.clone(),
            view_source: view_source.clone(),

            zoom_in: zoom_in.clone(),
            zoom_out: zoom_out.clone(),
            zoom_reset: zoom_reset.clone(),
            open_downloads_folder: open_downloads_folder.clone(),
            print,
            save_page,
            find,
            fullscreen,
            bookmark_page,
            focus_settings,
        },
    );

    // Test-only memory self-test (AXYS_MEM_SMOKE=1, used by CI).
    super::memsmoke::start_if_requested(super::memsmoke::SmokeContext {
        tabs: tabs.clone(),
        new_tab: new_tab.clone(),
        close_tab: close_tab.clone(),
        select_tab: select_tab.clone(),
        navigate_tab: navigate_tab.clone(),
        set_memory_limit_mb: {
            let state = state.clone();

            Rc::new(move |limit| {
                let _ = state.set_global_memory_limit_mb(limit);
            })
        },
        governor_tick: run_governor.clone(),
        close_window: {
            let window = window.clone();

            Rc::new(move || {
                window.close();
            })
        },
        app: app.clone(),
    });

    // Test-only rest-memory ladder self-test (AXYS_REST_SMOKE=1, used by CI).
    super::restsmoke::start_if_requested(super::restsmoke::SmokeContext {
        tabs: tabs.clone(),
        new_tab: new_tab.clone(),
        app: app.clone(),
    });

    // Test-only suspend/reactivate self-test (AXYS_SUSPEND_SMOKE=1, CI).
    super::suspendsmoke::start_if_requested(super::suspendsmoke::SmokeContext {
        tabs: tabs.clone(),
        new_tab: new_tab.clone(),
        select_tab: select_tab.clone(),
        navigate_tab: navigate_tab.clone(),
        go_back: go_back.clone(),
        go_forward: go_forward.clone(),
        suspend_tab: suspend_tab.clone(),
        reactivate_tab: reactivate_tab.clone(),
        close_tab: close_tab.clone(),
        close_window: Rc::new({
            let window = window.clone();

            move || window.close()
        }),
        set_default_zoom: {
            let state = state.clone();

            Rc::new(move |zoom| {
                let _ = state.set_default_zoom(zoom);
            })
        },
        zoom_in: zoom_in.clone(),
        zoom_out: zoom_out.clone(),
        zoom_reset: zoom_reset.clone(),
        app: app.clone(),
    });

    // Test-only MHTML export self-test (AXYS_MHTML_SMOKE=1, used by CI).
    super::mhtmlsmoke::start_if_requested(super::mhtmlsmoke::SmokeContext {
        tabs: tabs.clone(),
        app: app.clone(),
    });

    // Test-only history persistence self-test (AXYS_HISTORY_SMOKE=1, CI).
    super::historysmoke::start_if_requested(super::historysmoke::SmokeContext {
        tabs: tabs.clone(),
        app: app.clone(),
    });

    // URLs handed by the system (default-browser launches, `xdg-open`) are
    // resolved exactly like typed input (bare domains and searches work too)
    // and loaded straight into the first tab. Building a New Tab page first
    // only to replace it wasted a full page build on every launch.
    let first_target = initial_url
        .map(|url| {
            let config = search.borrow();

            resolve_target(&url, &config)
        })
        .filter(|target| is_tab_target(target));

    let first_tab = match first_target.as_deref() {
        Some(target) => new_tab(Some(target)),
        None => new_tab(None),
    };

    active_id.set(first_tab);

    window.present();

    maximize_window(&window);
}

#[cfg(test)]
mod tests {
    use super::{
        adjusted_zoom_level, combined_navigation_state, page_action_target, use_webkit_back,
        zoom_for_action, zoom_wheel_target,
    };

    #[test]
    fn a_restored_tab_uses_its_recorded_history_not_the_fresh_view() {
        // A fresh view may report about:blank as its back entry; after
        // reactivation only the tab's restored history counts.
        assert_eq!(
            combined_navigation_state(false, false, true, true, true),
            (false, false)
        );
        assert_eq!(
            combined_navigation_state(true, false, true, true, true),
            (true, false)
        );

        // A live view adds its own SPA/back-forward entries to the toolbar.
        assert_eq!(
            combined_navigation_state(false, false, false, true, true),
            (true, true)
        );
        assert_eq!(
            combined_navigation_state(true, true, false, false, false),
            (true, true)
        );
    }

    #[test]
    fn the_first_back_from_a_web_page_reaches_new_tab() {
        // New Tab → web page: WebKit may only know about a redirect, while
        // the tab history has the native New Tab entry. Back must use it.
        assert!(!use_webkit_back(true, true, true));

        // Once the web page has become an ordinary in-site navigation,
        // WebKit keeps the SPA/page state and is authoritative again.
        assert!(use_webkit_back(true, false, true));
        assert!(!use_webkit_back(true, false, false));

        // An internal page has no WebKit document to go back through.
        assert!(!use_webkit_back(false, true, true));
    }

    #[test]
    fn a_visible_web_page_is_a_page_action_target() {
        for uri in [
            "https://example.com/",
            "http://example.com/page",
            "file:///tmp/page.html",
        ] {
            assert!(page_action_target(true, Some(uri)), "{uri}");
        }
    }

    #[test]
    fn hidden_views_are_never_printed_or_saved() {
        // Switching tabs, closing the tab or a not-yet-mapped tab leaves the
        // WebView alive but unmapped: a page action must not reach it.
        assert!(!page_action_target(false, Some("https://example.com/")));
        assert!(!page_action_target(false, Some("file:///tmp/page.html")));
    }

    #[test]
    fn internal_and_hostless_pages_have_nothing_to_print_or_save() {
        for uri in [
            "axys://newtab",
            "axys://settings",
            "about:blank",
            "data:text/html,hello",
        ] {
            assert!(!page_action_target(true, Some(uri)), "{uri}");
        }

        // A view that has not committed a load yet has no URI at all.
        assert!(!page_action_target(true, None));
    }

    #[test]
    fn zoom_steps_and_clamps_consistently() {
        assert!((adjusted_zoom_level(1.0, 0.1) - 1.1).abs() < 1e-9);
        assert!((adjusted_zoom_level(1.0, -0.1) - 0.9).abs() < 1e-9);
        assert_eq!(adjusted_zoom_level(3.5, 0.1), 3.6);
        assert_eq!(adjusted_zoom_level(5.0, 0.1), 5.0);
        assert_eq!(adjusted_zoom_level(0.25, -0.1), 0.25);
    }

    #[test]
    fn reset_restores_the_configured_default_zoom_not_a_fixed_value() {
        // Ctrl+0 and the menu's Reset button use a zero delta.
        assert_eq!(zoom_for_action(1.5, 0.0, 1.25), 1.25);
        assert_eq!(zoom_for_action(1.5, 0.0, 1.0), 1.0);
        assert_eq!(zoom_for_action(2.0, 0.0, 0.75), 0.75);

        // Steps still work from any current level, independent of the
        // configured default.
        assert!((zoom_for_action(1.0, 0.1, 1.25) - 1.1).abs() < 1e-9);
        assert!((zoom_for_action(1.0, -0.1, 1.25) - 0.9).abs() < 1e-9);
        assert_eq!(zoom_for_action(5.0, 0.1, 1.25), 5.0);
        assert_eq!(zoom_for_action(0.25, -0.1, 1.25), 0.25);
    }

    #[test]
    fn internal_pages_are_never_zoom_targets() {
        for uri in [
            "axys://tools",
            "axys://settings",
            "axys://newtab",
            "axys://",
        ] {
            assert!(!page_action_target(true, Some(uri)), "{uri}");
        }

        // Hidden background views are rejected as well.
        assert!(!page_action_target(false, Some("https://example.com/")));
    }

    #[test]
    fn ctrl_wheel_only_zooms_the_active_web_tab() {
        assert!(zoom_wheel_target(true, true, Some("https://example.com/")));
        assert!(zoom_wheel_target(true, true, Some("file:///tmp/page.html")));

        // A background tab must not zoom, even if its view still reports a
        // web URI.
        assert!(!zoom_wheel_target(
            false,
            true,
            Some("https://example.com/")
        ));
        // A hidden/unmapped view and native internal pages with their hidden
        // web view must never be zoomed by a wheel event.
        assert!(!zoom_wheel_target(
            true,
            false,
            Some("https://example.com/")
        ));
        for uri in ["axys://tools", "axys://settings", "axys://newtab"] {
            assert!(!zoom_wheel_target(true, true, Some(uri)), "{uri}");
        }
        assert!(!zoom_wheel_target(true, true, None));
    }
}
