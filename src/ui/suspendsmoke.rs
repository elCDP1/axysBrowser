//! Test-only suspend/reactivate self-test (`AXYS_SUSPEND_SMOKE=1`, driven by
//! `.github/suspend-smoke.sh` on Linux and `.github/suspend-smoke-windows.sh`
//! on Windows). Never active in normal use.
//!
//! The harness serves three local pages through `AXYS_SUSPEND_SMOKE_BASE`:
//! it navigates a tab through A, B and C, changes its zoom, opens a second
//! tab so the first can be suspended, and checks that suspending keeps the
//! URL and history and that reactivating restores the URL, title, zoom and
//! history. It then walks Back to B, Back to A, Forward to B and Forward to C
//! and repeats suspend/reactivate once, so a repeated cycle cannot regress.
//!
//! It only reports facts as `SUSPEND_SMOKE_*` lines on stderr; the pass/fail
//! decision lives in the shell scripts.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use crate::browser::engine::View;
use crate::browser::tabs::{NewTabCallback, Tab};

const A_TITLE: &str = "axys-suspend-a";
const B_TITLE: &str = "axys-suspend-b";
const C_TITLE: &str = "axys-suspend-c";

const SETTLE: Duration = Duration::from_millis(250);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// Known scroll offset (CSS pixels) applied to the tall test pages.
const SCROLL_TARGET: f64 = 400.0;

/// A non-default zoom level, small enough to be representable on both engines
/// and different enough from 1.0 that a lost zoom is visible.
const TEST_ZOOM: f64 = 1.25;

pub struct SmokeContext {
    pub tabs: Rc<RefCell<Vec<Tab>>>,
    pub new_tab: NewTabCallback,
    pub select_tab: Rc<dyn Fn(usize)>,
    pub navigate_tab: Rc<dyn Fn(usize, String)>,
    pub go_back: Rc<dyn Fn()>,
    pub go_forward: Rc<dyn Fn()>,
    pub suspend_tab: Rc<dyn Fn(usize)>,
    pub reactivate_tab: Rc<dyn Fn(usize)>,
    pub close_tab: Rc<dyn Fn(usize)>,
    pub close_window: Rc<dyn Fn()>,
    /// Sets the persistent default page zoom (used by the Reset check).
    pub set_default_zoom: Rc<dyn Fn(f64)>,
    pub zoom_in: Rc<dyn Fn()>,
    pub zoom_out: Rc<dyn Fn()>,
    pub zoom_reset: Rc<dyn Fn()>,
    pub app: gtk::Application,
}

async fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let start = Instant::now();

    loop {
        if condition() {
            return true;
        }

        if start.elapsed() >= timeout {
            return false;
        }

        glib::timeout_future(Duration::from_millis(100)).await;
    }
}

fn page_url(base: &str, file: &str) -> String {
    format!("{base}{file}")
}

fn view_of(tabs: &Rc<RefCell<Vec<Tab>>>, id: usize) -> Option<View> {
    tabs.borrow()
        .iter()
        .find(|tab| tab.id == id)
        .and_then(|tab| tab.web_view.clone())
}

fn scroll_position_of(view: &View, done: impl FnOnce(f64, f64) + 'static) {
    view.scroll_position(done);
}

/// Asks the page for its devicePixelRatio, retrying briefly until script
/// answers. Page zoom changes this value, so it proves real content scaling.
async fn device_pixel_ratio_of(view: &View) -> f64 {
    type Sink = Rc<RefCell<Option<f64>>>;

    for _ in 0..30 {
        let slot: Sink = Rc::new(RefCell::new(None));
        let sink = slot.clone();

        view.device_pixel_ratio(move |ratio| {
            *sink.borrow_mut() = Some(ratio);
        });

        if wait_until(Duration::from_millis(600), || slot.borrow().is_some()).await {
            let ratio = slot.borrow().unwrap_or(0.0);

            if ratio > 0.0 {
                return ratio;
            }
        }

        glib::timeout_future(Duration::from_millis(100)).await;
    }

    0.0
}

fn scroll_view_to(view: &View, x: f64, y: f64) {
    view.scroll_to(x, y);
}

async fn read_scroll(tabs: &Rc<RefCell<Vec<Tab>>>, id: usize) -> Option<f64> {
    let view = view_of(tabs, id)?;
    let result: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    let slot = result.clone();

    scroll_position_of(&view, move |_x, y| slot.set(Some(y)));

    for _ in 0..20 {
        if let Some(y) = result.get() {
            return Some(y);
        }

        glib::timeout_future(Duration::from_millis(50)).await;
    }

    None
}

async fn wait_scroll_near(
    tabs: &Rc<RefCell<Vec<Tab>>>,
    id: usize,
    want: f64,
    tolerance: f64,
) -> Option<f64> {
    let start = Instant::now();
    let mut last = None;

    loop {
        if let Some(y) = read_scroll(tabs, id).await {
            last = Some(y);

            if (y - want).abs() <= tolerance {
                return last;
            }
        }

        if start.elapsed() >= LOAD_TIMEOUT {
            return last;
        }

        glib::timeout_future(Duration::from_millis(100)).await;
    }
}

fn tab_loaded(tabs: &Rc<RefCell<Vec<Tab>>>, id: usize, url: &str, title: &str) -> bool {
    let tabs = tabs.borrow();

    let Some(tab) = tabs.iter().find(|tab| tab.id == id) else {
        return false;
    };

    if tab.is_suspended {
        return false;
    }

    let Some(view) = tab.web_view.as_ref() else {
        return false;
    };

    !view.is_loading()
        && tab.title == title
        && tab.uri == url
        && view.uri().as_deref() == Some(url)
        && view.title().as_deref() == Some(title)
}

async fn wait_loaded(tabs: &Rc<RefCell<Vec<Tab>>>, id: usize, url: &str, title: &str) -> bool {
    wait_until(LOAD_TIMEOUT, || tab_loaded(tabs, id, url, title)).await
}

fn ends_with_pages(history: &[String], a: &str, b: &str, c: &str) -> bool {
    let len = history.len();

    len >= 3 && history[len - 3] == a && history[len - 2] == b && history[len - 1] == c
}

fn abort(ctx: &SmokeContext, phase: &str) {
    eprintln!("SUSPEND_SMOKE_ERROR phase={phase}");
    eprintln!("SUSPEND_SMOKE_DONE");
    ctx.app.quit();
}

fn report_navigation(
    ctx: &SmokeContext,
    phase: &str,
    id: usize,
    expected_url: &str,
    expected_title: &str,
) -> bool {
    let (url, view_url, title, history_len, history_index, back, forward) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == id) else {
            eprintln!("SUSPEND_SMOKE_ERROR phase={phase}");
            return false;
        };

        let view = tab.web_view.as_ref();
        let view_url = view.and_then(|view| view.uri()).unwrap_or_default();
        let title = view.and_then(|view| view.title()).unwrap_or_default();

        (
            tab.uri.clone(),
            view_url,
            title,
            tab.history.len(),
            tab.history_index,
            tab.can_go_back(),
            tab.can_go_forward(),
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase={phase} url={url} view_url={view_url} title={title} \
         want={expected_url} want_title={expected_title} history={history_len} \
         index={history_index} back={} forward={}",
        usize::from(back),
        usize::from(forward)
    );

    true
}

async fn run(ctx: SmokeContext, base: String) {
    let a_url = page_url(&base, "a.html");
    let b_url = page_url(&base, "b.html");
    let c_url = page_url(&base, "c.html");

    glib::timeout_future(SETTLE).await;

    let first = {
        let tabs = ctx.tabs.borrow();

        tabs.first().map(|tab| tab.id)
    };

    let Some(first) = first else {
        abort(&ctx, "initial_tab");
        return;
    };

    (ctx.navigate_tab)(first, a_url.clone());

    if !wait_loaded(&ctx.tabs, first, &a_url, A_TITLE).await {
        abort(&ctx, "load_a");
        return;
    }

    (ctx.navigate_tab)(first, b_url.clone());

    if !wait_loaded(&ctx.tabs, first, &b_url, B_TITLE).await {
        abort(&ctx, "load_b");
        return;
    }

    (ctx.navigate_tab)(first, c_url.clone());

    if !wait_loaded(&ctx.tabs, first, &c_url, C_TITLE).await {
        abort(&ctx, "load_c");
        return;
    }

    // Fresh profile: the first tab must start at exactly 100% zoom, and the
    // page's devicePixelRatio must reflect it.
    let initial_zoom = view_of(&ctx.tabs, first)
        .map(|view| view.zoom_level())
        .unwrap_or(0.0);
    let initial_dpr = match view_of(&ctx.tabs, first) {
        Some(view) => device_pixel_ratio_of(&view).await,
        None => 0.0,
    };

    eprintln!("SUSPEND_SMOKE_PHASE phase=initial zoom={initial_zoom:.3} dpr={initial_dpr:.3}");

    // Reset (Ctrl+0 / menu Reset) restores the configured default zoom, not
    // a hard-coded 100%.
    (ctx.set_default_zoom)(1.1);
    (ctx.zoom_reset)();
    glib::timeout_future(SETTLE).await;

    let reset_zoom = view_of(&ctx.tabs, first)
        .map(|view| view.zoom_level())
        .unwrap_or(0.0);
    let reset_dpr = match view_of(&ctx.tabs, first) {
        Some(view) => device_pixel_ratio_of(&view).await,
        None => 0.0,
    };

    eprintln!("SUSPEND_SMOKE_PHASE phase=reset zoom={reset_zoom:.3} dpr={reset_dpr:.3}");

    (ctx.zoom_in)();
    glib::timeout_future(SETTLE).await;
    let in_zoom = view_of(&ctx.tabs, first)
        .map(|view| view.zoom_level())
        .unwrap_or(0.0);
    eprintln!("SUSPEND_SMOKE_PHASE phase=zoom_in zoom={in_zoom:.3}");

    (ctx.zoom_out)();
    glib::timeout_future(SETTLE).await;
    let out_zoom = view_of(&ctx.tabs, first)
        .map(|view| view.zoom_level())
        .unwrap_or(0.0);
    eprintln!("SUSPEND_SMOKE_PHASE phase=zoom_out zoom={out_zoom:.3}");

    (ctx.set_default_zoom)(1.0);
    (ctx.zoom_reset)();
    glib::timeout_future(SETTLE).await;
    let reset_default_zoom = view_of(&ctx.tabs, first)
        .map(|view| view.zoom_level())
        .unwrap_or(0.0);
    eprintln!("SUSPEND_SMOKE_PHASE phase=reset_default zoom={reset_default_zoom:.3}");

    // Give the tab a non-default zoom before suspending it.
    if let Some(view) = view_of(&ctx.tabs, first) {
        view.set_zoom_level(TEST_ZOOM);
    }

    glib::timeout_future(SETTLE).await;

    let before_dpr = match view_of(&ctx.tabs, first) {
        Some(view) => device_pixel_ratio_of(&view).await,
        None => 0.0,
    };

    if let Some(view) = view_of(&ctx.tabs, first) {
        scroll_view_to(&view, 0.0, SCROLL_TARGET);
    }

    let before_scroll = wait_scroll_near(&ctx.tabs, first, SCROLL_TARGET, 4.0)
        .await
        .unwrap_or(0.0);

    let (
        before_uri,
        before_history,
        before_index,
        before_back,
        before_forward,
        before_zoom,
        before_contains_abc,
    ) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == first) else {
            abort(&ctx, "snapshot");
            return;
        };

        let zoom = tab
            .web_view
            .as_ref()
            .map(|view| view.zoom_level())
            .unwrap_or(0.0);

        (
            tab.uri.clone(),
            tab.history.clone(),
            tab.history_index,
            tab.can_go_back(),
            tab.can_go_forward(),
            zoom,
            ends_with_pages(&tab.history, &a_url, &b_url, &c_url),
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=loaded url={before_uri} view_url={before_uri} \
         title={C_TITLE} want={c_url} want_title={C_TITLE} history={} index={before_index} \
         back={} forward={} contains_abc={} zoom={before_zoom:.3} dpr={before_dpr:.3} scroll={before_scroll:.1}",
        before_history.len(),
        usize::from(before_back),
        usize::from(before_forward),
        usize::from(before_contains_abc)
    );

    // Open a second tab so the first one is inactive and can be suspended.
    let second = (ctx.new_tab)(Some("axys://newtab"));

    if !wait_until(LOAD_TIMEOUT, || {
        ctx.tabs.borrow().iter().any(|tab| tab.id == second)
    })
    .await
    {
        abort(&ctx, "second_tab");
        return;
    }

    // An active tab is protected: asking to suspend it must leave it alive.
    (ctx.suspend_tab)(second);

    let active_untouched = ctx
        .tabs
        .borrow()
        .iter()
        .find(|tab| tab.id == second)
        .is_some_and(|tab| !tab.is_suspended && tab.web_view.is_some());

    if !active_untouched {
        abort(&ctx, "active_protected");
        return;
    }

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=protected active_untouched={}",
        usize::from(active_untouched)
    );

    (ctx.suspend_tab)(first);

    if !wait_until(Duration::from_secs(5), || {
        ctx.tabs
            .borrow()
            .iter()
            .any(|tab| tab.id == first && tab.scroll_ready && tab.scroll_y > 0.0)
    })
    .await
    {
        abort(&ctx, "suspend_scroll");
        return;
    }

    // Suspending an already suspended tab is a no-op.
    (ctx.suspend_tab)(first);

    let (
        suspended,
        view_present,
        placeholder,
        suspended_uri,
        suspended_history_len,
        suspended_index,
        suspended_zoom,
        suspended_scroll,
    ) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == first) else {
            abort(&ctx, "suspend");
            return;
        };

        let placeholder = tab.content.child_by_name("suspended").is_some()
            && tab.content.visible_child_name().as_deref() == Some("suspended");

        (
            tab.is_suspended,
            tab.web_view.is_some(),
            placeholder,
            tab.uri.clone(),
            tab.history.len(),
            tab.history_index,
            tab.zoom_level,
            tab.scroll_y,
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=suspended suspended={} view_present={} placeholder={} \
         url={suspended_uri} history={suspended_history_len} index={suspended_index} \
         zoom={suspended_zoom:.3} scroll={suspended_scroll:.1}",
        usize::from(suspended),
        usize::from(view_present),
        usize::from(placeholder)
    );

    (ctx.reactivate_tab)(first);

    if !wait_loaded(&ctx.tabs, first, &c_url, C_TITLE).await {
        abort(&ctx, "reactivate_load");
        return;
    }

    let reactivated_scroll = wait_scroll_near(&ctx.tabs, first, before_scroll, 8.0)
        .await
        .unwrap_or(0.0);

    let (
        reactivated_suspended,
        reactivated_view_present,
        reactivated_uri,
        reactivated_view_uri,
        reactivated_title,
        reactivated_history_len,
        reactivated_index,
        reactivated_back,
        reactivated_forward,
        reactivated_zoom,
        reactivated_contains_abc,
    ) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == first) else {
            abort(&ctx, "reactivated");
            return;
        };

        let view = tab.web_view.as_ref();

        (
            tab.is_suspended,
            tab.web_view.is_some(),
            tab.uri.clone(),
            view.and_then(|view| view.uri()).unwrap_or_default(),
            view.and_then(|view| view.title()).unwrap_or_default(),
            tab.history.len(),
            tab.history_index,
            tab.can_go_back(),
            tab.can_go_forward(),
            view.map(|view| view.zoom_level()).unwrap_or(0.0),
            ends_with_pages(&tab.history, &a_url, &b_url, &c_url),
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=reactivated suspended={} view_present={} \
         url={reactivated_uri} view_url={reactivated_view_uri} title={reactivated_title} \
         want={c_url} want_title={C_TITLE} history={reactivated_history_len} \
         index={reactivated_index} back={} forward={} contains_abc={} zoom={reactivated_zoom:.3} \
         scroll={reactivated_scroll:.1}",
        usize::from(reactivated_suspended),
        usize::from(reactivated_view_present),
        usize::from(reactivated_back),
        usize::from(reactivated_forward),
        usize::from(reactivated_contains_abc)
    );

    // Walk the restored history in the active tab.
    (ctx.select_tab)(first);
    (ctx.go_back)();

    if !wait_loaded(&ctx.tabs, first, &b_url, B_TITLE).await {
        abort(&ctx, "back_to_b");
        return;
    }

    if !report_navigation(&ctx, "back", first, &b_url, B_TITLE) {
        abort(&ctx, "back_report");
        return;
    }

    (ctx.go_back)();

    if !wait_loaded(&ctx.tabs, first, &a_url, A_TITLE).await {
        abort(&ctx, "back_to_a");
        return;
    }

    if !report_navigation(&ctx, "back2", first, &a_url, A_TITLE) {
        abort(&ctx, "back2_report");
        return;
    }

    (ctx.go_forward)();

    if !wait_loaded(&ctx.tabs, first, &b_url, B_TITLE).await {
        abort(&ctx, "forward_to_b");
        return;
    }

    if !report_navigation(&ctx, "forward", first, &b_url, B_TITLE) {
        abort(&ctx, "forward_report");
        return;
    }

    (ctx.go_forward)();

    if !wait_loaded(&ctx.tabs, first, &c_url, C_TITLE).await {
        abort(&ctx, "forward_to_c");
        return;
    }

    if !report_navigation(&ctx, "forward2", first, &c_url, C_TITLE) {
        abort(&ctx, "forward2_report");
        return;
    }

    // Repeat the cycle: scroll again, switch away, suspend, reactivate and
    // check again.
    if let Some(view) = view_of(&ctx.tabs, first) {
        scroll_view_to(&view, 0.0, SCROLL_TARGET);
    }

    if wait_scroll_near(&ctx.tabs, first, SCROLL_TARGET, 4.0)
        .await
        .is_none()
    {
        abort(&ctx, "scroll2");
        return;
    }

    (ctx.select_tab)(second);
    (ctx.suspend_tab)(first);

    if !wait_until(Duration::from_secs(5), || {
        ctx.tabs
            .borrow()
            .iter()
            .any(|tab| tab.id == first && tab.scroll_ready && tab.scroll_y > 0.0)
    })
    .await
    {
        abort(&ctx, "suspend2_scroll");
        return;
    }

    let (suspended2, view_present2, placeholder2, uri2, history2, index2, zoom2, scroll2) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == first) else {
            abort(&ctx, "suspend2");
            return;
        };

        let placeholder = tab.content.child_by_name("suspended").is_some()
            && tab.content.visible_child_name().as_deref() == Some("suspended");

        (
            tab.is_suspended,
            tab.web_view.is_some(),
            placeholder,
            tab.uri.clone(),
            tab.history.len(),
            tab.history_index,
            tab.zoom_level,
            tab.scroll_y,
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=suspended2 suspended={} view_present={} placeholder={} \
         url={uri2} history={history2} index={index2} zoom={zoom2:.3} scroll={scroll2:.1}",
        usize::from(suspended2),
        usize::from(view_present2),
        usize::from(placeholder2)
    );

    (ctx.reactivate_tab)(first);

    if !wait_loaded(&ctx.tabs, first, &c_url, C_TITLE).await {
        if let Some(tab) = ctx.tabs.borrow().iter().find(|tab| tab.id == first) {
            let view = tab.web_view.as_ref();
            eprintln!(
                "SUSPEND_SMOKE_DEBUG phase=reactivate2_load suspended={} uri={} tab_title={:?} view_uri={:?} view_title={:?} loading={:?} restore={:?}",
                usize::from(tab.is_suspended),
                tab.uri,
                tab.title,
                view.and_then(|v| v.uri()),
                view.and_then(|v| v.title()),
                view.map(|v| v.is_loading()),
                tab.restore_scroll,
            );
        }
        abort(&ctx, "reactivate2_load");
        return;
    }

    let reactivated2_scroll = wait_scroll_near(&ctx.tabs, first, before_scroll, 8.0)
        .await
        .unwrap_or(0.0);

    let (suspended3, view_present3, uri3, view_uri3, title3, history3, index3, zoom3) = {
        let tabs = ctx.tabs.borrow();

        let Some(tab) = tabs.iter().find(|tab| tab.id == first) else {
            abort(&ctx, "reactivated2");
            return;
        };

        let view = tab.web_view.as_ref();

        (
            tab.is_suspended,
            tab.web_view.is_some(),
            tab.uri.clone(),
            view.and_then(|view| view.uri()).unwrap_or_default(),
            view.and_then(|view| view.title()).unwrap_or_default(),
            tab.history.len(),
            tab.history_index,
            view.map(|view| view.zoom_level()).unwrap_or(0.0),
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=reactivated2 suspended={} view_present={} url={uri3} \
         view_url={view_uri3} title={title3} want={c_url} want_title={C_TITLE} \
         history={history3} index={index3} zoom={zoom3:.3} scroll={reactivated2_scroll:.1}",
        usize::from(suspended3),
        usize::from(view_present3)
    );

    // Close the restored tab, then the window, and check that no view is
    // retained by the window after it closes.
    (ctx.close_tab)(first);

    let first_gone = !ctx.tabs.borrow().iter().any(|tab| tab.id == first);

    (ctx.close_window)();

    let (remaining_tabs, remaining_views) = {
        let tabs = ctx.tabs.borrow();

        (
            tabs.len(),
            tabs.iter().filter(|tab| tab.web_view.is_some()).count(),
        )
    };

    eprintln!(
        "SUSPEND_SMOKE_PHASE phase=closed first_gone={} tabs={remaining_tabs} views={remaining_views}",
        usize::from(first_gone)
    );

    eprintln!("SUSPEND_SMOKE_DONE");

    ctx.app.quit();
}

/// Starts the self-test when `AXYS_SUSPEND_SMOKE` is set.
pub fn start_if_requested(ctx: SmokeContext) {
    if std::env::var("AXYS_SUSPEND_SMOKE").is_err() {
        return;
    }

    let Ok(mut base) = std::env::var("AXYS_SUSPEND_SMOKE_BASE") else {
        eprintln!("SUSPEND_SMOKE_ERROR phase=env");
        eprintln!("SUSPEND_SMOKE_DONE");
        ctx.app.quit();
        return;
    };

    if !base.ends_with('/') {
        base.push('/');
    }

    glib::MainContext::default().spawn_local(run(ctx, base));
}
