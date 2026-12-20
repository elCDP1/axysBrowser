use gtk::glib;
use gtk::glib::object::Cast;
use gtk::glib::translate::{FromGlibPtrFull as _, IntoGlib, ToGlibPtr as _};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use webkit6::{
    AuthenticationRequest, HardwareAccelerationPolicy, LoadEvent, MemoryPressureSettings,
    NavigationPolicyDecision, NetworkSession, PermissionRequest, PermissionState,
    PolicyDecisionType, ResponsePolicyDecision, ScriptDialogType, WebProcessTerminationReason,
    WebView, prelude::*,
};

use super::permissions::{PermissionKind, PermissionManager, clipboard_read_without_prompt};

/// Whether this process runs inside WSL/WSLg. Kept here so the rendering
/// setup in `app` and the WebKit settings below share one probe.
pub(crate) fn running_under_wsl() -> bool {
    if std::env::var("WSL_DISTRO_NAME").is_ok() || std::env::var("WSL_INTEROP").is_ok() {
        return true;
    }

    if let Ok(version) = std::fs::read_to_string("/proc/version") {
        let lower = version.to_ascii_lowercase();

        if lower.contains("microsoft") || lower.contains("wsl") {
            return true;
        }
    }

    false
}

pub struct BrowserEngine;

/// Whether a `Content-Disposition` header value asks for a download. Only
/// the disposition type counts (`attachment`, any case, optionally followed
/// by parameters); `inline` and anything else is shown normally.
fn is_attachment_disposition(value: &str) -> bool {
    let kind = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    kind == "attachment"
}

const SOURCE_VIEW_KEY: &str = "axys-source-view";

/// Handles WebKit's `authenticate` signal; the handler owns the request and
/// must eventually authenticate or cancel it.
pub type AuthenticateHandler = Rc<dyn Fn(&WebView, &AuthenticationRequest)>;

/// Which WebKit signal reported a popup request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupSource {
    /// The view's `create` signal (window.open()).
    Create,
    /// A `NewWindowAction` policy decision (target=_blank, window.open()).
    Policy,
}

/// Recently seen popups: URL, reporting signal and when. A list (not a
/// single slot) so interleaved `window.open()` calls that are reported as
/// `create(A), create(B), policy(A), policy(B)` still pair up correctly.
type PopupGuard = Rc<RefCell<Vec<(String, PopupSource, Instant)>>>;

fn new_popup_guard() -> PopupGuard {
    Rc::new(RefCell::new(Vec::new()))
}

/// Links to these schemes open their application without asking: mail
/// links and phone numbers are everywhere and low-risk. Every other
/// external scheme (`ssh:`, `smb:`, `vnc:`, custom handlers …) asks first.
fn external_needs_confirmation(uri: &str) -> bool {
    let scheme = uri
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();

    !matches!(scheme.as_str(), "mailto" | "tel" | "sms")
}

/// Trims a long URI for a dialog, on a character boundary.
fn shorten_for_dialog(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    let mut shortened: String = text.chars().take(max_chars).collect();

    shortened.push('…');

    shortened
}

/// URI form that is safe to write to stderr: scheme, host and port only.
/// Credentials, path, query and fragment are dropped, because popup URLs and
/// external links can carry session tokens and end up in the journal.
pub(crate) fn log_safe_uri(uri: &str) -> String {
    let Some(colon) = uri.find(':') else {
        return "(url)".to_string();
    };

    let scheme = &uri[..colon];

    let Some(rest) = uri[colon + 1..].strip_prefix("//") else {
        // `mailto:`, `tel:`, …: the scheme alone is enough for a log line.
        return format!("{scheme}:…");
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());

    // A `user:password@host` authority would leak credentials: keep the host.
    let authority = &rest[..authority_end];

    let host = authority.rsplit('@').next().unwrap_or(authority);

    if host.is_empty() {
        format!("{scheme}://…")
    } else {
        format!("{scheme}://{host}")
    }
}

/// A hostile page can call `window.open()`, `alert()` or navigate to an
/// external scheme in a tight loop. Each rejection used to write a line to
/// stderr, and that blocks the UI thread on the pipe/journal. Only the first
/// few messages of a tab are emitted; the gate itself is unaffected.
const VIEW_LOG_LIMIT: u32 = 5;

type ViewLogBudget = Rc<Cell<u32>>;

fn new_view_log_budget() -> ViewLogBudget {
    Rc::new(Cell::new(0))
}

/// Claims one log slot, if any is left in this view.
fn take_log_slot(budget: &ViewLogBudget) -> bool {
    let used = budget.get();

    if used >= VIEW_LOG_LIMIT {
        return false;
    }

    budget.set(used + 1);

    true
}

/// Logs a rejection, redacting the URI and respecting the per-view budget.
fn log_rejection(budget: &ViewLogBudget, message: impl FnOnce() -> String) {
    if !take_log_slot(budget) {
        return;
    }

    eprintln!("{}", message());

    if budget.get() == VIEW_LOG_LIMIT {
        eprintln!(
            "Further blocked popups, dialogs and external links from this tab are not logged"
        );
    }
}

/// A page may open at most this many popups per [`POPUP_BURST_WINDOW`], even
/// with a user gesture: a click anywhere on a hostile page (an invisible
/// full-page overlay) must not be able to open dozens of tabs, each one a
/// whole web process. Normal flows (a `target=_blank` link, an OAuth popup)
/// open one.
const POPUP_BURST_LIMIT: usize = 3;
const POPUP_BURST_WINDOW: Duration = Duration::from_secs(5);

/// When this view recently opened popups (see [`POPUP_BURST_LIMIT`]).
type PopupBurst = Rc<RefCell<std::collections::VecDeque<Instant>>>;

fn new_popup_burst() -> PopupBurst {
    Rc::new(RefCell::new(std::collections::VecDeque::new()))
}

/// Popups only ever open web pages, and only as the result of a user
/// gesture: `window.open()` from page load or a timer is how popup spam
/// starts. Pages that open `about:`, `blob:` or `javascript:` windows are
/// not supported (the URL is opened as a regular tab, see `wire_popups`).
fn popup_allowed(uri: &str, user_gesture: bool) -> bool {
    user_gesture && (uri.starts_with("http://") || uri.starts_with("https://"))
}

/// Records one event and says whether it fits in `limit` per `window`.
fn burst_ok(burst: &PopupBurst, now: Instant, limit: usize, window: Duration) -> bool {
    let mut seen = burst.borrow_mut();

    while let Some(oldest) = seen.front() {
        if now.duration_since(*oldest) > window {
            seen.pop_front();
        } else {
            break;
        }
    }

    if seen.len() >= limit {
        return false;
    }

    seen.push_back(now);

    true
}

/// Records one popup and says whether it fits in the burst limit.
fn popup_burst_ok(burst: &PopupBurst, now: Instant) -> bool {
    burst_ok(burst, now, POPUP_BURST_LIMIT, POPUP_BURST_WINDOW)
}

/// A page gets at most this many `alert()`/`confirm()` dialogs per window;
/// past that they are dismissed unseen (like Chromium's "prevent this page
/// from creating additional dialogs", but automatic). The dialogs are modal
/// over the whole browser window, so an `alert()` loop would otherwise
/// chain them and lock the user out of the browser.
const DIALOG_BURST_LIMIT: usize = 5;
const DIALOG_BURST_WINDOW: Duration = Duration::from_secs(10);

fn dialog_burst_ok(burst: &PopupBurst, now: Instant) -> bool {
    burst_ok(burst, now, DIALOG_BURST_LIMIT, DIALOG_BURST_WINDOW)
}

/// Directory holding the HTTP disk cache. Only cache files live here —
/// website data (IndexedDB, local storage, …) lives next to it, so wiping
/// this directory is safe while the browser runs.
pub fn web_cache_dir() -> PathBuf {
    crate::paths::cache_dir().join("web-cache")
}

/// Normalizes a cookie-policy setting value and applies it to a session.
/// Unknown values fall back to blocking third-party cookies.
pub fn apply_cookie_policy(session: &NetworkSession, policy: &str) {
    use webkit6::CookieAcceptPolicy;

    let normalized = match policy {
        "always" => "always",
        "never" => "never",
        _ => "no-third-party",
    };

    let accept = match normalized {
        "always" => CookieAcceptPolicy::Always,
        "never" => CookieAcceptPolicy::Never,
        _ => CookieAcceptPolicy::NoThirdParty,
    };

    if let Some(cookie_manager) = session.cookie_manager() {
        cookie_manager.set_accept_policy(accept);
    }
}
/// Chrome-like UA so sites that gate on "Chromium-only" (Discord, Meet, Slack…)
/// serve their standard code instead of a broken fallback that OOMs the
/// WebProcess. Keeps the real WebKit version visible for diagnostics.
pub fn chrome_user_agent() -> String {
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36".to_string()
}

fn ensure_dirs() -> (String, String) {
    let data = crate::paths::data_dir();

    let website_data = data.join("web-data");
    let web_cache = web_cache_dir();

    for dir in [&website_data, &web_cache] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            eprintln!(
                "Failed to create browser storage dir {}: {error}",
                dir.display()
            );
        }
    }

    (
        website_data.to_string_lossy().into_owned(),
        web_cache.to_string_lossy().into_owned(),
    )
}

/// Per-web-process memory ceiling, in MiB, for a machine with `total_ram_mb`.
///
/// WebKit kills a web process that exceeds this limit. The old fixed 4096 MiB
/// was right on a 16 GB machine and reckless on an 8 GB one, where a single
/// runaway tab could reach half of RAM before WebKit reacted. 35 % of usable
/// RAM is a sensible target for the Discord/Slack/Figma class of page, but the
/// old 2048 MiB floor defeated it on small machines and containers: a 1 GiB
/// container handed one tab twice its whole quota. The floor is now 512 MiB,
/// and the ceiling also never exceeds half of usable RAM, so a small quota is
/// never completely consumed by one web process. When RAM cannot be read,
/// 512 MiB is the safe conservative ceiling; a browser that refuses to start
/// is less useful than one that can still load a page. `AXYS_WEB_MEMORY_LIMIT`
/// (MiB) overrides the result, but cannot escape a container's half-RAM cap.
fn web_process_memory_limit(usable_ram_mb: u64) -> u32 {
    if usable_ram_mb == 0 {
        return 512;
    }

    // The 35 % target, with a small absolute floor. The half-RAM cap keeps a
    // single tab from taking the whole machine/container even when the floor
    // would otherwise be bigger than the target.
    let target = usable_ram_mb.saturating_mul(35) / 100;
    let cap = (usable_ram_mb / 2).max(1);
    let floor = 512.min(cap);

    target.clamp(floor, cap).min(4096) as u32
}

/// Applies `AXYS_WEB_MEMORY_LIMIT` without letting an override opt a small
/// container out of the half-RAM protection.
fn clamp_memory_override(mib: u32, usable_ram_mb: u64) -> u32 {
    let cap = if usable_ram_mb == 0 {
        16_384
    } else {
        (usable_ram_mb / 2).clamp(1, 16_384)
    } as u32;
    let floor = 512.min(cap);

    mib.clamp(floor, cap)
}

/// The cgroup membership paths parsed from `/proc/self/cgroup`.
#[derive(Debug, Default, PartialEq, Eq)]
struct CgroupMembership {
    /// Unified hierarchy (cgroup v2), usually `0::/path`.
    v2_path: Option<String>,
    /// Memory controller path in a cgroup v1 hierarchy.
    v1_memory_path: Option<String>,
}

/// A cgroup filesystem mount and the hierarchy path it exposes.
#[derive(Debug, PartialEq, Eq)]
struct CgroupMount {
    kind: CgroupKind,
    root: PathBuf,
    mount_point: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
enum CgroupKind {
    V2,
    V1Memory,
}

/// Decodes the octal escapes used by `/proc/self/mountinfo` (space, tab,
/// newline and backslash). Operating on bytes avoids replacing invalid UTF-8
/// with a different path.
fn decode_mountinfo_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..=index + 3]
                .iter()
                .all(|byte| (b'0'..=b'7').contains(byte))
        {
            // Three octal digits reach 511: `\777` does not fit a byte and
            // used to overflow (a panic in debug builds). The kernel only
            // emits \040, \011, \012 and \134, so anything larger is kept
            // as literal text.
            let value = bytes[index + 1..=index + 3]
                .iter()
                .fold(0_u32, |value, byte| value * 8 + u32::from(byte - b'0'));

            if let Ok(value) = u8::try_from(value) {
                decoded.push(value);
                index += 4;
            } else {
                decoded.push(bytes[index]);
                index += 1;
            }
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// Finds cgroup v2 and v1-memory mounts. Reading `/sys/fs/cgroup` directly is
/// wrong in containers and on hosts that mount a hierarchy elsewhere, so the
/// mount point and its root are taken from the kernel's own mount table.
fn parse_cgroup_mounts(text: &str) -> Vec<CgroupMount> {
    let mut mounts = Vec::new();

    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();

        let Some(separator) = fields.iter().position(|field| *field == "-") else {
            continue;
        };

        if separator < 5 || fields.len() < separator + 4 {
            continue;
        }

        let root = PathBuf::from(decode_mountinfo_field(fields[3]));
        let mount_point = PathBuf::from(decode_mountinfo_field(fields[4]));

        if !root.is_absolute() || !mount_point.is_absolute() {
            continue;
        }

        let kind = match fields[separator + 1] {
            "cgroup2" => CgroupKind::V2,
            "cgroup"
                if fields[separator + 3]
                    .split(',')
                    .any(|option| option == "memory") =>
            {
                CgroupKind::V1Memory
            }
            _ => continue,
        };

        mounts.push(CgroupMount {
            kind,
            root,
            mount_point,
        });
    }

    mounts
}

/// Normalizes a path from `/proc/self/cgroup`.
///
/// The kernel supplies an absolute path; reject anything else (and parent
/// components) instead of joining an attacker-controlled string onto a
/// system directory.
fn normalize_cgroup_path(raw: &str) -> Option<String> {
    let raw = raw.trim();

    if raw.is_empty() || !raw.starts_with('/') || raw.split('/').any(|part| part == "..") {
        return None;
    }

    let trimmed = raw.trim_end_matches('/');

    Some(if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    })
}

fn parse_cgroup_membership(text: &str) -> CgroupMembership {
    let mut membership = CgroupMembership::default();

    for line in text.lines() {
        let mut fields = line.splitn(3, ':');

        let (Some(_hierarchy), Some(controllers), Some(raw_path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };

        let Some(path) = normalize_cgroup_path(raw_path) else {
            continue;
        };

        if controllers.is_empty() {
            membership.v2_path.get_or_insert(path);
        } else if controllers.split(',').any(|part| part == "memory") {
            membership.v1_memory_path.get_or_insert(path);
        }
    }

    membership
}

/// Candidate limit files from a cgroup mount's own root to the process's
/// cgroup. The mount root is not always `/`: container runtimes and systemd
/// can expose a subtree, and joining the full membership path would then
/// point at a file that does not exist.
fn cgroup_file_candidates_from(
    mount_point: &Path,
    mount_root: &Path,
    cgroup_path: &str,
    file: &str,
) -> Vec<PathBuf> {
    let cgroup = Path::new(cgroup_path);

    if !cgroup.is_absolute()
        || cgroup
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Vec::new();
    }

    let Ok(relative) = cgroup.strip_prefix(mount_root) else {
        return Vec::new();
    };

    let mut directory = mount_point.join(relative);

    if !directory.starts_with(mount_point) {
        return Vec::new();
    }

    let mut candidates = Vec::new();

    loop {
        candidates.push(directory.join(file));

        if directory == mount_point {
            break;
        }

        let Some(parent) = directory.parent() else {
            break;
        };

        if !parent.starts_with(mount_point) {
            break;
        }

        directory = parent.to_path_buf();
    }

    candidates
}

/// Compatibility wrapper for the conventional cgroup mount at
/// `/sys/fs/cgroup`, whose hierarchy root is `/`.
#[cfg(test)]
fn cgroup_file_candidates(base: &Path, cgroup_path: &str, file: &str) -> Vec<PathBuf> {
    cgroup_file_candidates_from(base, Path::new("/"), cgroup_path, file)
}

fn cgroup_candidates_for_mounts(
    mount_points: &[&CgroupMount],
    membership_path: Option<&str>,
    file: &str,
    fallback: &Path,
) -> Vec<PathBuf> {
    if mount_points.is_empty() {
        return vec![fallback.to_path_buf()];
    }

    let mut candidates = Vec::new();

    for mount in mount_points {
        let path = membership_path.unwrap_or("/");

        candidates.extend(cgroup_file_candidates_from(
            &mount.mount_point,
            &mount.root,
            path,
            file,
        ));
    }

    if candidates.is_empty() {
        // The membership path did not belong to this mount (a mount namespace
        // can expose a different root). Reading only the root is still a safe
        // fallback; we never guess a path outside the mount.
        candidates.extend(
            mount_points
                .iter()
                .map(|mount| mount.mount_point.join(file)),
        );
    }

    candidates
}

/// Limit files for the unified and v1 hierarchies, from the process cgroup to
/// each root. The old code only read the mount root, so a 2 GiB nested user
/// slice on a 32 GiB host was invisible.
#[cfg(test)]
fn cgroup_limit_candidates(membership: &CgroupMembership) -> Vec<PathBuf> {
    let v2 = [CgroupMount {
        kind: CgroupKind::V2,
        root: PathBuf::from("/"),
        mount_point: PathBuf::from("/sys/fs/cgroup"),
    }];
    let v1 = [CgroupMount {
        kind: CgroupKind::V1Memory,
        root: PathBuf::from("/"),
        mount_point: PathBuf::from("/sys/fs/cgroup/memory"),
    }];

    let mut candidates = cgroup_candidates_for_mounts(
        &[&v2[0]],
        membership.v2_path.as_deref(),
        "memory.max",
        Path::new("/sys/fs/cgroup/memory.max"),
    );

    candidates.extend(cgroup_candidates_for_mounts(
        &[&v1[0]],
        membership.v1_memory_path.as_deref(),
        "memory.limit_in_bytes",
        Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes"),
    ));

    candidates
}

fn cgroup_limit_candidates_from_mounts(
    membership: &CgroupMembership,
    mounts: &[CgroupMount],
) -> Vec<PathBuf> {
    let v2: Vec<&CgroupMount> = mounts
        .iter()
        .filter(|mount| mount.kind == CgroupKind::V2)
        .collect();
    let v1: Vec<&CgroupMount> = mounts
        .iter()
        .filter(|mount| mount.kind == CgroupKind::V1Memory)
        .collect();

    let mut candidates = cgroup_candidates_for_mounts(
        &v2,
        membership.v2_path.as_deref(),
        "memory.max",
        Path::new("/sys/fs/cgroup/memory.max"),
    );

    candidates.extend(cgroup_candidates_for_mounts(
        &v1,
        membership.v1_memory_path.as_deref(),
        "memory.limit_in_bytes",
        Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes"),
    ));

    candidates
}

fn smallest_cgroup_limit(candidates: &[PathBuf]) -> Option<u64> {
    candidates
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| parse_cgroup_limit(&text))
        .min()
}

/// A cgroup memory limit in bytes, when the process is capped below the host.
///
/// Containers are the common case: `/proc/meminfo` reports the host's RAM, so
/// a 2 GiB container on a 32 GiB machine would otherwise size the browser for
/// the host and let one tab use more than the whole quota. Nested cgroups are
/// supported by walking from `/proc/self/cgroup`'s path up to the root and
/// taking the smallest finite limit; the root's `memory.max` is only a
/// fallback when the process membership cannot be read.
fn cgroup_memory_limit_bytes() -> Option<u64> {
    let membership = std::fs::read_to_string("/proc/self/cgroup")
        .map(|text| parse_cgroup_membership(&text))
        .unwrap_or_default();
    let mounts = std::fs::read_to_string("/proc/self/mountinfo")
        .map(|text| parse_cgroup_mounts(&text))
        .unwrap_or_default();

    smallest_cgroup_limit(&cgroup_limit_candidates_from_mounts(&membership, &mounts))
}

/// Parses a cgroup limit file. `max` means unlimited and cgroup v1 reports
/// "no limit" as a huge sentinel (`PAGE_COUNTER_MAX`), so both are ignored.
/// A zero is different: it is a real, empty quota and must not be mistaken
/// for "unlimited" (that would hand a process sized for the host to a cgroup
/// that cannot hold it).
fn parse_cgroup_limit(text: &str) -> Option<u64> {
    let text = text.trim();

    if text.is_empty() || text.eq_ignore_ascii_case("max") {
        return None;
    }

    let bytes = text.parse::<u64>().ok()?;

    // 2^62 bytes is 4 EiB: above any real machine and above cgroup v1's
    // PAGE_COUNTER_MAX sentinel, which sits just under i64::MAX.
    if bytes >= 1 << 62 {
        return None;
    }

    Some(bytes)
}

/// RAM the browser may plan for: the smaller of the host's RAM and any cgroup
/// quota. A readable quota is still useful when `/proc/meminfo` is hidden in
/// a container; `0` means neither source is known.
fn usable_ram_mb(physical_mb: u64, cgroup_bytes: Option<u64>) -> u64 {
    // A quota below 1 MiB is not a real machine; rounding it to 0 would look
    // like "RAM unknown" and hand out the largest ceiling instead.
    let cgroup_mb = cgroup_bytes.map(|bytes| (bytes / (1024 * 1024)).max(1));

    match (physical_mb, cgroup_mb) {
        (0, Some(quota)) => quota,
        (0, None) => 0,
        (physical, Some(quota)) => physical.min(quota),
        (physical, None) => physical,
    }
}

/// Total RAM in MiB from `/proc/meminfo`; 0 when it cannot be read.
fn total_ram_mb() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return 0;
    };

    for line in text.lines() {
        let mut fields = line.split_whitespace();

        if fields.next() == Some("MemTotal:") {
            return fields
                .next()
                .and_then(|kb| kb.parse::<u64>().ok())
                .map(|kb| kb / 1024)
                .unwrap_or(0);
        }
    }

    0
}

/// `AXYS_WEB_MEMORY_LIMIT` in MiB, clamped to something WebKit accepts.
fn memory_limit_override(usable_ram_mb: u64) -> Option<u32> {
    let raw = std::env::var("AXYS_WEB_MEMORY_LIMIT").ok()?;

    raw.trim()
        .parse::<u32>()
        .ok()
        .map(|mib| clamp_memory_override(mib, usable_ram_mb))
}

fn tune_memory_pressure() {
    // The settings are process-wide and WebKit reads them before the first
    // session exists, yet every new session (each private window) called
    // this again, re-reading /proc and the cgroup files and logging the
    // ceiling again. Apply them once.
    static APPLIED: std::sync::Once = std::sync::Once::new();

    APPLIED.call_once(apply_memory_pressure_settings);
}

fn apply_memory_pressure_settings() {
    // Discord / Slack / Figma easily exceed WebKit's default web-process
    // memory limit and get killed with ExceededMemoryLimit. Raise the ceiling
    // globally (once per process is enough; the call is process-wide), sized
    // to the machine instead of a fixed 4 GiB.
    let physical = total_ram_mb();
    let effective = usable_ram_mb(physical, cgroup_memory_limit_bytes());
    let limit =
        memory_limit_override(effective).unwrap_or_else(|| web_process_memory_limit(effective));

    let mut settings = MemoryPressureSettings::new();

    settings.set_memory_limit(limit);

    // WebKit's own default for this is 30 seconds. 1.1.8 set 5 s here, i.e.
    // six times more often than the default, so this restores the default
    // explicitly rather than cutting wakeups 30x. Keeping the call spelled
    // out documents the value instead of depending on a library default that
    // could change under us.
    settings.set_poll_interval(30.0);

    NetworkSession::set_memory_pressure_settings(&mut settings);

    let memory = memory_description(effective, physical);

    eprintln!("Web process memory ceiling: {limit} MiB ({memory})");
}

/// Startup-log explanation of the memory policy: the cgroup quota is the
/// effective RAM, while the physical figure is only the host's total.
fn memory_description(effective_mb: u64, physical_mb: u64) -> String {
    if effective_mb == 0 {
        "unknown".to_string()
    } else if physical_mb == 0 {
        format!("{effective_mb} MiB usable RAM (cgroup quota; physical RAM unknown)")
    } else if effective_mb < physical_mb {
        format!("{effective_mb} MiB usable RAM (cgroup quota; {physical_mb} MiB physical)")
    } else {
        format!("{effective_mb} MiB RAM")
    }
}

#[cfg(test)]
mod memory_policy_tests {
    use super::{
        CgroupKind, CgroupMembership, CgroupMount, cgroup_file_candidates,
        cgroup_file_candidates_from, cgroup_limit_candidates, cgroup_limit_candidates_from_mounts,
        clamp_memory_override, decode_mountinfo_field, memory_description, parse_cgroup_limit,
        parse_cgroup_membership, parse_cgroup_mounts, smallest_cgroup_limit, usable_ram_mb,
        web_process_memory_limit,
    };
    use std::fs;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_ceiling_follows_the_machine_not_a_fixed_four_gigabytes() {
        // 8 GB (the common low-end desktop): 35 % is ~2.7 GiB, far from half
        // of RAM, and still twice what a heavy SPA needs.
        assert_eq!(web_process_memory_limit(7793), 2727);

        // 16 GB and up keep the historical ceiling.
        assert_eq!(web_process_memory_limit(16384), 4096);
        assert_eq!(web_process_memory_limit(32768), 4096);

        // Small machines get the 35 % target with a 512 MiB floor, never more
        // than half their RAM. The old 2 GiB floor handed a 1 GiB container
        // twice its whole quota to a single web process.
        assert_eq!(web_process_memory_limit(4096), 1433);
        assert_eq!(web_process_memory_limit(2048), 716);
        assert_eq!(web_process_memory_limit(1024), 512);
        assert_eq!(web_process_memory_limit(512), 256);

        // Unreadable `/proc/meminfo`: fail safe rather than guessing 4 GiB.
        assert_eq!(web_process_memory_limit(0), 512);
    }

    #[test]
    fn a_small_quota_is_never_consumed_by_one_web_process() {
        for ram in [1, 2, 128, 256, 512, 1024, 2048, 4096] {
            let limit = web_process_memory_limit(ram) as u64;

            assert!(limit >= 1, "{ram} MiB produced a zero ceiling");
            assert!(
                limit <= (ram / 2).max(1),
                "{ram} MiB gave one tab {limit} MiB"
            );
        }
    }

    #[test]
    fn cgroup_membership_parses_v2_and_v1_paths() {
        let membership = parse_cgroup_membership(
            "0::/user.slice/user-1000.slice/session-1.scope\n5:memory:/docker/abc\n1:name=systemd:/init.scope\n",
        );

        assert_eq!(
            membership.v2_path.as_deref(),
            Some("/user.slice/user-1000.slice/session-1.scope")
        );
        assert_eq!(membership.v1_memory_path.as_deref(), Some("/docker/abc"));

        // The root path stays usable, and malformed lines are ignored.
        let root = parse_cgroup_membership("0::/\nnot-a-line\n0::relative\n");

        assert_eq!(root.v2_path.as_deref(), Some("/"));
        assert_eq!(root.v1_memory_path, None);
    }

    #[test]
    fn nested_cgroup_candidates_walk_every_parent() {
        let candidates = cgroup_file_candidates(
            Path::new("/sys/fs/cgroup"),
            "/user.slice/app.scope",
            "memory.max",
        );

        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/sys/fs/cgroup/user.slice/app.scope/memory.max"),
                PathBuf::from("/sys/fs/cgroup/user.slice/memory.max"),
                PathBuf::from("/sys/fs/cgroup/memory.max"),
            ]
        );

        // A path outside the hierarchy must not escape the mount.
        assert!(
            cgroup_file_candidates(Path::new("/sys/fs/cgroup"), "relative", "memory.max")
                .is_empty()
        );
        assert!(
            cgroup_file_candidates(Path::new("/sys/fs/cgroup"), "/../../etc", "memory.max")
                .is_empty()
        );
    }

    #[test]
    fn mountinfo_finds_alternative_roots_and_decodes_escapes() {
        let mounts = parse_cgroup_mounts(
            "36 25 0:32 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n\
             40 25 0:35 /docker/abc /run/cgroup\\040memory rw - cgroup cgroup rw,memory\n\
             41 25 0:36 / /run/cgroup-cpu rw - cgroup cgroup rw,cpu\n",
        );

        assert_eq!(
            mounts,
            vec![
                CgroupMount {
                    kind: CgroupKind::V2,
                    root: PathBuf::from("/"),
                    mount_point: PathBuf::from("/sys/fs/cgroup"),
                },
                CgroupMount {
                    kind: CgroupKind::V1Memory,
                    root: PathBuf::from("/docker/abc"),
                    mount_point: PathBuf::from("/run/cgroup memory"),
                },
            ]
        );
        assert_eq!(decode_mountinfo_field("/a\\040b\\011c"), "/a b\tc");
    }

    #[test]
    fn an_octal_escape_beyond_a_byte_is_kept_literally_without_overflow() {
        assert_eq!(decode_mountinfo_field("/a\\777b"), "/a\\777b");
        assert_eq!(decode_mountinfo_field("/a\\377"), "/a\u{fffd}");
    }

    #[test]
    fn a_mount_root_is_stripped_from_candidate_paths() {
        let candidates = cgroup_file_candidates_from(
            Path::new("/run/cgroup-memory"),
            Path::new("/docker/abc"),
            "/docker/abc/team/app",
            "memory.limit_in_bytes",
        );

        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/run/cgroup-memory/team/app/memory.limit_in_bytes"),
                PathBuf::from("/run/cgroup-memory/team/memory.limit_in_bytes"),
                PathBuf::from("/run/cgroup-memory/memory.limit_in_bytes"),
            ]
        );
    }

    #[test]
    fn nested_limits_from_mountinfo_are_combined() {
        let membership = CgroupMembership {
            v2_path: Some("/user.slice/app.scope".to_string()),
            v1_memory_path: Some("/docker/abc/team".to_string()),
        };
        let mounts = vec![
            CgroupMount {
                kind: CgroupKind::V2,
                root: PathBuf::from("/"),
                mount_point: PathBuf::from("/sys/fs/cgroup"),
            },
            CgroupMount {
                kind: CgroupKind::V1Memory,
                root: PathBuf::from("/docker/abc"),
                mount_point: PathBuf::from("/run/memory"),
            },
        ];

        let candidates = cgroup_limit_candidates_from_mounts(&membership, &mounts);

        assert!(candidates.contains(&PathBuf::from(
            "/sys/fs/cgroup/user.slice/app.scope/memory.max"
        )));
        assert!(candidates.contains(&PathBuf::from("/run/memory/team/memory.limit_in_bytes")));
        assert!(candidates.contains(&PathBuf::from("/run/memory/memory.limit_in_bytes")));
    }

    #[test]
    fn a_memory_override_cannot_escape_the_container_cap() {
        assert_eq!(clamp_memory_override(8192, 1024), 512);
        assert_eq!(clamp_memory_override(1, 1024), 512);
        assert_eq!(clamp_memory_override(8192, 0), 8192);
        assert_eq!(clamp_memory_override(64, 0), 512);
    }

    #[test]
    fn the_smallest_nested_limit_wins() {
        let root = std::env::temp_dir().join(format!("axys-cgroup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        fs::create_dir_all(root.join("user.slice/app.scope")).unwrap();
        fs::write(root.join("memory.max"), "max").unwrap();
        fs::write(
            root.join("user.slice/memory.max"),
            (3_u64 * 1024 * 1024 * 1024).to_string(),
        )
        .unwrap();
        fs::write(
            root.join("user.slice/app.scope/memory.max"),
            (2_u64 * 1024 * 1024 * 1024).to_string(),
        )
        .unwrap();

        let candidates = cgroup_file_candidates(&root, "/user.slice/app.scope", "memory.max");

        assert_eq!(
            smallest_cgroup_limit(&candidates),
            Some(2 * 1024 * 1024 * 1024)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_membership_builds_files_for_both_hierarchies() {
        let membership = CgroupMembership {
            v2_path: Some("/user.slice/app.scope".to_string()),
            v1_memory_path: Some("/docker/abc".to_string()),
        };
        let candidates = cgroup_limit_candidates(&membership);

        assert!(candidates.contains(&PathBuf::from(
            "/sys/fs/cgroup/user.slice/app.scope/memory.max"
        )));
        assert!(candidates.contains(&PathBuf::from(
            "/sys/fs/cgroup/memory/docker/abc/memory.limit_in_bytes"
        )));
    }

    #[test]
    fn the_memory_log_names_the_cgroup_quota_and_physical_ram() {
        let text = memory_description(3072, 7793);

        assert!(text.contains("3072 MiB usable RAM"));
        assert!(text.contains("cgroup quota"));
        assert!(text.contains("7793 MiB physical"));
        assert!(
            !text.contains("cgroup limit of 7793"),
            "physical RAM must never be labelled as the cgroup limit: {text}"
        );

        assert_eq!(memory_description(7793, 7793), "7793 MiB RAM");
        assert_eq!(memory_description(0, 7793), "unknown");
        assert_eq!(
            memory_description(3072, 0),
            "3072 MiB usable RAM (cgroup quota; physical RAM unknown)"
        );
    }

    #[test]
    fn cgroup_limits_are_read_by_value_not_by_presence() {
        assert_eq!(parse_cgroup_limit("max\n"), None, "v2 unlimited");
        assert_eq!(parse_cgroup_limit("  max  "), None);
        assert_eq!(parse_cgroup_limit(""), None);
        assert_eq!(
            parse_cgroup_limit("0"),
            Some(0),
            "zero is a real empty quota, not unlimited"
        );
        assert_eq!(
            parse_cgroup_limit("9223372036854771712"),
            None,
            "v1's no-limit sentinel"
        );
        assert_eq!(
            parse_cgroup_limit("3221225472\n"),
            Some(3 * 1024 * 1024 * 1024)
        );
    }

    #[test]
    fn the_ceiling_uses_the_container_quota_when_it_is_smaller() {
        let three_gib = Some(3 * 1024 * 1024 * 1024);

        assert_eq!(usable_ram_mb(7793, three_gib), 3072);
        assert_eq!(usable_ram_mb(7793, None), 7793);

        // A quota above the host's RAM cannot make the browser plan for more.
        assert_eq!(usable_ram_mb(7793, Some(64 * 1024 * 1024 * 1024)), 7793);

        // Unknown physical RAM still benefits from a readable quota.
        assert_eq!(usable_ram_mb(0, three_gib), 3072);
        assert_eq!(usable_ram_mb(0, None), 0);

        // A sub-MiB quota must not collapse to "RAM unknown".
        assert_eq!(usable_ram_mb(7793, Some(512 * 1024)), 1);
        assert_eq!(usable_ram_mb(7793, Some(0)), 1);
    }

    #[test]
    fn the_ceiling_never_shrinks_between_neighbouring_machines() {
        let mut previous = 0;

        for ram in [
            1, 128, 512, 1024, 2048, 4096, 6000, 7793, 12000, 16384, 65536,
        ] {
            let limit = web_process_memory_limit(ram);

            assert!(limit >= previous, "{ram} MiB of RAM lowered the ceiling");
            assert!((1..=4096).contains(&limit), "{ram} MiB: {limit}");

            previous = limit;
        }
    }

    #[test]
    fn the_live_ceiling_is_readable_from_this_machine() {
        // Not a policy assertion: it just proves the /proc parsing works here
        // (the value is what the startup log prints).
        let ram = super::total_ram_mb();

        assert!(ram > 0, "MemTotal must be readable on Linux");
        assert!((1..=4096).contains(&super::web_process_memory_limit(ram)));
    }
}

impl BrowserEngine {
    /// Persistent session: explicit data/cache dirs so IndexedDB,
    /// ServiceWorkers and CacheStorage (which Discord relies on) survive and
    /// don't live in a temp/ram-backed store that blows the memory limit.
    pub fn create_network_session(itp_enabled: bool) -> NetworkSession {
        let (data, cache) = ensure_dirs();

        tune_memory_pressure();

        let session = NetworkSession::new(Some(&data), Some(&cache));

        session.set_persistent_credential_storage_enabled(true);
        session.set_itp_enabled(itp_enabled);

        session
    }

    /// Isolated session for private windows: nothing is persisted, but the
    /// same raised memory ceiling applies so heavy pages behave identically.
    pub fn create_ephemeral_session() -> NetworkSession {
        tune_memory_pressure();

        let session = NetworkSession::new_ephemeral();

        session.set_itp_enabled(true);
        session.set_persistent_credential_storage_enabled(false);

        apply_cookie_policy(&session, "no-third-party");

        session
    }

    /// Applies the user's GPU choice to a settings object. Used for new
    /// views and again for every open view when the setting changes.
    pub fn apply_hardware_acceleration(settings: &webkit6::Settings, enabled: bool) {
        settings.set_hardware_acceleration_policy(if enabled {
            HardwareAccelerationPolicy::Always
        } else {
            HardwareAccelerationPolicy::Never
        });
    }

    pub fn configure(view: &WebView, developer_tools: bool, hardware_acceleration: bool) {
        let Some(settings) = webkit6::prelude::WebViewExt::settings(view) else {
            return;
        };

        settings.set_enable_developer_extras(developer_tools);
        settings.set_enable_javascript(true);
        settings.set_enable_html5_local_storage(true);
        settings.set_enable_html5_database(true);

        // Compatibility shims without which complex SPAs misbehave.
        settings.set_enable_site_specific_quirks(true);
        settings.set_enable_page_cache(true);

        // WSLg delivers high-resolution wheel deltas. WebKit then animates
        // them on top of an already fine-grained device, which makes a normal
        // wheel feel slow or as if scrolls are being dropped (WebKit bug
        // 258926). Native Linux keeps smooth scrolling; WSL uses direct
        // wheel steps so every notch registers.
        settings.set_enable_smooth_scrolling(!running_under_wsl());

        // Media / realtime stack needed by Discord & friends.
        settings.set_enable_media(true);
        settings.set_enable_mediasource(true);
        settings.set_enable_media_capabilities(true);
        settings.set_enable_media_stream(true);
        settings.set_enable_webrtc(true);
        settings.set_enable_encrypted_media(true);
        settings.set_enable_webaudio(true);
        settings.set_enable_webgl(true);
        settings.set_enable_2d_canvas_acceleration(true);
        settings.set_enable_fullscreen(true);
        settings.set_media_playback_allows_inline(true);

        // Autoplay with sound needs a user gesture (Chromium parity).
        // WebRTC calls are unaffected: they use explicit permission grants.
        settings.set_media_playback_requires_user_gesture(true);

        // Popups (OAuth) get their own tab (see `wire_popups`).
        settings.set_javascript_can_open_windows_automatically(true);

        // Chromium parity: script-driven clipboard *writes* need a user
        // gesture. WebKit treats this as "no gesture needed at all" for both
        // `document.execCommand('copy'/'cut')` and `navigator.clipboard`
        // writes, which would let any page (background tabs included)
        // silently replace the clipboard. Reads never depend on it: they go
        // through the clipboard permission prompt instead.
        settings.set_javascript_can_access_clipboard(false);

        // Configurable (Settings → Appearance): forced acceleration breaks
        // systems without a working GPU (notably some WSLg setups).
        Self::apply_hardware_acceleration(&settings, hardware_acceleration);

        settings.set_user_agent(Some(chrome_user_agent()).as_deref());
    }

    /// Connects every WebKit signal a complex page needs handled. Without
    /// these, permission prompts never resolve, window.open() popups are
    /// dropped, script dialogs hang, and a dead web process leaves a blank
    /// tab that looks like a full browser crash.
    ///
    /// `open_in_new_tab` is called (via idle, to avoid re-entrancy) with the
    /// URL of popups / new-window navigations. `show_notification` receives
    /// (title, body) of web notifications to surface as desktop notifications.
    /// `on_authenticate` gets HTTP/proxy authentication requests; it must
    /// eventually call `authenticate()` or `cancel()` on the request.
    pub fn wire_view(
        view: &WebView,
        open_in_new_tab: Rc<dyn Fn(String)>,
        show_notification: Rc<dyn Fn(String, String)>,
        on_authenticate: AuthenticateHandler,
        permissions: PermissionManager,
        clipboard_reads: Rc<dyn Fn() -> bool>,
    ) {
        // Shared popup guard: window.open() typically fires `create` AND a
        // NewWindow policy decision for the same URL — one guard for both
        // paths so the same URL can never open two tabs.
        let popup_guard = new_popup_guard();
        let popup_burst = new_popup_burst();
        let log_budget = new_view_log_budget();

        Self::wire_policy(
            view,
            open_in_new_tab.clone(),
            popup_guard.clone(),
            popup_burst.clone(),
            log_budget.clone(),
        );
        Self::wire_popups(
            view,
            open_in_new_tab,
            popup_guard,
            popup_burst,
            log_budget.clone(),
        );
        Self::wire_permissions(view, permissions, clipboard_reads);
        Self::wire_dialogs(view, log_budget);
        Self::wire_crash_recovery(view);
        Self::wire_notifications(view, show_notification);
        Self::wire_authentication(view, on_authenticate);
    }

    /// Schemes the engine never loads itself: handed to the desktop
    /// instead (mail clients, dialers, …). Everything else WebKit owns:
    /// http(s), files, internal pages and script/data URLs.
    pub fn is_external_scheme(uri: &str) -> bool {
        let lower = uri.to_ascii_lowercase();

        let Some(colon) = lower.find(':') else {
            return false;
        };

        // `://foo` or `:foo`: no scheme at all — not something to hand to
        // the desktop.
        if colon == 0 {
            return false;
        }

        if lower[..colon].contains('/') {
            return false;
        }

        !matches!(
            &lower[..colon],
            "http" | "https" | "file" | "axys" | "about" | "blank" | "data" | "blob" | "javascript"
        )
    }

    /// The single decision for both popup signals. Order matters: the
    /// freshness check comes before the burst limit so a `create`+`policy`
    /// pair for one popup consumes one slot, not two.
    fn popup_may_open(
        guard: &PopupGuard,
        burst: &PopupBurst,
        log_budget: &ViewLogBudget,
        uri: &str,
        user_gesture: bool,
        source: PopupSource,
    ) -> bool {
        if !popup_allowed(uri, user_gesture) {
            if uri.starts_with("http://") || uri.starts_with("https://") {
                log_rejection(log_budget, || {
                    format!(
                        "Blocked popup without a user gesture: {}",
                        log_safe_uri(uri)
                    )
                });
            }

            return false;
        }

        if !Self::popup_is_fresh(guard, uri, source) {
            return false;
        }

        if !popup_burst_ok(burst, Instant::now()) {
            log_rejection(log_budget, || {
                format!(
                    "Blocked popup, too many in a short time: {}",
                    log_safe_uri(uri)
                )
            });

            return false;
        }

        true
    }

    /// First-seen check for a popup URL; records it when fresh.
    ///
    /// window.open() can report the same request through BOTH `create` and
    /// a NewWindow policy decision, with no shared request identity. So a
    /// request is a duplicate only when the same URL arrives through the
    /// *other* signal within a short window; that match is consumed. The
    /// same signal repeating a URL (a page deliberately opening it twice,
    /// OAuth retries) is always a genuine new opening and goes through.
    fn popup_is_fresh(guard: &PopupGuard, uri: &str, source: PopupSource) -> bool {
        let mut entries = guard.borrow_mut();

        let now = Instant::now();

        entries.retain(|(_, _, seen)| now.duration_since(*seen) <= Duration::from_secs(1));

        // A duplicate is the same URL arriving through the *other* signal;
        // consume exactly one matching entry so paired `create`+`policy`
        // emissions open a single tab even when several popups interleave.
        if let Some(position) = entries
            .iter()
            .position(|(seen, seen_source, _)| seen == uri && *seen_source != source)
        {
            entries.remove(position);

            false
        } else {
            entries.push((uri.to_string(), source, now));

            true
        }
    }

    fn wire_policy(
        view: &WebView,
        open_in_new_tab: Rc<dyn Fn(String)>,
        popup_guard: PopupGuard,
        popup_burst: PopupBurst,
        log_budget: ViewLogBudget,
    ) {
        // Dedupe: window.open() typically fires `create` AND a NewWindow
        // policy decision for the same URL. Opening both would duplicate tabs.
        let external_dialog_open = Rc::new(Cell::new(false));

        view.connect_decide_policy(move |view, decision, decision_type| {
            match decision_type {
                PolicyDecisionType::NavigationAction | PolicyDecisionType::NewWindowAction => {
                    let navigation_action = decision
                        .downcast_ref::<NavigationPolicyDecision>()
                        .and_then(|d| d.navigation_action());

                    let uri = navigation_action
                        .as_ref()
                        .and_then(|a| a.request())
                        .and_then(|r| r.uri())
                        .map(|u| u.to_string());

                    let user_gesture = navigation_action
                        .as_ref()
                        .is_some_and(|action| action.is_user_gesture());

                    // External schemes (mailto:, tel:, …) open in their
                    // desktop app instead of showing a WebKit error page.
                    // A user gesture is required: otherwise a hostile page
                    // could spam the OS protocol handler on load.
                    if let Some(uri) = uri.as_ref()
                        && Self::is_external_scheme(uri)
                    {
                        if user_gesture {
                            if external_needs_confirmation(uri) {
                                Self::confirm_external_open(
                                    view,
                                    uri.clone(),
                                    external_dialog_open.clone(),
                                );
                            } else {
                                Self::launch_external(uri);
                            }
                        } else {
                            log_rejection(&log_budget, || {
                                format!(
                                    "Ignored external scheme without user gesture: {}",
                                    log_safe_uri(uri)
                                )
                            });
                        }

                        decision.ignore();

                        return true;
                    }

                    if decision_type == PolicyDecisionType::NewWindowAction {
                        if let Some(uri) = uri
                            && Self::popup_may_open(
                                &popup_guard,
                                &popup_burst,
                                &log_budget,
                                &uri,
                                user_gesture,
                                PopupSource::Policy,
                            )
                        {
                            let opener = open_in_new_tab.clone();

                            glib::idle_add_local_once(move || opener(uri));
                        }

                        decision.ignore();

                        return true;
                    }

                    decision.use_();
                    true
                }
                PolicyDecisionType::Response => {
                    let response = decision.downcast_ref::<ResponsePolicyDecision>();

                    let supported = response.map(|d| d.is_mime_type_supported()).unwrap_or(true);

                    // `Content-Disposition: attachment` asks for a download
                    // even when the type could be shown (text, images, PDF):
                    // the MIME type alone made those open in the tab.
                    let attachment = response
                        .and_then(|d| d.response())
                        .and_then(|r| r.http_headers())
                        .and_then(|headers| headers.one("Content-Disposition"))
                        .is_some_and(|value| is_attachment_disposition(&value));

                    if supported && !attachment {
                        decision.use_();
                    } else {
                        // e.g. Discord file / blob downloads: hand to the
                        // DownloadManager instead of stalling the page.
                        decision.download();
                    }

                    true
                }
                _ => {
                    decision.use_();
                    true
                }
            }
        });
    }

    fn launch_external(uri: &str) {
        eprintln!("Opening externally: {}", log_safe_uri(uri));

        if webkit6::gio::AppInfo::launch_default_for_uri(
            uri,
            None::<&webkit6::gio::AppLaunchContext>,
        )
        .is_err()
        {
            eprintln!("No application handles: {}", log_safe_uri(uri));
        }
    }

    /// Hands a URI the user typed in the address bar to the desktop. Typing
    /// is the gesture, so `mailto:`/`tel:`/`sms:` open straight away and
    /// every other scheme still asks first, exactly like in-page links.
    pub fn open_external(view: &WebView, uri: &str) {
        if external_needs_confirmation(uri) {
            Self::confirm_external_open(view, uri.to_string(), Rc::new(Cell::new(false)));
        } else {
            Self::launch_external(uri);
        }
    }

    /// Asks before handing a link to another application: a web page must
    /// not be able to start `ssh:`, `smb:`, `vnc:` … handlers with one click
    /// the user did not know would do that. One question at a time (`busy`).
    fn confirm_external_open(view: &WebView, uri: String, busy: Rc<Cell<bool>>) {
        let Some(parent) = view.root().and_downcast::<gtk::Window>() else {
            eprintln!(
                "No window to ask about opening {}; not opening it",
                log_safe_uri(&uri)
            );

            return;
        };

        if busy.replace(true) {
            return;
        }

        let dialog = gtk::AlertDialog::builder()
            .modal(true)
            .message(rust_i18n::t!("external.title").to_string())
            .detail(shorten_for_dialog(&uri, 300))
            .buttons([
                rust_i18n::t!("dialog.cancel").to_string(),
                rust_i18n::t!("external.open").to_string(),
            ])
            .default_button(0)
            .cancel_button(0)
            .build();

        dialog.choose(
            Some(&parent),
            None::<&gtk::gio::Cancellable>,
            move |result| {
                busy.set(false);

                if matches!(result, Ok(1)) {
                    Self::launch_external(&uri);
                }
            },
        );
    }

    fn wire_popups(
        view: &WebView,
        open_in_new_tab: Rc<dyn Fn(String)>,
        popup_guard: PopupGuard,
        popup_burst: PopupBurst,
        log_budget: ViewLogBudget,
    ) {
        view.connect_create(move |_, action| {
            let user_gesture = action.is_user_gesture();

            if let Some(uri) = action
                .request()
                .and_then(|r| r.uri())
                .map(|u| u.to_string())
                && Self::popup_may_open(
                    &popup_guard,
                    &popup_burst,
                    &log_budget,
                    &uri,
                    user_gesture,
                    PopupSource::Create,
                )
            {
                let opener = open_in_new_tab.clone();

                glib::idle_add_local_once(move || opener(uri));
            }

            // Return None: the URL is opened as a regular tab (see above)
            // instead of a half-wired related view, which is the stable
            // option for OAuth / window.open flows.
            None
        });
    }

    /// Full site origin for permission prompts: scheme + host + effective
    /// port. A grant for `https://example.com:443` must never apply to
    /// `http://example.com` or another port, so the bare host is not
    /// enough. IPv6 hosts get brackets. (Decisions stored by older
    /// versions under the bare host simply stop matching, which fails
    /// safe back to asking.)
    ///
    /// NOTE: this is the top-level page origin. WebKit's permission API
    /// does not reveal which embedded frame asked, so a prompt triggered
    /// by an iframe is attributed to the top page — treat unexpected
    /// prompts on unfamiliar pages as a reason to deny.
    fn permission_origin(view: &WebView) -> String {
        super::permissions::origin_for_uri(view.uri().as_deref())
    }

    /// Whether a verdict still applies: the view must be on the same origin
    /// the prompt was shown for. A page that navigates while its prompt is
    /// open must not hand the grant (or the remembered denial) to whatever
    /// loads next — the request belonged to the old document.
    fn verdict_applies_to(prompted_origin: &str, current_origin: &str) -> bool {
        prompted_origin == current_origin
    }

    /// Permission prompt dialog. The WebKit request is answered
    /// asynchronously from the dialog buttons, so the page never hangs.
    fn ask_permission(
        view: &WebView,
        request: PermissionRequest,
        kind: PermissionKind,
        origin: String,
        permissions: PermissionManager,
    ) {
        let dialog = gtk::Window::builder()
            .modal(true)
            .title(rust_i18n::t!("permission.title").as_ref())
            .default_width(420)
            .build();

        if let Some(root) = view.root()
            && let Ok(parent) = root.downcast::<gtk::Window>()
        {
            dialog.set_transient_for(Some(&parent));
        }

        // Escape dismisses the prompt, which counts as "not allowed".
        crate::ui::window_controls::close_on_escape(&dialog);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);

        content.set_margin_top(18);
        content.set_margin_bottom(18);
        content.set_margin_start(18);
        content.set_margin_end(18);

        let message = gtk::Label::new(Some(&rust_i18n::t!(
            "permission.message",
            host = origin,
            capability = rust_i18n::t!(kind.label_key()).as_ref()
        )));

        message.set_wrap(true);
        message.set_halign(gtk::Align::Start);

        let remember = gtk::CheckButton::with_label(&rust_i18n::t!("permission.remember"));
        let remember_status = gtk::Label::new(None);
        remember_status.add_css_class("dim-label");
        remember_status.set_halign(gtk::Align::Start);
        remember_status.set_wrap(true);
        remember_status.set_visible(false);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);

        let block = gtk::Button::with_label(&rust_i18n::t!("permission.block"));
        let allow = gtk::Button::with_label(&rust_i18n::t!("permission.allow"));
        allow.add_css_class("suggested-action");

        buttons.append(&block);
        buttons.append(&allow);

        content.append(&message);
        content.append(&remember);
        content.append(&remember_status);
        content.append(&buttons);

        // Answered tracks whether Allow/Block ran: if the dialog is
        // dismissed any other way (window manager close), the request must
        // still be denied explicitly instead of left hanging.
        let answered = Rc::new(Cell::new(false));

        {
            // Weak: the button is a child of `content`/`dialog`, so a strong
            // capture here would make `dialog -> content -> button -> handler
            // -> dialog` a GObject refcount cycle that never finalizes.
            let dialog = dialog.downgrade();
            let view = view.downgrade();
            let permissions = permissions.clone();
            let origin = origin.clone();
            let remember = remember.clone();
            let remember_status = remember_status.clone();
            let request = request.clone();
            let answered = answered.clone();

            allow.connect_clicked(move |_| {
                answered.set(true);

                let current_origin = view
                    .upgrade()
                    .map(|view| Self::permission_origin(&view))
                    .unwrap_or_default();

                if !Self::verdict_applies_to(&origin, &current_origin) {
                    // Navigated while the prompt was open: deny the stale
                    // request and remember nothing for the new page.
                    request.deny();

                    if let Some(dialog) = dialog.upgrade() {
                        dialog.close();
                    }

                    return;
                }

                let mut remember_failed = false;
                if remember.is_active()
                    && let Err(error) = permissions.remember(&origin, kind, true)
                {
                    remember_failed = true;
                    eprintln!(
                        "Permission allowed for this session only; could not remember it: {error}"
                    );
                    remember_status.set_text(&rust_i18n::t!("permission.remember_failed"));
                    remember_status.set_visible(true);
                }

                request.allow();

                if let Some(dialog) = dialog.upgrade() {
                    if remember_failed {
                        let dialog = dialog.downgrade();
                        gtk::glib::timeout_add_seconds_local_once(3, move || {
                            if let Some(dialog) = dialog.upgrade() {
                                dialog.close();
                            }
                        });
                    } else {
                        dialog.close();
                    }
                }
            });
        }

        {
            let dialog = dialog.downgrade();
            let view = view.downgrade();
            let permissions = permissions.clone();
            let remember = remember.clone();
            let remember_status = remember_status.clone();
            let request = request.clone();
            let answered = answered.clone();

            block.connect_clicked(move |_| {
                answered.set(true);

                let current_origin = view
                    .upgrade()
                    .map(|view| Self::permission_origin(&view))
                    .unwrap_or_default();

                let mut remember_failed = false;
                if Self::verdict_applies_to(&origin, &current_origin)
                    && remember.is_active()
                    && let Err(error) = permissions.remember(&origin, kind, false)
                {
                    remember_failed = true;
                    eprintln!(
                        "Permission blocked for this session only; could not remember it: {error}"
                    );
                    remember_status.set_text(&rust_i18n::t!("permission.remember_failed"));
                    remember_status.set_visible(true);
                }

                request.deny();

                if let Some(dialog) = dialog.upgrade() {
                    if remember_failed {
                        let dialog = dialog.downgrade();
                        gtk::glib::timeout_add_seconds_local_once(3, move || {
                            if let Some(dialog) = dialog.upgrade() {
                                dialog.close();
                            }
                        });
                    } else {
                        dialog.close();
                    }
                }
            });
        }

        // If the tab/window is destroyed while the prompt is open, the
        // modal must not outlive it: close it (which denies the request).
        let destroy_handler: Rc<RefCell<Option<gtk::glib::SignalHandlerId>>> =
            Rc::new(RefCell::new(None));

        {
            let dialog_weak = dialog.downgrade();

            let id = view.connect_destroy(move |_| {
                if let Some(dialog) = dialog_weak.upgrade() {
                    dialog.close();
                }
            });

            *destroy_handler.borrow_mut() = Some(id);
        }

        {
            let request = request.clone();
            let answered = answered.clone();
            let view = view.clone();
            let destroy_handler = destroy_handler.clone();

            dialog.connect_close_request(move |_| {
                if !answered.get() {
                    answered.set(true);
                    request.deny();
                }

                if let Some(id) = destroy_handler.borrow_mut().take() {
                    view.disconnect(id);
                }

                gtk::glib::Propagation::Proceed
            });
        }

        dialog.set_child(Some(&content));
        dialog.present();
    }

    fn wire_permissions(
        view: &WebView,
        permissions: PermissionManager,
        clipboard_reads: Rc<dyn Fn() -> bool>,
    ) {
        view.connect_permission_request({
            let permissions = permissions.clone();
            let clipboard_reads = clipboard_reads.clone();

            move |view, request: &PermissionRequest| {
                // PermissionRequest is an interface; the concrete type name
                // tells us what is being asked for.
                let type_name = request.type_().name();

                let (is_display, is_audio, is_video) =
                    match request.downcast_ref::<webkit6::UserMediaPermissionRequest>() {
                        Some(media) => (
                            webkit6::functions::user_media_permission_is_for_display_device(media),
                            media.is_for_audio_device(),
                            media.is_for_video_device(),
                        ),
                        None => (false, false, false),
                    };

                let kind =
                    PermissionKind::classify_request(type_name, is_display, is_audio, is_video);

                if !kind.needs_prompt() {
                    match kind {
                        // Harmless and games need it: granted silently.
                        PermissionKind::PointerLock => request.allow(),
                        // Unknown kinds stay denied so the JS promise
                        // settles instead of hanging the page forever.
                        _ => {
                            eprintln!("Denied unknown web permission: {}", request.type_().name());
                            request.deny();
                        }
                    }

                    return true;
                }

                let origin = Self::permission_origin(view);

                if let Some(allowed) = permissions.remembered(&origin, kind) {
                    if allowed {
                        request.allow();
                    } else {
                        request.deny();
                    }

                    return true;
                }

                // Settings → Privacy: clipboard reads need no per-site prompt
                // while enabled. WebKit still requires transient user
                // activation and a secure context, and writes stay
                // gesture-gated (`javascript_can_access_clipboard(false)`).
                if kind == PermissionKind::Clipboard
                    && clipboard_read_without_prompt(&origin, clipboard_reads())
                {
                    request.allow();

                    return true;
                }

                Self::ask_permission(view, request.clone(), kind, origin, permissions.clone());

                true
            }
        });

        view.connect_query_permission_state({
            let permissions = permissions.clone();
            let clipboard_reads = clipboard_reads.clone();

            move |view, query| {
                // Report a remembered verdict so sites see the real state
                // instead of always being told "prompt". Kinds we never
                // remember (or the hostless generic origin) stay Prompt so
                // the page still asks.
                let kind = query
                    .name()
                    .as_deref()
                    .map(PermissionKind::classify_query)
                    .unwrap_or(PermissionKind::Other);

                let origin = Self::permission_origin(view);

                let state = match permissions.remembered(&origin, kind) {
                    Some(true) => PermissionState::Granted,
                    Some(false) => PermissionState::Denied,
                    None if kind == PermissionKind::Clipboard
                        && clipboard_read_without_prompt(&origin, clipboard_reads()) =>
                    {
                        PermissionState::Granted
                    }
                    None => PermissionState::Prompt,
                };

                query.finish(state);

                true
            }
        });
    }

    fn wire_dialogs(view: &WebView, log_budget: ViewLogBudget) {
        let dialog_burst = new_popup_burst();

        view.connect_script_dialog(move |view, dialog| {
            // alert()/confirm() get a real, non-blocking dialog attached to
            // the window (the old auto-answer made every "Are you sure?"
            // fail). prompt()/beforeunload stay auto-handled so a page can
            // never trap the tab in a modal loop that looks like a hang.
            match dialog.dialog_type() {
                ScriptDialogType::Alert | ScriptDialogType::Confirm => {
                    let is_confirm = dialog.dialog_type() == ScriptDialogType::Confirm;

                    if !dialog_burst_ok(&dialog_burst, Instant::now()) {
                        log_rejection(&log_budget, || {
                            "Dismissed a script dialog: this page is showing too many".to_string()
                        });

                        // Answer from an idle callback: closing a dialog from
                        // inside its own signal handler does not release the
                        // page's (synchronous) script call.
                        let dialog = dialog.clone();

                        glib::idle_add_local_once(move || {
                            dialog.confirm_set_confirmed(false);
                            dialog.close();
                        });

                        return true;
                    }

                    let Some(parent) = view.root().and_downcast::<gtk::Window>() else {
                        // No window to attach to: fall back to the old behaviour.
                        dialog.confirm_set_confirmed(false);
                        dialog.close();

                        return true;
                    };

                    let host = view
                        .uri()
                        .and_then(|uri| gtk::glib::Uri::parse(&uri, gtk::glib::UriFlags::NONE).ok())
                        .and_then(|uri| uri.host().map(|host| host.to_string()))
                        .unwrap_or_default();

                    let buttons: Vec<String> = if is_confirm {
                        vec![
                            rust_i18n::t!("dialog.cancel").to_string(),
                            rust_i18n::t!("dialog.ok").to_string(),
                        ]
                    } else {
                        vec![rust_i18n::t!("dialog.ok").to_string()]
                    };

                    let ok_index = (buttons.len() - 1) as i32;

                    let alert = gtk::AlertDialog::builder()
                        .modal(true)
                        .message(dialog.message().map(|m| m.to_string()).unwrap_or_default())
                        .detail(host)
                        .buttons(buttons)
                        .default_button(ok_index)
                        .cancel_button(if is_confirm { 0 } else { ok_index })
                        .build();

                    let dialog = dialog.clone();

                    alert.choose(
                        Some(&parent),
                        None::<&gtk::gio::Cancellable>,
                        move |result| {
                            if is_confirm {
                                dialog.confirm_set_confirmed(
                                    matches!(result, Ok(index) if index == ok_index),
                                );
                            }

                            dialog.close();
                        },
                    );
                }
                ScriptDialogType::Prompt => {
                    let fallback = dialog
                        .prompt_get_default_text()
                        .map(|t| t.to_string())
                        .unwrap_or_default();

                    dialog.prompt_set_text(&fallback);
                    dialog.confirm_set_confirmed(false);
                    dialog.close();
                }
                ScriptDialogType::BeforeUnloadConfirm => {
                    // true = let the navigation proceed (never trap an SPA).
                    dialog.confirm_set_confirmed(true);
                    dialog.close();
                }
                _ => {
                    dialog.close();
                }
            }

            true
        });
    }

    fn error_page(title: &str, detail: &str, uri: &str) -> String {
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };

        let hint = rust_i18n::t!("error.hint").to_string();

        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <meta name=\"color-scheme\" content=\"light dark\">\
             <style>:root{{color-scheme:light dark}}\
             body{{font-family:system-ui,sans-serif;background:Canvas;color:CanvasText;\
             display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}}\
             .card{{max-width:560px;padding:32px;background:rgba(127,127,127,0.12);\
             border-radius:12px}}\
             h1{{font-size:20px}}code{{font-weight:600;word-break:break-all}}\
             p{{line-height:1.5}}</style></head><body><div class=\"card\">\
             <h1>{}</h1><p>{}</p><p><code>{}</code></p>\
             <p>{}</p>\
             </div></body></html>",
            esc(title),
            esc(detail),
            esc(uri),
            esc(&hint)
        )
    }

    /// Shows the generic load-failure page for a locally detected timeout
    /// (used by the navigation watchdog; WebKit itself has no load timeout).
    pub fn show_timeout_page(view: &WebView, uri: &str) {
        let title = rust_i18n::t!("error.load_title").to_string();
        let detail = rust_i18n::t!("error.timeout_detail").to_string();

        Self::mark_error_page(view, uri);

        view.load_alternate_html(&Self::error_page(&title, &detail, uri), uri, None);
    }

    /// Records, on the view, the URI whose load failed and for which an error
    /// page is now shown, so history recording can skip it.
    fn mark_error_page(view: &WebView, uri: &str) {
        const ERROR_PAGE_URI_KEY: &str = "axys-error-page-uri";

        unsafe {
            view.set_data(ERROR_PAGE_URI_KEY, uri.to_string());
        }
    }

    /// Returns true (and clears the mark) when `uri` is the URI of an error
    /// page currently shown in `view`. Successful loads of the same URI later
    /// are recorded normally because the mark is consumed here.
    pub fn take_error_page(view: &WebView, uri: &str) -> bool {
        const ERROR_PAGE_URI_KEY: &str = "axys-error-page-uri";

        let marked = unsafe {
            view.data::<String>(ERROR_PAGE_URI_KEY)
                .map(|stored| stored.as_ref().as_str() == uri)
                .unwrap_or(false)
        };

        if marked {
            unsafe {
                view.steal_data::<String>(ERROR_PAGE_URI_KEY);
            }
        }

        marked
    }

    /// Marks a view that is about to show a generated "view source"
    /// document. That document is loaded with the viewed page's URL as its
    /// base, so without the mark its load looked like a fresh visit to that
    /// page and every "view source" added a history entry.
    pub fn mark_source_view(view: &WebView) {
        unsafe {
            view.set_data(SOURCE_VIEW_KEY, true);
        }
    }

    /// Returns true (and clears the mark) for the load of a generated source
    /// document, so history recording skips exactly that load.
    pub fn take_source_view(view: &WebView) -> bool {
        unsafe { view.steal_data::<bool>(SOURCE_VIEW_KEY).is_some() }
    }

    /// Removes persistent website data (IndexedDB, local storage, DOM
    /// caches, …) of the given types from `manager`. The safe bindings omit
    /// `webkit_website_data_manager_clear`, so this calls the FFI directly.
    /// `on_done` reports success; pass `None` to only log failures.
    pub fn clear_website_data(
        manager: &webkit6::WebsiteDataManager,
        types: webkit6::WebsiteDataTypes,
        on_done: Option<Rc<dyn Fn(bool)>>,
    ) {
        // Ten years in microseconds: effectively "everything ever stored".
        const TEN_YEARS_US: i64 = 10 * 365 * 24 * 3600 * 1_000_000;

        unsafe extern "C" fn finished(
            source: *mut gtk::glib::gobject_ffi::GObject,
            result: *mut webkit6::gio::ffi::GAsyncResult,
            user_data: gtk::glib::ffi::gpointer,
        ) {
            let mut error = std::ptr::null_mut();

            let ok = unsafe {
                webkit6_sys::webkit_website_data_manager_clear_finish(
                    source as *mut _,
                    result,
                    &mut error,
                )
            } != 0;

            if !ok {
                let message = if error.is_null() {
                    "unknown error".to_string()
                } else {
                    unsafe { gtk::glib::Error::from_glib_full(error).to_string() }
                };

                eprintln!("Failed to clear website data: {message}");
            }

            if !user_data.is_null() {
                let callback: Box<Rc<dyn Fn(bool)>> = unsafe { Box::from_raw(user_data as *mut _) };

                callback(ok);
            }
        }

        let user_data = match on_done {
            Some(callback) => Box::into_raw(Box::new(callback)) as *mut std::ffi::c_void,
            None => std::ptr::null_mut(),
        };

        unsafe {
            webkit6_sys::webkit_website_data_manager_clear(
                manager.to_glib_none().0,
                types.into_glib(),
                TEN_YEARS_US,
                std::ptr::null_mut(),
                Some(finished),
                user_data,
            );
        }
    }

    fn wire_crash_recovery(view: &WebView) {
        view.connect_web_process_terminated(|view, reason| {
            let uri = view.uri().map(|u| u.to_string()).unwrap_or_default();

            // TerminatedByApi is us (or an extension) stopping the process on
            // purpose — not a crash, don't clobber the page.
            if reason == WebProcessTerminationReason::TerminatedByApi {
                return;
            }

            let (title, detail) = match reason {
                WebProcessTerminationReason::ExceededMemoryLimit => (
                    rust_i18n::t!("error.memory_title").to_string(),
                    rust_i18n::t!("error.memory_detail").to_string(),
                ),
                _ => (
                    rust_i18n::t!("error.crashed_title").to_string(),
                    rust_i18n::t!("error.crashed_detail").to_string(),
                ),
            };

            eprintln!(
                "Web process terminated ({reason:?}) on {}",
                log_safe_uri(&uri)
            );

            Self::mark_error_page(view, &uri);

            view.load_alternate_html(&Self::error_page(&title, &detail, &uri), &uri, None);
        });

        view.connect_load_failed(|view, event, failing_uri, error| {
            let message = error.message().to_string();
            let lower = message.to_ascii_lowercase();

            // Policy-change interruptions and user cancellations are part of
            // normal SPA navigation — showing an error page would break them.
            if lower.contains("interrupt") || lower.contains("cancell") || lower.contains("policy")
            {
                return false;
            }

            if event == LoadEvent::Committed && failing_uri.is_empty() {
                return false;
            }

            eprintln!(
                "Load failed ({event:?}) {}: {message}",
                log_safe_uri(failing_uri)
            );

            let title = rust_i18n::t!("error.load_title").to_string();

            Self::mark_error_page(view, failing_uri);

            view.load_alternate_html(
                &Self::error_page(&title, &message, failing_uri),
                failing_uri,
                None,
            );

            true
        });

        view.connect_load_failed_with_tls_errors(|view, failing_uri, _cert, _errors| {
            // A failing URL can carry a session token, a reset link or a query
            // full of personal data; the log only needs scheme and host.
            eprintln!("TLS failure on {}", log_safe_uri(failing_uri));

            let title = rust_i18n::t!("error.tls_title").to_string();
            let detail = rust_i18n::t!("error.tls_detail").to_string();

            Self::mark_error_page(view, failing_uri);

            view.load_alternate_html(
                &Self::error_page(&title, &detail, failing_uri),
                failing_uri,
                None,
            );

            true
        });
    }

    fn wire_notifications(view: &WebView, show_notification: Rc<dyn Fn(String, String)>) {
        view.connect_show_notification(move |_, notification| {
            let title = notification
                .title()
                .map(|title| title.to_string())
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| rust_i18n::t!("notification.untitled").to_string());

            let body = notification
                .body()
                .map(|body| body.to_string())
                .unwrap_or_default();

            show_notification(title, body);

            // Dismiss the web-side notification; the desktop one replaces it.
            notification.close();

            true
        });
    }

    fn wire_authentication(view: &WebView, on_authenticate: AuthenticateHandler) {
        view.connect_authenticate(move |view, request| {
            // The dialog is asynchronous, so claim the signal to stop WebKit
            // from cancelling the request while the user types.
            on_authenticate(view, request);

            true
        });
    }

    pub fn load(view: &WebView, uri: &str) {
        view.load_uri(uri);
    }

    pub fn reload(view: &WebView) {
        // If the web process is gone, reload() respawns it; bypass-cache
        // would do the same but slower, so plain reload is the right default.
        view.reload();
    }
}

#[cfg(test)]
mod tests {
    use super::is_attachment_disposition;

    #[test]
    fn only_the_attachment_disposition_forces_a_download() {
        assert!(is_attachment_disposition("attachment"));
        assert!(is_attachment_disposition("Attachment; filename=\"a.txt\""));
        assert!(is_attachment_disposition("  ATTACHMENT ;filename=x"));
        assert!(!is_attachment_disposition("inline"));
        assert!(!is_attachment_disposition(
            "inline; filename=\"attachment\""
        ));
        assert!(!is_attachment_disposition("attachments"));
        assert!(!is_attachment_disposition(""));
    }

    use super::*;

    const A: &str = "https://example.com/a";

    #[test]
    fn popup_guard_dedupes_create_plus_policy_pair() {
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
    }

    #[test]
    fn popup_guard_dedupes_in_either_order() {
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
    }

    #[test]
    fn popup_guard_allows_same_url_twice_from_one_signal() {
        // Two real window.open(A) calls must open two tabs.
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
    }

    #[test]
    fn popup_guard_allows_different_urls() {
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            "https://example.com/b",
            PopupSource::Policy
        ));
    }

    #[test]
    fn popup_guard_match_is_consumed() {
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
        // A later genuine opening of the same URL still works.
        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
    }

    #[test]
    fn popup_guard_expires() {
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));

        let stale = Instant::now()
            .checked_sub(Duration::from_secs(5))
            .unwrap_or_else(Instant::now);

        for entry in guard.borrow_mut().iter_mut() {
            entry.2 = stale;
        }

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
    }

    #[test]
    fn popup_guard_pairs_interleaved_popups() {
        // Two window.open() calls reported as create(A), create(B),
        // policy(A), policy(B) must yield exactly two openings, not four.
        let guard = new_popup_guard();

        const B: &str = "https://example.com/b";

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            B,
            PopupSource::Create
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            B,
            PopupSource::Policy
        ));
    }

    #[test]
    fn popup_guard_pairs_duplicate_ur_ls() {
        // create(A), create(A), policy(A), policy(A) = two real openings.
        let guard = new_popup_guard();

        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Create
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
        assert!(!BrowserEngine::popup_is_fresh(
            &guard,
            A,
            PopupSource::Policy
        ));
    }

    #[test]
    fn popups_need_a_user_gesture_and_a_web_url() {
        assert!(popup_allowed("https://example.com/x", true));
        assert!(popup_allowed("http://example.com/x", true));
        assert!(!popup_allowed("https://example.com/x", false));
        assert!(!popup_allowed("javascript:alert(1)", true));
        assert!(!popup_allowed("about:blank", true));
        assert!(!popup_allowed("blob:https://example.com/id", true));
        assert!(!popup_allowed("file:///etc/passwd", true));
    }

    #[test]
    fn popup_burst_limit_blocks_spam_and_recovers() {
        let burst = new_popup_burst();
        let start = Instant::now();

        for _ in 0..POPUP_BURST_LIMIT {
            assert!(popup_burst_ok(&burst, start));
        }

        assert!(!popup_burst_ok(&burst, start), "the next popup is spam");
        assert!(
            !popup_burst_ok(&burst, start + POPUP_BURST_WINDOW),
            "still inside the window at its very edge"
        );
        assert!(
            popup_burst_ok(
                &burst,
                start + POPUP_BURST_WINDOW + Duration::from_millis(1)
            ),
            "the window has passed: popups work again"
        );
    }

    #[test]
    fn popup_without_gesture_never_consumes_a_burst_slot() {
        let guard = new_popup_guard();
        let burst = new_popup_burst();

        for i in 0..50 {
            let uri = format!("https://spam.example/{i}");

            assert!(!may_open(&guard, &burst, &uri, false, PopupSource::Create));
        }

        assert!(burst.borrow().is_empty());
        assert!(guard.borrow().is_empty(), "nothing even reaches the guard");
        assert!(may_open(
            &guard,
            &burst,
            "https://ok.example/",
            true,
            PopupSource::Create
        ));
    }

    #[test]
    fn a_popup_reported_by_both_signals_uses_one_burst_slot() {
        let guard = new_popup_guard();
        let burst = new_popup_burst();

        for i in 0..POPUP_BURST_LIMIT {
            let uri = format!("https://site.example/{i}");

            assert!(may_open(&guard, &burst, &uri, true, PopupSource::Create));
            assert!(
                !may_open(&guard, &burst, &uri, true, PopupSource::Policy),
                "the paired signal is a duplicate"
            );
        }

        assert_eq!(burst.borrow().len(), POPUP_BURST_LIMIT);
        assert!(!may_open(
            &guard,
            &burst,
            "https://site.example/extra",
            true,
            PopupSource::Create
        ));
    }

    fn may_open(
        guard: &PopupGuard,
        burst: &PopupBurst,
        uri: &str,
        gesture: bool,
        source: PopupSource,
    ) -> bool {
        let budget = new_view_log_budget();

        BrowserEngine::popup_may_open(guard, burst, &budget, uri, gesture, source)
    }

    #[test]
    fn script_dialog_flood_is_cut_off_and_recovers() {
        let burst = new_popup_burst();
        let start = Instant::now();

        for _ in 0..DIALOG_BURST_LIMIT {
            assert!(dialog_burst_ok(&burst, start));
        }

        assert!(
            !dialog_burst_ok(&burst, start),
            "an alert() loop is cut off"
        );
        assert!(!dialog_burst_ok(&burst, start + Duration::from_secs(9)));
        assert!(
            dialog_burst_ok(
                &burst,
                start + DIALOG_BURST_WINDOW + Duration::from_millis(1)
            ),
            "a page that calms down gets its dialogs back"
        );
    }

    #[test]
    fn popup_and_dialog_limits_do_not_share_state() {
        let popups = new_popup_burst();
        let dialogs = new_popup_burst();
        let now = Instant::now();

        for _ in 0..POPUP_BURST_LIMIT {
            assert!(popup_burst_ok(&popups, now));
        }

        assert!(!popup_burst_ok(&popups, now));
        assert!(dialog_burst_ok(&dialogs, now));
    }

    #[test]
    fn only_mail_and_phone_links_skip_the_confirmation() {
        assert!(!external_needs_confirmation("mailto:a@example.com"));
        assert!(!external_needs_confirmation("MAILTO:a@example.com"));
        assert!(!external_needs_confirmation("tel:+34123456789"));
        assert!(!external_needs_confirmation("sms:+34123456789"));
        assert!(external_needs_confirmation("ssh://host/"));
        assert!(external_needs_confirmation("smb://host/share"));
        assert!(external_needs_confirmation("vnc://host"));
        assert!(external_needs_confirmation("steam://run/1"));
        assert!(external_needs_confirmation("mailto.evil://x"));
    }

    #[test]
    fn dialog_text_is_shortened_on_a_char_boundary() {
        assert_eq!(shorten_for_dialog("short", 10), "short");
        assert_eq!(shorten_for_dialog("abcdef", 3), "abc…");

        let accents = "ñ".repeat(50);

        assert_eq!(shorten_for_dialog(&accents, 5).chars().count(), 6);
    }

    #[test]
    fn logged_urls_drop_path_query_and_credentials() {
        assert_eq!(
            log_safe_uri("https://example.com/path?token=secret#fragment"),
            "https://example.com"
        );
        assert_eq!(
            log_safe_uri("https://user:password@example.com:8443/x"),
            "https://example.com:8443"
        );
        assert_eq!(log_safe_uri("ssh://user@host/etc/passwd"), "ssh://host");
        assert_eq!(log_safe_uri("https://[::1]:8080/x"), "https://[::1]:8080");
        assert_eq!(log_safe_uri("mailto:someone@example.com"), "mailto:…");
        assert_eq!(log_safe_uri("https://"), "https://…");
        assert_eq!(log_safe_uri("not a url"), "(url)");
    }

    #[test]
    fn rejection_logs_are_capped_per_view() {
        let budget = new_view_log_budget();

        for _ in 0..VIEW_LOG_LIMIT {
            assert!(take_log_slot(&budget));
        }

        for _ in 0..10 {
            assert!(
                !take_log_slot(&budget),
                "a page cannot flood the journal after the budget is spent"
            );
        }

        assert_eq!(budget.get(), VIEW_LOG_LIMIT);
    }

    #[test]
    fn verdicts_only_apply_to_the_origin_that_prompted() {
        let prompted = "https://example.com:443";

        assert!(BrowserEngine::verdict_applies_to(prompted, prompted));

        // Navigating to another site (or port) while the prompt is open
        // must not let the answer leak to the new page.
        assert!(!BrowserEngine::verdict_applies_to(
            prompted,
            "https://evil.example:443"
        ));
        assert!(!BrowserEngine::verdict_applies_to(
            prompted,
            "http://example.com:80"
        ));
        assert!(!BrowserEngine::verdict_applies_to(prompted, ""));
    }
}

/// Returns the page's scroll offset as `"x,y"`. Works whether the engine
/// scrolls `document.scrollingElement`, `documentElement` or `body`.
const SCROLL_POSITION_SCRIPT: &str = "(function(){var e=document.scrollingElement||document.documentElement||document.body;return (window.scrollX||(e?e.scrollLeft:0)) + ',' + (window.scrollY||(e?e.scrollTop:0));})()";

/// A script that scrolls the page to `(x, y)` in CSS pixels.
fn scroll_to_script(x: f64, y: f64) -> String {
    format!(
        "(function(){{var x={x},y={y};window.scrollTo(x,y);var e=document.scrollingElement||document.documentElement;if(e){{e.scrollLeft=x;e.scrollTop=y;}}if(document.body){{document.body.scrollLeft=x;document.body.scrollTop=y;}}}})()"
    )
}

/// Reads a page's scroll offset in CSS pixels.
pub(crate) fn scroll_position(view: &WebView, done: impl FnOnce(f64, f64) + 'static) {
    type Sink = Rc<RefCell<Option<Box<dyn FnOnce(f64, f64)>>>>;

    let pending: Sink = Rc::new(RefCell::new(Some(Box::new(done))));

    view.evaluate_javascript(
        SCROLL_POSITION_SCRIPT,
        None,
        None,
        gtk::gio::Cancellable::NONE,
        move |result| {
            let (x, y) = match result {
                Ok(value) => parse_scroll(&value.to_str()),
                Err(_) => (0.0, 0.0),
            };

            if let Some(done) = pending.borrow_mut().take() {
                done(x, y);
            }
        },
    );
}

/// Scrolls a page to a position in CSS pixels.
pub(crate) fn scroll_to(view: &WebView, x: f64, y: f64) {
    view.evaluate_javascript(
        &scroll_to_script(x, y),
        None,
        None,
        gtk::gio::Cancellable::NONE,
        |_| {},
    );
}

/// Parses the `"scrollX,scrollY"` string returned by the engine script.
fn parse_scroll(text: &str) -> (f64, f64) {
    let mut parts = text.split(',');
    let x = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let y = parts
        .next()
        .and_then(|part| part.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);

    (x, y)
}

#[cfg(test)]
mod scroll_tests {
    #[test]
    fn scroll_text_parses_offsets_and_defaults_bad_input_to_zero() {
        assert_eq!(super::parse_scroll("12,340"), (12.0, 340.0));
        assert_eq!(super::parse_scroll("0,0"), (0.0, 0.0));
        assert_eq!(super::parse_scroll("12.5, 340.25"), (12.5, 340.25));
        assert_eq!(super::parse_scroll(""), (0.0, 0.0));
        assert_eq!(super::parse_scroll("garbage"), (0.0, 0.0));
        assert_eq!(super::parse_scroll("5,NaN"), (5.0, 0.0));
    }
}
