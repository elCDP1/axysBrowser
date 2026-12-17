//! Test-only rest-memory self-test (`AXYS_REST_SMOKE=1`, driven by the rest
//! smokes in `.github/`). Never active in normal use.
//!
//! The ladder opens nothing but the native internal page `axys://resources`:
//! first the idle browser (the initial tab), then 1, 5, 10 and 20 tabs in
//! total. Each rung sleeps long enough for layouts, timers and engine
//! bookkeeping to settle, then reports the whole tree's memory (PSS on Linux,
//! private commit on Windows) and the number of running web processes.
//!
//! It only reports raw facts as `REST_SMOKE_*` lines on stderr; the pass /
//! fail decision, and the platform's thresholds, live in the shell scripts.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use super::memprobe;
use crate::browser::tabs::{NewTabCallback, Tab};

/// Tab counts in the ladder: the initial tab is the idle baseline, then the
/// browser is walked up to each of these totals.
const LADDER: [usize; 4] = [1, 5, 10, 20];

const SETTLE: Duration = Duration::from_secs(2);
const LOAD_TIMEOUT: Duration = Duration::from_secs(15);

pub struct SmokeContext {
    pub tabs: Rc<RefCell<Vec<Tab>>>,
    pub new_tab: NewTabCallback,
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

async fn run(ctx: SmokeContext) {
    glib::timeout_future(SETTLE).await;

    if !wait_until(LOAD_TIMEOUT, || !ctx.tabs.borrow().is_empty()).await {
        eprintln!("REST_SMOKE_ERROR no initial tab");
        ctx.app.quit();
        return;
    }

    glib::timeout_future(SETTLE).await;

    let (idle_kb, idle_pids) = memprobe::tree_snapshot();

    eprintln!(
        "REST_SMOKE_IDLE tabs={} kb={idle_kb} web={}",
        ctx.tabs.borrow().len(),
        idle_pids.len()
    );

    for target in LADDER {
        while ctx.tabs.borrow().len() < target {
            (ctx.new_tab)(Some("axys://resources"));
        }

        let opened = wait_until(LOAD_TIMEOUT, || ctx.tabs.borrow().len() >= target).await;

        glib::timeout_future(SETTLE).await;

        let (kb, pids) = memprobe::tree_snapshot();

        eprintln!(
            "REST_SMOKE_TABS target={target} tabs={} opened={} kb={kb} web={}",
            ctx.tabs.borrow().len(),
            usize::from(opened),
            pids.len()
        );
    }

    eprintln!("REST_SMOKE_DONE");

    ctx.app.quit();
}

/// Starts the self-test when `AXYS_REST_SMOKE` is set.
pub fn start_if_requested(ctx: SmokeContext) {
    if std::env::var("AXYS_REST_SMOKE").is_err() {
        return;
    }

    glib::MainContext::default().spawn_local(run(ctx));
}
