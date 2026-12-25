use crate::browser::address::{SearchConfig, load_config};
use crate::browser::bookmarks::BookmarkManager;
use crate::browser::downloads::DownloadManager;
use crate::browser::history::HistoryManager;
#[cfg(target_os = "linux")]
use crate::browser::permissions::PermissionManager;
use crate::i18n;
use crate::theme;

use gtk::Application;
use gtk::CssProvider;
use gtk::Settings as GtkSettings;
use gtk::prelude::*;

use serde::{Deserialize, Serialize};

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use crate::browser::engine::Session;

/// Removes a directory's contents (the directory itself is recreated).
/// A missing directory counts as already clean.
fn wipe_dir(dir: &std::path::Path) -> bool {
    if dir.exists()
        && let Err(error) = fs::remove_dir_all(dir)
    {
        eprintln!("Failed to clear {}: {error}", dir.display());
        return false;
    }

    if let Err(error) = fs::create_dir_all(dir) {
        eprintln!("Failed to recreate {}: {error}", dir.display());
        return false;
    }

    true
}

type DoneCallback = Rc<dyn Fn(bool)>;

/// Aggregates several (possibly asynchronous) steps into one verdict:
/// the callback fires exactly once, when the last step finished, with
/// `true` only if no step failed.
#[derive(Clone)]
struct Completion {
    pending: Rc<Cell<usize>>,
    failed: Rc<Cell<bool>>,
    done: Rc<RefCell<Option<DoneCallback>>>,
}

impl Completion {
    fn new(done: Option<DoneCallback>) -> Self {
        Self {
            pending: Rc::new(Cell::new(0)),
            failed: Rc::new(Cell::new(false)),
            done: Rc::new(RefCell::new(done)),
        }
    }

    fn begin(&self) {
        self.pending.set(self.pending.get() + 1);
    }

    fn fail(&self) {
        self.failed.set(true);
    }

    fn finish(&self, ok: bool) {
        if !ok {
            self.failed.set(true);
        }

        let left = self.pending.get().saturating_sub(1);

        self.pending.set(left);

        if left == 0
            && let Some(callback) = self.done.borrow_mut().take()
        {
            callback(!self.failed.get());
        }
    }

    /// Gives up on the remaining steps (e.g. a hung WebKit call) and reports
    /// failure immediately. Late callbacks are ignored because `done` is
    /// already empty.
    fn abort(&self) {
        self.failed.set(true);
        self.pending.set(0);

        if let Some(callback) = self.done.borrow_mut().take() {
            callback(false);
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_search_engine() -> String {
    "brave".to_string()
}

fn default_cookie_policy() -> String {
    "no-third-party".to_string()
}

fn default_language() -> String {
    // Default to English; the user can switch to Spanish in Settings.
    // (Using the system locale here made fresh profiles start in Spanish
    // on es systems, which testers did not want as default.)
    "en".to_string()
}

fn default_auto_unload_minutes() -> Option<u64> {
    Some(15)
}

/// The supported default page zoom factors. 1.0 (100%) is the default.
pub const ZOOM_LEVELS: [f64; 8] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

fn default_zoom() -> f64 {
    1.0
}

/// Returns the supported factor matching `zoom`, or `None`.
fn supported_zoom(zoom: f64) -> Option<f64> {
    ZOOM_LEVELS
        .iter()
        .copied()
        .find(|level| (*level - zoom).abs() < 0.001)
}

/// Normalizes a persisted zoom level to a supported factor.
/// Invalid, non-finite or out-of-range values fall back to 100%.
fn normalize_zoom(zoom: f64) -> f64 {
    supported_zoom(zoom).unwrap_or_else(default_zoom)
}

type LanguageListener = Weak<dyn Fn()>;
type LanguageListeners = Rc<RefCell<Vec<LanguageListener>>>;
type SettingsListener = Weak<dyn Fn()>;
type SettingsListeners = Rc<RefCell<Vec<SettingsListener>>>;

/// Appends a listener, dropping the entries whose owner is gone: windows are
/// opened and closed over a long session, so the list must not accumulate
/// dead callbacks.
fn register_listener(listeners: &mut Vec<SettingsListener>, callback: &Rc<dyn Fn()>) {
    listeners.retain(|listener| listener.strong_count() > 0);
    listeners.push(Rc::downgrade(callback));
}

/// Calls every listener that is still alive, pruning the dead ones first.
///
/// The list is borrowed only for the prune and the snapshot, and the borrow
/// is released before any callback runs: a listener is free to change state
/// or subscribe another one without hitting a `RefCell` already-borrowed
/// panic.
fn notify_listeners(listeners: &RefCell<Vec<SettingsListener>>) {
    let active = {
        let mut listeners = listeners.borrow_mut();

        listeners.retain(|listener| listener.strong_count() > 0);

        listeners.clone()
    };

    for listener in active {
        if let Some(callback) = listener.upgrade() {
            callback();
        }
    }
}

/// `GtkInterfaceColorScheme` values (GTK 4.20+): `DARK` and `LIGHT`.
///
/// `DEFAULT` (1) is deliberately never used for the light side: it defers to
/// the system preference, so on a host whose desktop is dark the value stayed
/// dark and WebKit kept reporting `prefers-color-scheme: dark` to pages — a
/// site that had switched itself to dark never switched back when the browser
/// went to light. Stating `LIGHT` explicitly makes the choice unambiguous.
const INTERFACE_COLOR_SCHEME_DARK: i32 = 2;
const INTERFACE_COLOR_SCHEME_LIGHT: i32 = 3;

/// The enum value for the app's light/dark choice; light is never `DEFAULT`.
fn interface_color_scheme(dark: bool) -> i32 {
    if dark {
        INTERFACE_COLOR_SCHEME_DARK
    } else {
        INTERFACE_COLOR_SCHEME_LIGHT
    }
}

/// Applies the app's light/dark choice to GTK.
///
/// GTK 4.20 replaced the `gtk-application-prefer-dark-theme` boolean with the
/// `gtk-interface-color-scheme` enum and warns whenever the old property is
/// used. The enum type in the `gtk4` bindings is behind its `v4_20` feature,
/// which this crate cannot enable (builds must keep working on GTK 4.10/4.14),
/// so the property is set by name. `g_object_set` takes enums as `int`, and
/// `GtkInterfaceColorScheme` keeps `DARK` at 2 across versions.
fn set_gtk_color_scheme(gtk_settings: &GtkSettings, dark: bool) {
    if gtk_settings
        .find_property("gtk-interface-color-scheme")
        .is_some()
    {
        let scheme = interface_color_scheme(dark);

        unsafe {
            gtk::glib::gobject_ffi::g_object_set(
                gtk_settings.as_ptr().cast(),
                c"gtk-interface-color-scheme".as_ptr(),
                scheme,
                std::ptr::null::<std::ffi::c_void>(),
            );
        }
    } else {
        gtk_settings.set_property("gtk-application-prefer-dark-theme", dark);
    }
}

/// Browsing-data wipe with completion: receives a one-shot callback that
/// fires with success once the asynchronous wipe finishes.
pub type ClearBrowsingData = Rc<dyn Fn(Rc<dyn Fn(bool)>)>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserSettings {
    #[serde(default = "default_true")]
    pub dark_mode: bool,

    #[serde(default = "default_search_engine")]
    pub search_engine: String,

    #[serde(default = "default_true")]
    pub developer_tools: bool,

    #[serde(default = "default_true")]
    pub hardware_acceleration: bool,

    #[serde(default = "default_true")]
    pub tracking_prevention: bool,

    #[serde(default = "default_cookie_policy")]
    pub cookie_policy: String,

    /// Sites may read the clipboard after a user gesture without an
    /// allow/block prompt. On by default (the `Clipboard` prompt remains
    /// the fallback when this is turned off).
    #[serde(default = "default_true")]
    pub allow_clipboard_reads: bool,

    #[serde(default = "default_language")]
    pub language: String,

    /// Right-button drag gestures: left Back, right Forward, down Close tab,
    /// up Reload.
    #[serde(default = "default_true")]
    pub enable_mouse_gestures: bool,

    /// Suspend an inactive tab after this many minutes (`None` = never).
    #[serde(default = "default_auto_unload_minutes")]
    pub auto_unload_tabs_minutes: Option<u64>,

    /// Global soft memory budget in MiB (`None` = no limit), enforced by the
    /// memory governor (`browser::governor`) through background-tab
    /// suspension; see `ui::window` for the window-owned sampling loop.
    #[serde(default)]
    pub global_memory_limit_mb: Option<usize>,

    /// Default web page zoom (1.0 = 100%). Applied to new web pages and
    /// restored by Zoom Reset. Native `axys://` pages are never zoomed.
    #[serde(default = "default_zoom")]
    pub default_zoom: f64,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            dark_mode: true,
            search_engine: default_search_engine(),
            developer_tools: true,
            hardware_acceleration: true,
            tracking_prevention: true,
            cookie_policy: default_cookie_policy(),
            allow_clipboard_reads: true,
            language: default_language(),
            enable_mouse_gestures: true,
            auto_unload_tabs_minutes: default_auto_unload_minutes(),
            global_memory_limit_mb: None,
            default_zoom: default_zoom(),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub settings: Rc<RefCell<UserSettings>>,
    pub search: Rc<RefCell<SearchConfig>>,
    pub session: Session,
    pub css_provider: CssProvider,
    pub css_installed: Rc<Cell<bool>>,
    pub downloads: DownloadManager,
    pub history: HistoryManager,
    pub bookmarks: BookmarkManager,
    /// Remembered permission decisions. Only the backend that can ask a page
    /// for one keeps them (`browser::permissions`).
    #[cfg(target_os = "linux")]
    pub permissions: PermissionManager,
    language_listeners: LanguageListeners,
    settings_listeners: SettingsListeners,
}

/// The cookie policy as it will be stored, or `None` when the request changes
/// nothing. Only a real change may notify listeners: every window's
/// `settings_refresh` re-applies the policy to its own session, which is the
/// only way an already-open private window (with its own ephemeral session)
/// ever sees the change, and an unchanged policy must not rewrite the file or
/// make every window re-apply it.
fn cookie_policy_change(current: &str, requested: &str) -> Option<String> {
    let normalized = match requested {
        "always" | "never" => requested.to_string(),
        _ => "no-third-party".to_string(),
    };

    (normalized != current).then_some(normalized)
}

impl AppState {
    pub fn load(application: &Application) -> Rc<Self> {
        let mut settings = Self::load_user_settings();

        settings.language = i18n::normalize_locale(&settings.language).to_string();

        i18n::set_locale(&settings.language);

        // A hand-edited settings file could contain anything — normalize.
        let cookie_policy = std::mem::take(&mut settings.cookie_policy);

        settings.cookie_policy = match cookie_policy.as_str() {
            "always" | "never" => cookie_policy,
            _ => default_cookie_policy(),
        };

        let mut search = load_config();

        if !search.engines.contains_key(&settings.search_engine) {
            settings.search_engine = search.default_engine.clone();
        }

        search.default_engine = settings.search_engine.clone();

        let session = Session::persistent(settings.tracking_prevention);

        // The engine does not persist cookies by itself: point it at a SQLite
        // store inside the profile.
        let cookie_path = Self::cookie_path();

        if let Some(parent) = cookie_path.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            eprintln!("Failed to create cookie directory: {error}");
        }

        session.persist_cookies(&cookie_path);
        session.apply_cookie_policy(&settings.cookie_policy);

        let downloads = DownloadManager::new(application.clone());

        downloads.watch(&session);

        let history = HistoryManager::load();

        let bookmarks = BookmarkManager::load();

        #[cfg(target_os = "linux")]
        let permissions = PermissionManager::load();

        let state = Rc::new(Self {
            settings: Rc::new(RefCell::new(settings)),
            search: Rc::new(RefCell::new(search)),
            session,
            css_provider: CssProvider::new(),
            css_installed: Rc::new(Cell::new(false)),
            downloads,
            history,
            bookmarks,
            #[cfg(target_os = "linux")]
            permissions,
            language_listeners: Rc::new(RefCell::new(Vec::new())),
            settings_listeners: Rc::new(RefCell::new(Vec::new())),
        });

        state.apply_theme();

        state
    }

    fn config_path() -> PathBuf {
        crate::paths::config_dir().join("settings.toml")
    }

    fn cookie_path() -> PathBuf {
        crate::paths::config_dir().join("cookies.sqlite")
    }

    fn load_user_settings() -> UserSettings {
        Self::load_user_settings_from(&Self::config_path())
    }

    fn load_user_settings_from(path: &Path) -> UserSettings {
        let Ok(text) = fs::read_to_string(path) else {
            return UserSettings::default();
        };

        let mut settings: UserSettings = match toml::from_str(&text) {
            Ok(settings) => settings,
            Err(_) => {
                crate::paths::quarantine_corrupt(path);

                UserSettings::default()
            }
        };

        settings.language = i18n::normalize_locale(&settings.language).to_string();

        // Old profiles have no `default_zoom` (serde fills 1.0); a corrupt or
        // hand-edited value is validated here instead of at use time.
        settings.default_zoom = normalize_zoom(settings.default_zoom);

        settings
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let settings = self.settings.borrow();
        let text = toml::to_string_pretty(&*settings).map_err(std::io::Error::other)?;
        crate::paths::atomic_write(&path, &text)
    }

    /// Applies a settings edit only when it has been written successfully.
    /// On failure, restore the last persisted snapshot so callers and the UI
    /// never keep presenting an unsaved value as the active setting.
    fn commit_settings(&self, update: impl FnOnce(&mut UserSettings)) -> bool {
        let previous = self.settings.borrow().clone();
        update(&mut self.settings.borrow_mut());
        if *self.settings.borrow() == previous {
            return true;
        }

        if let Err(error) = self.save() {
            *self.settings.borrow_mut() = previous;
            eprintln!("Failed to save settings; reverted change: {error}");
            return false;
        }

        true
    }

    pub fn apply_theme(&self) {
        let dark = self.settings.borrow().dark_mode;

        if let Some(gtk_settings) = GtkSettings::default() {
            set_gtk_color_scheme(&gtk_settings, dark);
        }

        self.css_provider.load_from_data(&theme::stylesheet(dark));
    }

    pub fn subscribe_language(&self, callback: &Rc<dyn Fn()>) {
        let mut listeners = self.language_listeners.borrow_mut();

        // Drop dead entries eagerly: windows are opened and closed over a
        // long session, and this list only got pruned while notifying, so a
        // window closed right after opening could linger until the next
        // language change.
        register_listener(&mut listeners, callback);
    }

    pub fn subscribe_settings(&self, callback: &Rc<dyn Fn()>) {
        let mut listeners = self.settings_listeners.borrow_mut();

        register_listener(&mut listeners, callback);
    }

    fn notify_settings_changed(&self) {
        notify_listeners(&self.settings_listeners);
    }

    fn notify_language_changed(&self) {
        notify_listeners(&self.language_listeners);
    }

    pub fn set_search_engine(&self, engine: &str) -> bool {
        if !self.search.borrow().engines.contains_key(engine) {
            return false;
        }

        if !self.commit_settings(|settings| settings.search_engine = engine.to_string()) {
            return false;
        }

        self.search.borrow_mut().default_engine = engine.to_string();

        // Live-update subscribers (e.g. the address placeholder).
        self.notify_settings_changed();
        true
    }

    pub fn set_dark_mode(&self, dark: bool) -> bool {
        if !self.commit_settings(|settings| settings.dark_mode = dark) {
            return false;
        }

        self.apply_theme();
        true
    }

    pub fn set_developer_tools(&self, enabled: bool) -> bool {
        if !self.commit_settings(|settings| settings.developer_tools = enabled) {
            return false;
        }

        self.notify_settings_changed();
        true
    }

    /// Hardware acceleration for every open tab (applied live).
    pub fn set_hardware_acceleration(&self, enabled: bool) -> bool {
        if !self.commit_settings(|settings| settings.hardware_acceleration = enabled) {
            return false;
        }

        self.notify_settings_changed();
        true
    }

    pub fn set_tracking_prevention(&self, enabled: bool) -> bool {
        if !self.commit_settings(|settings| settings.tracking_prevention = enabled) {
            return false;
        }

        self.session.set_itp(enabled);

        // Already-open private windows own ephemeral sessions that the line
        // above cannot reach; their `settings_refresh` re-applies ITP.
        self.notify_settings_changed();
        true
    }

    /// Clipboard reads allowed without a per-site prompt (applied live: the
    /// permission handler reads the setting for every request).
    pub fn set_allow_clipboard_reads(&self, enabled: bool) -> bool {
        if !self.commit_settings(|settings| settings.allow_clipboard_reads = enabled) {
            return false;
        }

        self.notify_settings_changed();
        true
    }

    pub fn set_cookie_policy(&self, policy: &str) -> bool {
        let Some(normalized) = cookie_policy_change(&self.settings.borrow().cookie_policy, policy)
        else {
            return false;
        };

        if !self.commit_settings(|settings| settings.cookie_policy = normalized.clone()) {
            return false;
        }

        self.session.apply_cookie_policy(&normalized);

        // Every window's `settings_refresh` listener re-applies the policy to
        // its own session, which is the only way an already-open private
        // window (whose ephemeral session `set_cookie_policy` cannot reach)
        // ever sees the change.
        self.notify_settings_changed();
        true
    }

    /// Real "clear browsing data": history, all cookies, favicon cache,
    /// persistent website data (IndexedDB, local storage, DOM caches, …)
    /// and the HTTP disk cache. Open tabs are left alone (sites log out on
    /// next reload), and bookmarks and downloaded files are never touched.
    /// `on_done` fires once every step finished, reporting success only
    /// when ALL of them succeeded — including when a required manager is
    /// missing, because then nothing was really wiped (pass `None` to skip
    /// the report).
    /// It acts on the given `session`/`history` so a private window clears
    /// only its own ephemeral data (and never the profile's on-disk cache).
    /// Normal windows pass the profile session/history and `true`.
    pub fn clear_browsing_data(
        &self,
        session: &Session,
        history: &HistoryManager,
        wipe_disk_cache: bool,
        on_done: Option<Rc<dyn Fn(bool)>>,
    ) {
        let completion = Completion::new(on_done);

        // Setup token: keeps the aggregate open until every step below has
        // been registered, so a step finishing synchronously cannot report
        // success early.
        completion.begin();

        if let Err(error) = history.clear() {
            eprintln!("Failed to clear browsing history: {error}");
            completion.fail();
        }

        {
            completion.begin();

            let completion = completion.clone();

            session.clear_cookies(move |ok| {
                if !ok {
                    eprintln!("Cookies could not all be cleared");
                }

                completion.finish(ok);
            });
        }

        {
            // Everything else the sites persisted: IndexedDB, local storage,
            // DOM/ServiceWorker caches, … The HTTP disk cache directory is
            // wiped only after the engine finished, so the two never race.
            completion.begin();

            let completion = completion.clone();

            session.clear_site_data(move |ok| {
                let wiped = !wipe_disk_cache || wipe_dir(&crate::browser::engine::web_cache_dir());

                completion.finish(ok && wiped);
            });
        }

        // Release the setup token; reports now if everything already ended.
        completion.finish(true);

        // Safety net: a WebKit async step that never reports back must not
        // leave the settings page stuck on "Clearing…". Abort (not finish)
        // because more than one step may still be pending; `Completion`
        // reports exactly once, so late callbacks after this are harmless.
        let watchdog = completion.clone();

        gtk::glib::timeout_add_seconds_local_once(30, move || watchdog.abort());
    }

    /// Mouse gestures are read live by the window's gesture detector.
    pub fn set_mouse_gestures(&self, enabled: bool) -> bool {
        self.commit_settings(|settings| settings.enable_mouse_gestures = enabled)
    }

    /// `Some(0)` means "off", the same as `None`.
    pub fn set_auto_unload_tabs_minutes(&self, minutes: Option<u64>) -> bool {
        let normalized = minutes.filter(|minutes| *minutes > 0);

        self.commit_settings(|settings| settings.auto_unload_tabs_minutes = normalized)
    }

    /// `Some(0)` means "no limit", the same as `None`.
    pub fn set_global_memory_limit_mb(&self, limit: Option<usize>) -> bool {
        let normalized = limit.filter(|limit| *limit > 0);

        self.commit_settings(|settings| settings.global_memory_limit_mb = normalized)
    }

    /// Sets the default page zoom. Only supported factors are accepted;
    /// an unsupported value is rejected and changes nothing.
    pub fn set_default_zoom(&self, zoom: f64) -> bool {
        let Some(level) = supported_zoom(zoom) else {
            return false;
        };

        self.commit_settings(|settings| settings.default_zoom = level)
    }

    pub fn set_language(&self, language: &str) -> bool {
        let language = i18n::normalize_locale(language);

        if self.settings.borrow().language == language {
            return true;
        }

        if !self.commit_settings(|settings| settings.language = language.to_string()) {
            return false;
        }

        i18n::set_locale(language);
        self.notify_language_changed();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Rc<RefCell<Vec<bool>>>;

    fn recorder() -> (Log, DoneCallback) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let sink = log.clone();

        (log, Rc::new(move |ok| sink.borrow_mut().push(ok)))
    }

    #[test]
    fn completion_reports_success_once_after_all_steps() {
        let (log, callback) = recorder();
        let completion = Completion::new(Some(callback));

        completion.begin(); // setup token
        completion.begin();
        completion.begin();

        completion.finish(true);
        completion.finish(true);
        assert!(log.borrow().is_empty(), "must wait for every step");

        completion.finish(true); // releases the setup token
        assert_eq!(*log.borrow(), vec![true]);

        completion.begin();
        completion.finish(true);
        assert_eq!(log.borrow().len(), 1, "callback is one-shot");
    }

    #[test]
    fn completion_abort_reports_failure_once_with_pending_steps() {
        let (log, callback) = recorder();
        let completion = Completion::new(Some(callback));

        completion.begin();
        completion.begin();

        completion.abort();
        assert_eq!(*log.borrow(), vec![false]);

        completion.finish(true);
        completion.finish(true);
        assert_eq!(log.borrow().len(), 1, "late steps must not report again");
    }

    #[test]
    fn completion_reports_failure_if_any_step_fails() {
        let (log, callback) = recorder();
        let completion = Completion::new(Some(callback));

        completion.begin();
        completion.begin();
        completion.fail(); // e.g. a missing WebsiteDataManager
        completion.finish(true);
        completion.finish(true);

        assert_eq!(*log.borrow(), vec![false]);
    }

    #[test]
    fn completion_with_only_the_setup_token_reports_success() {
        let (log, callback) = recorder();
        let completion = Completion::new(Some(callback));

        completion.begin();
        completion.finish(true);

        assert_eq!(*log.borrow(), vec![true]);
    }

    #[test]
    fn wipe_dir_empties_and_recreates() {
        let dir = std::env::temp_dir().join("axys-wipe-dir-test");

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/file"), "x").unwrap();

        assert!(wipe_dir(&dir));
        assert!(dir.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&dir);

        assert!(wipe_dir(&dir), "missing dir counts as clean");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_settings_defaults_are_stable() {
        let settings = UserSettings::default();

        assert!(settings.dark_mode);
        assert_eq!(settings.search_engine, "brave");
        assert!(settings.developer_tools);
        assert!(settings.hardware_acceleration);
        assert!(settings.tracking_prevention);
        assert_eq!(settings.cookie_policy, "no-third-party");
        assert!(settings.allow_clipboard_reads);
        assert_eq!(settings.language, "en");
        assert!(settings.enable_mouse_gestures);
        assert_eq!(settings.auto_unload_tabs_minutes, Some(15));
        assert_eq!(settings.global_memory_limit_mb, None);
        assert_eq!(settings.default_zoom, 1.0);
    }

    #[test]
    fn partial_settings_file_fills_in_defaults() {
        let settings: UserSettings =
            toml::from_str("dark_mode = false\nlanguage = \"es-ES\"").unwrap();

        assert!(!settings.dark_mode);
        assert_eq!(settings.language, "es-ES");

        // Anything omitted must come from the defaults, not from `false`/"".
        assert!(settings.developer_tools);
        assert!(settings.hardware_acceleration);
        assert!(settings.tracking_prevention);
        assert_eq!(settings.search_engine, "brave");
        assert_eq!(settings.cookie_policy, "no-third-party");
        assert!(settings.allow_clipboard_reads);
        assert!(settings.enable_mouse_gestures);
        assert_eq!(settings.auto_unload_tabs_minutes, Some(15));
        assert_eq!(settings.global_memory_limit_mb, None);
        assert_eq!(settings.default_zoom, 1.0);
    }

    #[test]
    fn zoom_levels_normalize_to_supported_factors_and_default_to_100_percent() {
        assert_eq!(normalize_zoom(1.0), 1.0);
        assert_eq!(normalize_zoom(1.25), 1.25);
        assert_eq!(normalize_zoom(0.5), 1.0);
        assert_eq!(normalize_zoom(f64::NAN), 1.0);
        assert_eq!(normalize_zoom(3.0), 1.0);
        assert_eq!(default_zoom(), 1.0);
        assert_eq!(ZOOM_LEVELS[2], 1.0);
    }

    #[test]
    fn every_supported_zoom_is_accepted_and_other_values_are_rejected() {
        for level in ZOOM_LEVELS {
            assert_eq!(supported_zoom(level), Some(level), "{level}");
        }

        for rejected in [
            0.0,
            -1.0,
            0.5,
            0.8,
            0.95,
            1.15,
            1.3,
            2.5,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(supported_zoom(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn old_settings_without_zoom_keep_their_values_and_default_to_100_percent() {
        let dir =
            std::env::temp_dir().join(format!("axys-settings-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("settings.toml");

        std::fs::write(
            &path,
            "dark_mode = false\nlanguage = \"es\"\nsearch_engine = \"ddg\"\n",
        )
        .unwrap();

        let settings = AppState::load_user_settings_from(&path);

        assert!(!settings.dark_mode);
        assert_eq!(settings.language, "es");
        assert_eq!(settings.search_engine, "ddg");
        assert_eq!(settings.default_zoom, 1.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_zoom_in_settings_recovers_to_100_percent_and_keeps_other_values() {
        let dir = std::env::temp_dir().join(format!("axys-settings-zoom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("settings.toml");

        for corrupt in ["3.0", "nan", "-2.0", "0.5"] {
            std::fs::write(
                &path,
                format!("dark_mode = false\nlanguage = \"es\"\ndefault_zoom = {corrupt}\n"),
            )
            .unwrap();

            let settings = AppState::load_user_settings_from(&path);

            assert_eq!(settings.default_zoom, 1.0, "{corrupt}");
            assert!(!settings.dark_mode, "{corrupt}");
            assert_eq!(settings.language, "es", "{corrupt}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_settings_file_is_all_defaults() {
        let settings: UserSettings = toml::from_str("").unwrap();
        let defaults = UserSettings::default();

        assert_eq!(settings.dark_mode, defaults.dark_mode);
        assert_eq!(settings.search_engine, defaults.search_engine);
        assert_eq!(settings.cookie_policy, defaults.cookie_policy);
        assert_eq!(settings.language, defaults.language);
    }

    #[test]
    fn every_live_settings_listener_is_notified_once() {
        let buttons = Rc::new(RefCell::new(Vec::<bool>::new()));
        let mut listeners: Vec<SettingsListener> = Vec::new();
        // A window keeps its own strong reference: `subscribe` only stores a
        // weak one, so without it the listener would be pruned as dead.
        let mut owners: Vec<Rc<dyn Fn()>> = Vec::new();

        for index in 0..2 {
            let sink = buttons.clone();
            let listener: Rc<dyn Fn()> = Rc::new(move || sink.borrow_mut().push(index == 0));

            register_listener(&mut listeners, &listener);
            owners.push(listener);
        }

        let registry = RefCell::new(listeners);

        notify_listeners(&registry);

        assert_eq!(registry.borrow().len(), 2);
        assert_eq!(
            *buttons.borrow(),
            vec![true, false],
            "each listener runs exactly once"
        );
    }

    #[test]
    fn dead_listeners_are_dropped_and_never_called() {
        let calls = Rc::new(RefCell::new(0usize));
        let sink = calls.clone();
        let mut listeners: Vec<SettingsListener> = Vec::new();

        {
            // Scoped so the only strong reference dies with the block.
            let transient: Rc<dyn Fn()> = Rc::new(move || *sink.borrow_mut() += 1);

            register_listener(&mut listeners, &transient);
        }

        assert_eq!(listeners.len(), 1);

        let counter = Rc::new(RefCell::new(0usize));
        let increment = counter.clone();

        let listener: Rc<dyn Fn()> = Rc::new(move || *increment.borrow_mut() += 1);

        register_listener(&mut listeners, &listener);

        let registry = RefCell::new(listeners);

        notify_listeners(&registry);

        assert_eq!(*counter.borrow(), 1, "the live listener still runs");
        assert_eq!(*calls.borrow(), 0, "a dead listener is never called");
        assert_eq!(registry.borrow().len(), 1, "notify prunes the dead entry");
    }

    #[test]
    fn a_settings_notification_may_register_another_listener() {
        // `notify_listeners` must not hold the `RefCell` borrow while calling
        // out: a window that subscribes from inside its own callback would
        // otherwise panic.
        let calls = Rc::new(RefCell::new(0usize));
        let counter = calls.clone();
        let listeners = Rc::new(RefCell::new(Vec::<SettingsListener>::new()));
        let registry = listeners.clone();

        let subscriber: Rc<dyn Fn()> = {
            let registry = registry.clone();

            Rc::new(move || {
                *counter.borrow_mut() += 1;

                let added: Rc<dyn Fn()> = Rc::new(|| ());

                register_listener(&mut registry.borrow_mut(), &added);
            })
        };

        register_listener(&mut listeners.borrow_mut(), &subscriber);

        notify_listeners(&listeners);

        assert_eq!(
            *calls.borrow(),
            1,
            "the callback ran without a borrow panic"
        );
    }

    #[test]
    fn a_cookie_policy_change_is_normalized_and_reported_once() {
        assert_eq!(
            cookie_policy_change("no-third-party", "always").as_deref(),
            Some("always")
        );
        assert_eq!(
            cookie_policy_change("no-third-party", "never").as_deref(),
            Some("never")
        );

        // Unknown values fall back to the default instead of being stored raw.
        assert_eq!(
            cookie_policy_change("always", "sometimes").as_deref(),
            Some("no-third-party")
        );

        // Nothing changed: no save, and no notification for the windows to
        // act on (this is what stops a private window re-applying for nothing).
        assert_eq!(cookie_policy_change("always", "always"), None);
        assert_eq!(cookie_policy_change("no-third-party", "sometimes"), None);
    }

    #[test]
    fn the_light_colour_scheme_is_explicit_and_never_default() {
        // DEFAULT (1) follows the system: on a dark host WebKit kept telling
        // pages that the preferred scheme was dark, so a site never switched
        // back when the browser did.
        assert_eq!(super::interface_color_scheme(true), 2, "DARK");
        assert_eq!(super::interface_color_scheme(false), 3, "LIGHT");
    }

    #[test]
    fn malformed_settings_are_backed_up_before_defaults_are_used() {
        let dir =
            std::env::temp_dir().join(format!("axys-settings-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("settings.toml");

        std::fs::write(&path, "dark_mode = [oops").unwrap();

        let _ = AppState::load_user_settings_from(&path);

        assert!(!path.exists());

        let backup = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.toml.corrupt-")
            })
            .expect("the corrupt settings must be preserved");

        assert_eq!(
            std::fs::read_to_string(backup.path()).unwrap(),
            "dark_mode = [oops"
        );
        // Mode bits exist on Unix only; on Windows the profile's ACL is the
        // equivalent guarantee and there is nothing to assert.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(
                std::fs::metadata(backup.path())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
