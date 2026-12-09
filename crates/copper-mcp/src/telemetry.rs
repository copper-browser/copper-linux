//! Opt-in agent telemetry (`Fork/MCP/AgentTelemetry.swift`), comparing direct
//! `browser_*` calls, Jev Turbo, and MX (Memex).
//!
//! Disabled by default (`agentTelemetryEnabled == false` in `intelligence.json`):
//! when off, zero disk writes, zero network calls, zero timers. Records only
//! timings, step counts, outcome, coarse blocked/failure reason, last op, model
//! ids, Copper version, `deviceClass` (`"Linux"` / `"Windows"` / `"macOS"`),
//! bare `siteHost`, and scrubbed coarse `siteArea` (at most 2 lowercase path
//! segments with numeric/UUID/hash/email/long segments replaced by `:id`) —
//! never query strings, fragments, page text, or secrets.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use copper_core::Store;
use copper_core::date::IsoDate;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::host::TabId;
use crate::intelligence::{Keys, Net};

pub const MAX_FILE_BYTES: usize = 5 * 1024 * 1024;
pub const IDLE_GAP: Duration = Duration::from_secs(30);
pub const TAKEOVER_WINDOW: Duration = Duration::from_secs(30);
pub const MAX_EPISODE_STEPS: usize = 50;
pub const POST_TIMEOUT: Duration = Duration::from_secs(3);

pub const DIRECT_TOOLS: &[&str] = &[
    "browser_click",
    "browser_mouse_click_xy",
    "browser_type",
    "browser_fill_form",
    "browser_select_option",
    "browser_press_key",
    "browser_hover",
    "browser_drag",
    "browser_scroll",
    "browser_navigate",
    "browser_navigate_back",
    "browser_navigate_forward",
    "browser_snapshot",
    "browser_take_screenshot",
    "browser_get_text",
    "browser_find",
    "browser_evaluate",
    "browser_wait_for",
    "browser_sign_in",
    "browser_autofill",
    "browser_handle_dialog",
    "browser_file_upload",
];

pub const TAKEOVER_TOOLS: &[&str] = &[
    "browser_click",
    "browser_mouse_click_xy",
    "browser_type",
    "browser_fill_form",
    "browser_select_option",
    "browser_press_key",
    "browser_snapshot",
    "browser_sign_in",
    "browser_autofill",
];

pub fn is_direct_tool(name: &str) -> bool {
    DIRECT_TOOLS.contains(&name)
}

fn is_takeover_tool(name: &str) -> bool {
    TAKEOVER_TOOLS.contains(&name)
}

pub fn device_class() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Linux"
    }
}

pub fn default_file_path() -> PathBuf {
    Store::from_env().paths().data.join("agent-telemetry.jsonl")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "jev-turbo")]
    JevTurbo,
    #[serde(rename = "mx")]
    Mx,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Direct, Mode::JevTurbo, Mode::Mx];

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Direct => "direct",
            Mode::JevTurbo => "jev-turbo",
            Mode::Mx => "mx",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Blocked,
    Error,
    Budget,
    Ok,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockedReason {
    #[serde(rename = "captcha")]
    Captcha,
    #[serde(rename = "sms_2fa")]
    Sms2Fa,
    #[serde(rename = "passkey")]
    Passkey,
    #[serde(rename = "stuck_no_change")]
    StuckNoChange,
    #[serde(rename = "safety_wall")]
    SafetyWall,
    #[serde(rename = "model_blocked")]
    ModelBlocked,
    #[serde(rename = "other")]
    Other,
    #[default]
    #[serde(rename = "none")]
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureKind {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "scroll_loop")]
    ScrollLoop,
    #[serde(rename = "repeat_noop")]
    RepeatNoop,
    #[serde(rename = "step_cap")]
    StepCap,
    #[serde(rename = "target_covered")]
    TargetCovered,
    #[serde(rename = "captcha")]
    Captcha,
    #[serde(rename = "sms_2fa")]
    Sms2Fa,
    #[serde(rename = "passkey")]
    Passkey,
    #[serde(rename = "safety_wall")]
    SafetyWall,
    #[serde(rename = "unsure")]
    Unsure,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "http_error")]
    HttpError,
    #[serde(rename = "other")]
    Other,
}

impl FailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureKind::None => "none",
            FailureKind::ScrollLoop => "scroll_loop",
            FailureKind::RepeatNoop => "repeat_noop",
            FailureKind::StepCap => "step_cap",
            FailureKind::TargetCovered => "target_covered",
            FailureKind::Captcha => "captcha",
            FailureKind::Sms2Fa => "sms_2fa",
            FailureKind::Passkey => "passkey",
            FailureKind::SafetyWall => "safety_wall",
            FailureKind::Unsure => "unsure",
            FailureKind::Timeout => "timeout",
            FailureKind::HttpError => "http_error",
            FailureKind::Other => "other",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub ts: String,
    pub mode: Mode,
    pub client_model: String,
    pub server_model: String,
    pub copper_version: String,
    pub device_class: String,
    pub site_host: String,
    #[serde(default)]
    pub site_area: String,
    #[serde(default)]
    pub last_op: String,
    pub duration_ms: f64,
    pub step_count: usize,
    pub mean_step_ms: f64,
    pub p95_step_ms: f64,
    pub outcome: Outcome,
    pub parent_takeover: bool,
    pub blocked: bool,
    pub blocked_reason: BlockedReason,
    #[serde(default)]
    pub failure_kind: FailureKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    pub runs: usize,
    pub median_duration_ms: f64,
    pub p95_duration_ms: f64,
    pub median_step_ms: f64,
    pub p95_step_ms: f64,
    pub mean_steps: f64,
    pub completion_rate: f64,
    pub blocked_rate: f64,
    pub parent_takeover_rate: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteAreaBucket {
    pub site_host: String,
    pub site_area: String,
    pub runs: usize,
    pub done_count: usize,
    pub failed_count: usize,
    pub blocked_count: usize,
    pub completion_rate: f64,
    pub blocked_rate: f64,
    pub top_failure: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub total: usize,
    pub by_mode: BTreeMap<String, Bucket>,
    pub by_model: BTreeMap<String, Bucket>,
    pub by_site_area: Vec<SiteAreaBucket>,
}

// MARK: - classification & privacy scrubbing

pub fn classify_mode(endpoint: &str, client_model: &str, server_model: &str) -> Mode {
    for raw in [server_model, client_model] {
        let m = raw.trim().to_ascii_lowercase();
        if m == "mx" || m.starts_with("mx-") || m == "memex" || m.starts_with("memex-") {
            return Mode::Mx;
        }
    }
    let ep = endpoint.trim().to_ascii_lowercase();
    if let Ok(url) = Url::parse(&ep) {
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        let path = url.path().to_ascii_lowercase();
        if host.contains("memex")
            || path.contains("/memex/")
            || path.ends_with("/memex")
            || path.contains("/mx/")
        {
            return Mode::Mx;
        }
    } else if ep.contains("memex") || ep.contains("/mx/") {
        return Mode::Mx;
    }
    Mode::JevTurbo
}

fn valid_web_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(trimmed.to_string())
}

/// Returns the remote collector URL ONLY when explicitly configured (via
/// local `telemetry_endpoint` or Copper Cloud `telemetry.endpoint`). Never
/// derives a collector URL from `jev_endpoint`, so telemetry is never posted to
/// a third-party System One vendor host.
pub fn resolved_endpoint(keys: &Keys) -> Option<String> {
    keys.telemetry_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(valid_web_url)
}

/// Bare lowercase ASCII hostname only — strips scheme, userinfo, port, path, query, fragment.
pub fn sanitize_host(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return String::new() };
    let mut s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return String::new();
    }
    if s.contains("://") {
        let Ok(url) = Url::parse(&s) else {
            return String::new();
        };
        s = url.host_str().unwrap_or("").to_ascii_lowercase();
    } else {
        if let Some(cut) = s.find(['/', '?', '#']) {
            s.truncate(cut);
        }
        if let Some(at) = s.rfind('@') {
            s = s[at + 1..].to_string();
        }
        if !s.starts_with('[')
            && let Some(colon) = s.find(':')
        {
            s.truncate(colon);
        }
    }
    let s = s.trim_matches('.');
    if s.is_empty()
        || s.len() > 128
        || !s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        || s.starts_with('.')
        || s.starts_with('-')
        || s.ends_with('.')
        || s.ends_with('-')
    {
        return String::new();
    }
    s.to_string()
}

pub fn sanitize_short_token(raw: &str, max_len: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | ':' | '/' | '+' | '-'))
        .take(max_len)
        .collect()
}

/// Generic structural URL path segments safe to retain in `siteArea`.
/// Anything outside this allow-list (usernames, person slugs like `/in/jane-doe`,
/// private repo/org names, order IDs, tokens) becomes `:id`.
const SAFE_AREA_WORDS: &[&str] = &[
    "about",
    "account",
    "accounts",
    "actions",
    "activity",
    "admin",
    "ads",
    "analytics",
    "api",
    "app",
    "apps",
    "archive",
    "articles",
    "auth",
    "bag",
    "billing",
    "blog",
    "boards",
    "book",
    "booking",
    "bookings",
    "browse",
    "buy",
    "calendar",
    "cart",
    "catalog",
    "categories",
    "category",
    "channels",
    "chat",
    "checkout",
    "client",
    "collections",
    "comments",
    "commit",
    "commits",
    "community",
    "company",
    "compare",
    "compose",
    "config",
    "confirm",
    "contact",
    "contacts",
    "create",
    "dashboard",
    "data",
    "deals",
    "detail",
    "details",
    "directory",
    "discover",
    "discussions",
    "doc",
    "docs",
    "document",
    "documents",
    "download",
    "downloads",
    "dp",
    "drive",
    "edit",
    "email",
    "emails",
    "events",
    "explore",
    "feed",
    "file",
    "files",
    "filter",
    "flights",
    "folder",
    "folders",
    "form",
    "forms",
    "forum",
    "gp",
    "group",
    "groups",
    "help",
    "history",
    "home",
    "hotels",
    "images",
    "in",
    "inbox",
    "index",
    "info",
    "insights",
    "install",
    "integrations",
    "inventory",
    "invite",
    "invoice",
    "invoices",
    "issue",
    "issues",
    "item",
    "items",
    "jobs",
    "join",
    "kids",
    "learn",
    "library",
    "list",
    "lists",
    "live",
    "locations",
    "login",
    "logout",
    "mail",
    "main",
    "main_page",
    "manage",
    "map",
    "maps",
    "market",
    "marketplace",
    "media",
    "member",
    "members",
    "men",
    "menu",
    "message",
    "messages",
    "metrics",
    "models",
    "music",
    "new",
    "newest",
    "news",
    "notes",
    "notifications",
    "oauth",
    "offers",
    "order",
    "orders",
    "org",
    "orgs",
    "overview",
    "page",
    "pages",
    "pay",
    "payment",
    "payments",
    "people",
    "permissions",
    "photos",
    "plan",
    "plans",
    "play",
    "playlist",
    "policies",
    "policy",
    "post",
    "posts",
    "preferences",
    "pricing",
    "privacy",
    "product",
    "products",
    "profile",
    "profiles",
    "project",
    "projects",
    "public",
    "pull",
    "pulls",
    "purchase",
    "purchases",
    "questions",
    "quote",
    "quotes",
    "read",
    "register",
    "releases",
    "repo",
    "repos",
    "repositories",
    "report",
    "reports",
    "request",
    "requests",
    "reset",
    "resources",
    "results",
    "review",
    "reviews",
    "runs",
    "s",
    "sale",
    "saved",
    "schedule",
    "search",
    "security",
    "select",
    "send",
    "sent",
    "service",
    "services",
    "sessions",
    "setting",
    "settings",
    "share",
    "shared",
    "shipping",
    "shop",
    "shopping",
    "sign-in",
    "sign-up",
    "signin",
    "signup",
    "spaces",
    "sr",
    "sso",
    "start",
    "status",
    "store",
    "stories",
    "subscribe",
    "subscriptions",
    "summary",
    "support",
    "tab",
    "tabs",
    "tag",
    "tags",
    "task",
    "tasks",
    "team",
    "teams",
    "templates",
    "terms",
    "thread",
    "threads",
    "tickets",
    "timeline",
    "tools",
    "top",
    "topics",
    "tracking",
    "travel",
    "trending",
    "trips",
    "u",
    "upload",
    "usage",
    "user",
    "users",
    "verify",
    "video",
    "videos",
    "view",
    "wallet",
    "watch",
    "wiki",
    "wishlist",
    "women",
    "work",
    "workflows",
    "workspace",
    "workspaces",
];

/// Coarse, strictly anonymized URL path area (max 2 segments, lowercase).
/// Strips query/fragment/userinfo; only keeps generic structural route words
/// from [`SAFE_AREA_WORDS`] and replaces everything else (usernames, person
/// slugs, repo names, IDs, tokens) with `:id`. Returns `""` for root `/` or
/// empty input.
pub fn sanitize_site_area(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return String::new() };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let path: String = if trimmed.contains("://") {
        let Ok(url) = Url::parse(trimmed) else {
            return String::new();
        };
        url.path().to_string()
    } else {
        let no_qf = trimmed.split(['?', '#']).next().unwrap_or("");
        if no_qf.starts_with('/') {
            no_qf.to_string()
        } else if let Some(idx) = no_qf.find('/') {
            no_qf[idx..].to_string()
        } else {
            return String::new();
        }
    };
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).take(2).collect();
    if segs.is_empty() {
        return String::new();
    }
    let scrubbed: Vec<String> = segs
        .into_iter()
        .map(|seg| {
            let lower = seg.to_ascii_lowercase();
            if SAFE_AREA_WORDS.contains(&lower.as_str()) {
                lower
            } else {
                ":id".to_string()
            }
        })
        .collect();
    format!("/{}", scrubbed.join("/"))
}

pub fn sanitize_op(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return String::new() };
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect()
}

pub fn categorize_blocked_reason(note: &str, blocked: bool) -> BlockedReason {
    if !blocked {
        return BlockedReason::None;
    }
    let n = note.trim().to_ascii_lowercase();
    if n.is_empty() {
        return BlockedReason::ModelBlocked;
    }
    let any = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if any(&[
        "captcha",
        "recaptcha",
        "hcaptcha",
        "turnstile",
        "human check",
        "human verification",
    ]) {
        return BlockedReason::Captcha;
    }
    if any(&[
        "sms",
        "2fa",
        "mfa",
        "otp",
        "two-factor",
        "authenticator",
        "verification code",
    ]) {
        return BlockedReason::Sms2Fa;
    }
    if any(&[
        "passkey",
        "webauthn",
        "touch id",
        "face id",
        "security key",
        "fido",
        "biometric",
    ]) {
        return BlockedReason::Passkey;
    }
    if any(&[
        "three actions",
        "changed nothing",
        "no progress",
        "no change",
        "stuck",
        "kept changing",
    ]) {
        return BlockedReason::StuckNoChange;
    }
    if any(&[
        "safety",
        "wire",
        "transfer",
        "phishing",
        "cross-origin",
        "prohibited",
        "untrusted",
        "payment",
        "policy",
    ]) {
        return BlockedReason::SafetyWall;
    }
    if any(&["jev said blocked", "blocked", "unsure", "cannot proceed"]) {
        return BlockedReason::ModelBlocked;
    }
    BlockedReason::Other
}

pub fn categorize_failure_kind(
    outcome: Outcome,
    status: &str,
    note: &str,
    blocked_reason: BlockedReason,
) -> FailureKind {
    if matches!(outcome, Outcome::Done | Outcome::Ok) && blocked_reason == BlockedReason::None {
        return FailureKind::None;
    }
    let n = note.trim().to_ascii_lowercase();
    let st = status.trim().to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if blocked_reason == BlockedReason::Captcha
        || any(&[
            "captcha",
            "recaptcha",
            "hcaptcha",
            "turnstile",
            "human check",
            "human verification",
        ])
    {
        return FailureKind::Captcha;
    }
    if blocked_reason == BlockedReason::Sms2Fa
        || any(&[
            "sms",
            "2fa",
            "mfa",
            "otp",
            "two-factor",
            "authenticator",
            "verification code",
        ])
    {
        return FailureKind::Sms2Fa;
    }
    if blocked_reason == BlockedReason::Passkey
        || any(&[
            "passkey",
            "webauthn",
            "touch id",
            "face id",
            "security key",
            "fido",
            "biometric",
        ])
    {
        return FailureKind::Passkey;
    }
    if blocked_reason == BlockedReason::SafetyWall
        || any(&[
            "safety",
            "wire",
            "transfer",
            "phishing",
            "cross-origin",
            "prohibited",
            "untrusted",
            "payment",
            "policy",
        ])
    {
        return FailureKind::SafetyWall;
    }
    if any(&["covered", "drawn over", "obscured"]) {
        return FailureKind::TargetCovered;
    }
    if any(&["scroll", "barren"]) {
        return FailureKind::ScrollLoop;
    }
    if any(&[
        "three actions",
        "changed nothing",
        "no progress",
        "no change",
        "clicked",
        "not clicked again",
        "not sent again",
        "repeat",
        "stale",
        "kept changing",
        "stuck",
    ]) {
        return FailureKind::RepeatNoop;
    }
    if outcome == Outcome::Budget
        || any(&[
            "budget",
            "action cap",
            "decision budget",
            "step cap",
            "max steps",
            "maxsteps",
        ])
    {
        return FailureKind::StepCap;
    }
    if any(&["timed out", "timeout", "time out"]) {
        return FailureKind::Timeout;
    }
    if any(&[
        "http ",
        "http_",
        "status 4",
        "status 5",
        "401",
        "403",
        "404",
        "429",
        "500",
        "502",
        "503",
        "504",
        "network",
        "connection",
        "could not connect",
        "server error",
    ]) {
        return FailureKind::HttpError;
    }
    if st == "unsure"
        || any(&[
            "unsure",
            "under 80%",
            "second look",
            "no confirmation shown",
        ])
    {
        return FailureKind::Unsure;
    }
    FailureKind::Other
}

fn round2(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else {
        (v * 100.0).round() / 100.0
    }
}

pub fn percentile(values: &[f64], p: f64) -> f64 {
    let mut sorted: Vec<f64> = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    if sorted.len() == 1 {
        return round2(sorted[0]);
    }
    let rank = (p.clamp(0.0, 100.0) / 100.0) * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let frac = rank - lo as f64;
    round2(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

#[allow(clippy::too_many_arguments)]
pub fn make_event(
    ts: Option<String>,
    mode: Mode,
    client_model: &str,
    server_model: &str,
    copper_version: &str,
    site_host: Option<&str>,
    site_area: Option<&str>,
    last_op: Option<&str>,
    duration_ms: f64,
    step_durations_ms: &[f64],
    step_count_override: Option<usize>,
    outcome: Outcome,
    parent_takeover: bool,
    blocked_reason: BlockedReason,
    failure_kind: Option<FailureKind>,
) -> Event {
    let clean: Vec<f64> = step_durations_ms
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .collect();
    let count = step_count_override.unwrap_or(clean.len()).min(10_000);
    let mean_ms = if !clean.is_empty() {
        round2(clean.iter().sum::<f64>() / clean.len() as f64)
    } else if count > 0 {
        round2(duration_ms / count as f64)
    } else {
        0.0
    };
    let p95_ms = if !clean.is_empty() {
        percentile(&clean, 95.0)
    } else {
        mean_ms
    };
    let is_blocked = outcome == Outcome::Blocked;
    let resolved_blocked = if is_blocked {
        if blocked_reason == BlockedReason::None {
            BlockedReason::ModelBlocked
        } else {
            blocked_reason
        }
    } else {
        BlockedReason::None
    };
    let resolved_failure = match failure_kind {
        Some(fk) => {
            if matches!(outcome, Outcome::Done | Outcome::Ok) && !is_blocked {
                FailureKind::None
            } else {
                fk
            }
        }
        None => categorize_failure_kind(outcome, "", "", resolved_blocked),
    };
    Event {
        ts: ts.unwrap_or_else(|| IsoDate::now().to_string()),
        mode,
        client_model: sanitize_short_token(client_model, 64),
        server_model: sanitize_short_token(server_model, 64),
        copper_version: sanitize_short_token(copper_version, 32),
        device_class: device_class().to_string(),
        site_host: sanitize_host(site_host),
        site_area: sanitize_site_area(site_area.or(site_host)),
        last_op: sanitize_op(last_op),
        duration_ms: round2(duration_ms),
        step_count: count,
        mean_step_ms: mean_ms,
        p95_step_ms: p95_ms,
        outcome,
        parent_takeover,
        blocked: is_blocked,
        blocked_reason: resolved_blocked,
        failure_kind: resolved_failure,
    }
}

// MARK: - storage & summary

pub fn append_local(event: &Event, path: &Path, max_bytes: usize) {
    let Ok(mut line) = serde_json::to_vec(event) else {
        return;
    };
    line.push(b'\n');
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path)
        && meta.len() as usize + line.len() > max_bytes
        && let Ok(existing) = fs::read(path)
    {
        let mid = existing.len() / 2;
        let cut = existing[mid..]
            .iter()
            .position(|b| *b == b'\n')
            .map(|p| mid + p + 1)
            .unwrap_or(existing.len());
        let mut kept = existing[cut..].to_vec();
        kept.extend_from_slice(&line);
        let tmp = path.with_extension("jsonl.tmp");
        if fs::write(&tmp, &kept).is_ok() {
            set_mode_600(&tmp);
            let _ = fs::rename(&tmp, path);
        }
        return;
    }
    let existed = path.exists();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(&line);
        if !existed {
            set_mode_600(path);
        }
    }
}

#[cfg(unix)]
fn set_mode_600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_mode_600(_path: &Path) {}

pub fn load_events(path: &Path) -> Vec<Event> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_slice::<Event>(l).ok())
        .collect()
}

pub fn aggregate_bucket(events: &[Event]) -> Bucket {
    let n = events.len();
    if n == 0 {
        return Bucket {
            runs: 0,
            median_duration_ms: 0.0,
            p95_duration_ms: 0.0,
            median_step_ms: 0.0,
            p95_step_ms: 0.0,
            mean_steps: 0.0,
            completion_rate: 0.0,
            blocked_rate: 0.0,
            parent_takeover_rate: 0.0,
        };
    }
    let durations: Vec<f64> = events.iter().map(|e| e.duration_ms).collect();
    let step_means: Vec<f64> = events
        .iter()
        .filter(|e| e.step_count > 0)
        .map(|e| e.mean_step_ms)
        .collect();
    let step_p95s: Vec<f64> = events
        .iter()
        .filter(|e| e.step_count > 0)
        .map(|e| e.p95_step_ms)
        .collect();
    let total_steps: usize = events.iter().map(|e| e.step_count).sum();
    let rate = |count: usize| ((count as f64 / n as f64) * 10_000.0).round() / 10_000.0;
    let done = events
        .iter()
        .filter(|e| matches!(e.outcome, Outcome::Done | Outcome::Ok) && !e.blocked)
        .count();
    let blocked = events
        .iter()
        .filter(|e| e.blocked || e.outcome == Outcome::Blocked)
        .count();
    let takeovers = events.iter().filter(|e| e.parent_takeover).count();
    Bucket {
        runs: n,
        median_duration_ms: percentile(&durations, 50.0),
        p95_duration_ms: percentile(&durations, 95.0),
        median_step_ms: percentile(&step_means, 50.0),
        p95_step_ms: percentile(&step_p95s, 95.0),
        mean_steps: ((total_steps as f64 / n as f64) * 100.0).round() / 100.0,
        completion_rate: rate(done),
        blocked_rate: rate(blocked),
        parent_takeover_rate: rate(takeovers),
    }
}

pub fn summarize(events: &[Event]) -> Summary {
    let mut by_mode: BTreeMap<String, Vec<Event>> = BTreeMap::new();
    let mut by_model: BTreeMap<String, Vec<Event>> = BTreeMap::new();
    let mut by_area: BTreeMap<(String, String), Vec<Event>> = BTreeMap::new();
    for e in events {
        by_mode
            .entry(e.mode.as_str().to_string())
            .or_default()
            .push(e.clone());
        let model_key = if !e.server_model.is_empty() {
            e.server_model.clone()
        } else if !e.client_model.is_empty() {
            e.client_model.clone()
        } else {
            e.mode.as_str().to_string()
        };
        by_model.entry(model_key).or_default().push(e.clone());
        if !e.site_host.is_empty() {
            by_area
                .entry((e.site_host.clone(), e.site_area.clone()))
                .or_default()
                .push(e.clone());
        }
    }
    let mut site_areas: Vec<SiteAreaBucket> = by_area
        .into_iter()
        .map(|((host, area), group)| {
            let n = group.len();
            let done = group
                .iter()
                .filter(|e| matches!(e.outcome, Outcome::Done | Outcome::Ok) && !e.blocked)
                .count();
            let blocked = group
                .iter()
                .filter(|e| e.blocked || e.outcome == Outcome::Blocked)
                .count();
            let failed = n.saturating_sub(done + blocked);
            let mut fail_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
            for ev in &group {
                if ev.failure_kind != FailureKind::None {
                    *fail_counts.entry(ev.failure_kind.as_str()).or_insert(0) += 1;
                }
            }
            let top_failure = fail_counts
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(k, _)| k.to_string())
                .unwrap_or_else(|| "-".to_string());
            let rate = |c: usize| {
                if n > 0 {
                    ((c as f64 / n as f64) * 10_000.0).round() / 10_000.0
                } else {
                    0.0
                }
            };
            SiteAreaBucket {
                site_host: host,
                site_area: area,
                runs: n,
                done_count: done,
                failed_count: failed,
                blocked_count: blocked,
                completion_rate: rate(done),
                blocked_rate: rate(blocked),
                top_failure,
            }
        })
        .collect();
    site_areas.sort_by(|a, b| {
        b.runs
            .cmp(&a.runs)
            .then_with(|| a.site_host.cmp(&b.site_host))
            .then_with(|| a.site_area.cmp(&b.site_area))
    });
    site_areas.truncate(15);
    Summary {
        total: events.len(),
        by_mode: by_mode
            .into_iter()
            .map(|(k, v)| (k, aggregate_bucket(&v)))
            .collect(),
        by_model: by_model
            .into_iter()
            .map(|(k, v)| (k, aggregate_bucket(&v)))
            .collect(),
        by_site_area: site_areas,
    }
}

pub fn format_table(summary: &Summary) -> String {
    if summary.total == 0 {
        return "No agent telemetry recorded yet. Enable Agent Telemetry in Settings › Agents (or `copper intelligence set --agent-telemetry on`).".to_string();
    }
    let format_grid = |title: &str, headers: &[&str], rows: &[Vec<String>], left_cols: &[usize]| {
        let mut widths: Vec<usize> = headers.iter().map(|h| h.len()).collect();
        for row in rows {
            for (i, cell) in row.iter().enumerate() {
                widths[i] = widths[i].max(cell.len());
            }
        }
        let render = |cols: &[String]| -> String {
            cols.iter()
                .enumerate()
                .map(|(i, c)| {
                    let pad = " ".repeat(widths[i].saturating_sub(c.len()));
                    if left_cols.contains(&i) {
                        format!("{c}{pad}")
                    } else {
                        format!("{pad}{c}")
                    }
                })
                .collect::<Vec<_>>()
                .join("  ")
        };
        let header_vec: Vec<String> = headers.iter().map(|s| s.to_string()).collect();
        let dashes = widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join("  ");
        let mut lines = vec![title.to_string(), render(&header_vec), dashes];
        for row in rows {
            lines.push(render(row));
        }
        lines.join("\n")
    };
    let fmt_dur = |ms: f64| {
        if ms < 1000.0 {
            format!("{ms:.0} ms")
        } else {
            format!("{:.2} s", ms / 1000.0)
        }
    };
    let mode_rows: Vec<Vec<String>> = Mode::ALL
        .iter()
        .filter_map(|m| {
            let b = summary.by_mode.get(m.as_str())?;
            if b.runs == 0 {
                return None;
            }
            Some(vec![
                m.as_str().to_string(),
                b.runs.to_string(),
                format!("{:.0} ms", b.median_step_ms),
                fmt_dur(b.median_duration_ms),
                format!("{:.1}%", b.completion_rate * 100.0),
                format!("{:.1}%", b.blocked_rate * 100.0),
                format!("{:.1}%", b.parent_takeover_rate * 100.0),
            ])
        })
        .collect();
    let mut sections = vec![format_grid(
        &format!(
            "Copper Agent Telemetry ({} run{})",
            summary.total,
            if summary.total == 1 { "" } else { "s" }
        ),
        &[
            "Mode",
            "Runs",
            "Med ms/step",
            "Med dur",
            "Done %",
            "Blocked %",
            "Takeover %",
        ],
        &mode_rows,
        &[0],
    )];
    let mut models: Vec<(&String, &Bucket)> = summary.by_model.iter().collect();
    models.sort_by(|a, b| b.1.runs.cmp(&a.1.runs).then_with(|| a.0.cmp(b.0)));
    let model_rows: Vec<Vec<String>> = models
        .into_iter()
        .map(|(key, b)| {
            vec![
                key.clone(),
                b.runs.to_string(),
                format!("{:.0} ms", b.median_step_ms),
                fmt_dur(b.median_duration_ms),
                format!("{:.1}%", b.completion_rate * 100.0),
                format!("{:.1}%", b.blocked_rate * 100.0),
                format!("{:.1}%", b.parent_takeover_rate * 100.0),
            ]
        })
        .collect();
    if !model_rows.is_empty() {
        sections.push(format_grid(
            "By Model",
            &[
                "Model",
                "Runs",
                "Med ms/step",
                "Med dur",
                "Done %",
                "Blocked %",
                "Takeover %",
            ],
            &model_rows,
            &[0],
        ));
    }
    if !summary.by_site_area.is_empty() {
        let site_rows: Vec<Vec<String>> = summary
            .by_site_area
            .iter()
            .map(|s| {
                let area = if s.site_area.is_empty() {
                    "/".to_string()
                } else {
                    s.site_area.clone()
                };
                vec![
                    s.site_host.clone(),
                    area,
                    s.runs.to_string(),
                    s.done_count.to_string(),
                    s.failed_count.to_string(),
                    s.blocked_count.to_string(),
                    format!("{:.1}%", s.completion_rate * 100.0),
                    s.top_failure.clone(),
                ]
            })
            .collect();
        sections.push(format_grid(
            "Top Sites & Areas (Success / Failure / Blocked)",
            &[
                "Site",
                "Area",
                "Runs",
                "Success",
                "Failure",
                "Blocked",
                "Done %",
                "Top Failure",
            ],
            &site_rows,
            &[0, 1, 7],
        ));
    }
    sections.join("\n\n")
}

// MARK: - episode tracker (direct grouping + parent takeover)

struct DirectEpisode {
    tab_id: TabId,
    site_host: String,
    site_area: String,
    last_op: String,
    started_at: Instant,
    last_step_at: Instant,
    step_durations_ms: Vec<f64>,
    had_error: bool,
    parent_takeover: bool,
    last_error_note: String,
}

#[derive(Default)]
pub struct Tracker {
    active_direct: Option<DirectEpisode>,
    recent_handoffs: HashMap<TabId, Instant>,
}

impl Tracker {
    pub fn drop_state(&mut self) {
        self.active_direct = None;
        self.recent_handoffs.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_direct_tool(
        &mut self,
        enabled: bool,
        name: &str,
        tab_id: Option<&TabId>,
        url: Option<&str>,
        duration_ms: f64,
        succeeded: bool,
        error_note: &str,
        copper_version: &str,
        now: Instant,
    ) -> Option<Event> {
        if !enabled {
            self.drop_state();
            return None;
        }
        if !is_direct_tool(name) {
            return None;
        }
        let tab_id = tab_id?;
        let clean_host = sanitize_host(url);
        let clean_area = sanitize_site_area(url);
        let clean_op = sanitize_op(Some(name));
        let mut emitted = None;
        if let Some(ep) = &self.active_direct
            && (&ep.tab_id != tab_id
                || now.saturating_duration_since(ep.last_step_at) > IDLE_GAP
                || ep.step_durations_ms.len() >= MAX_EPISODE_STEPS)
            && let Some(prev) = self.active_direct.take()
        {
            emitted = Some(build_direct_event(&prev, copper_version));
        }
        let mut takeover = false;
        if is_takeover_tool(name)
            && let Some(finished_at) = self.recent_handoffs.remove(tab_id)
            && now.saturating_duration_since(finished_at) <= TAKEOVER_WINDOW
        {
            takeover = true;
        }
        let step_ms = duration_ms.max(0.0);
        if let Some(cur) = &mut self.active_direct {
            cur.last_step_at = now;
            cur.step_durations_ms.push(step_ms);
            if !clean_host.is_empty() {
                cur.site_host = clean_host;
            }
            if !clean_area.is_empty() {
                cur.site_area = clean_area;
            }
            if !clean_op.is_empty() {
                cur.last_op = clean_op;
            }
            if !succeeded {
                cur.had_error = true;
                if !error_note.is_empty() {
                    cur.last_error_note = error_note.to_string();
                }
            }
            if takeover {
                cur.parent_takeover = true;
            }
        } else {
            let started = now
                .checked_sub(Duration::from_secs_f64(step_ms / 1000.0))
                .unwrap_or(now);
            self.active_direct = Some(DirectEpisode {
                tab_id: tab_id.clone(),
                site_host: clean_host,
                site_area: clean_area,
                last_op: clean_op,
                started_at: started,
                last_step_at: now,
                step_durations_ms: vec![step_ms],
                had_error: !succeeded,
                parent_takeover: takeover,
                last_error_note: if succeeded {
                    String::new()
                } else {
                    error_note.to_string()
                },
            });
        }
        emitted
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_handoff(
        &mut self,
        enabled: bool,
        tab_id: &TabId,
        url: Option<&str>,
        last_op: Option<&str>,
        endpoint: &str,
        client_model: &str,
        server_model: &str,
        copper_version: &str,
        duration_ms: f64,
        step_durations_ms: &[f64],
        step_count: usize,
        status: &str,
        note: &str,
        now: Instant,
    ) -> Vec<Event> {
        if !enabled {
            self.drop_state();
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(ep) = &self.active_direct
            && &ep.tab_id == tab_id
            && let Some(prev) = self.active_direct.take()
        {
            out.push(build_direct_event(&prev, copper_version));
        }
        let mode = classify_mode(endpoint, client_model, server_model);
        let outcome = match status.to_ascii_lowercase().as_str() {
            "done" => Outcome::Done,
            "blocked" | "unsure" => Outcome::Blocked,
            "budget" => Outcome::Budget,
            "error" => Outcome::Error,
            _ => Outcome::Ok,
        };
        let blocked_reason = categorize_blocked_reason(note, outcome == Outcome::Blocked);
        let failure_kind = categorize_failure_kind(outcome, status, note, blocked_reason);
        let effective_server = if server_model.is_empty() {
            client_model
        } else {
            server_model
        };
        out.push(make_event(
            None,
            mode,
            client_model,
            effective_server,
            copper_version,
            url,
            url,
            last_op,
            duration_ms,
            step_durations_ms,
            Some(step_count),
            outcome,
            false,
            blocked_reason,
            Some(failure_kind),
        ));
        if matches!(outcome, Outcome::Blocked | Outcome::Done | Outcome::Budget) {
            self.recent_handoffs.insert(tab_id.clone(), now);
            self.recent_handoffs
                .retain(|_, ts| now.saturating_duration_since(*ts) <= TAKEOVER_WINDOW * 2);
        }
        out
    }

    pub fn flush_if_idle(
        &mut self,
        enabled: bool,
        copper_version: &str,
        now: Instant,
    ) -> Option<Event> {
        if !enabled {
            self.drop_state();
            return None;
        }
        self.recent_handoffs
            .retain(|_, ts| now.saturating_duration_since(*ts) <= TAKEOVER_WINDOW * 2);
        if let Some(ep) = &self.active_direct
            && now.saturating_duration_since(ep.last_step_at) >= IDLE_GAP
            && let Some(prev) = self.active_direct.take()
        {
            return Some(build_direct_event(&prev, copper_version));
        }
        None
    }

    pub fn flush_all(&mut self, enabled: bool, copper_version: &str) -> Option<Event> {
        if !enabled {
            self.drop_state();
            return None;
        }
        self.active_direct
            .take()
            .map(|ep| build_direct_event(&ep, copper_version))
    }
}

fn build_direct_event(ep: &DirectEpisode, copper_version: &str) -> Event {
    let sum_steps: f64 = ep.step_durations_ms.iter().sum();
    let wall_ms = (ep
        .last_step_at
        .saturating_duration_since(ep.started_at)
        .as_secs_f64()
        * 1000.0)
        .max(sum_steps);
    let outcome = if ep.had_error {
        Outcome::Error
    } else {
        Outcome::Ok
    };
    let fk = categorize_failure_kind(outcome, "", &ep.last_error_note, BlockedReason::None);
    make_event(
        None,
        Mode::Direct,
        "direct",
        "direct",
        copper_version,
        Some(&ep.site_host),
        Some(&ep.site_area),
        Some(&ep.last_op),
        wall_ms,
        &ep.step_durations_ms,
        None,
        outcome,
        ep.parent_takeover,
        BlockedReason::None,
        Some(fk),
    )
}

/// Write an event locally and fire-and-forget POST to the configured collector
/// (if a collector endpoint and bearer key exist). Never blocks callers.
pub fn dispatch_event(event: &Event, keys: &Keys, net: Option<&Net>) {
    append_local(event, &default_file_path(), MAX_FILE_BYTES);
    let Some(net) = net else { return };
    let Some(url) = resolved_endpoint(keys) else {
        return;
    };
    let bearer = keys
        .telemetry_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| keys.jev_key.trim());
    if bearer.is_empty() {
        return;
    }
    let Ok(body) = serde_json::to_vec(event) else {
        return;
    };
    net.post_detached(url, bearer.to_string(), body, POST_TIMEOUT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_classification_and_endpoint_derivation() {
        assert_eq!(
            classify_mode(
                "https://memex.dev.exowatt.com/v1/systemone",
                "jev-latest",
                ""
            ),
            Mode::Mx
        );
        assert_eq!(
            classify_mode(
                "https://llm.dev.exowatt.com/memex/v1/systemone",
                "mx-latest",
                "mx-v6"
            ),
            Mode::Mx
        );
        assert_eq!(
            classify_mode(
                "https://api.typesafe.ai/v1/systemone",
                "jev-latest",
                "jev-1.14.0"
            ),
            Mode::JevTurbo
        );

        let mut keys = Keys {
            jev_endpoint: "https://api.typesafe.ai/v1/systemone".into(),
            ..Keys::default()
        };
        // Never derive a telemetry URL from jev_endpoint (prevents posting to
        // unconfigured third-party System One vendor hosts).
        assert_eq!(resolved_endpoint(&keys), None);
        keys.jev_endpoint = "https://memex.example.com/v1/systemone".into();
        assert_eq!(resolved_endpoint(&keys), None);
        keys.telemetry_endpoint = Some("https://collector.example.com/v1/telemetry".into());
        assert_eq!(
            resolved_endpoint(&keys).as_deref(),
            Some("https://collector.example.com/v1/telemetry")
        );
        keys.telemetry_endpoint = None;
        keys.jev_endpoint = "https://example.com/custom".into();
        assert_eq!(resolved_endpoint(&keys), None);
    }

    #[test]
    fn privacy_scrubbing_site_area_op_and_failure_kind() {
        assert_eq!(
            sanitize_host(Some(
                "https://alice:secret@GitHub.com:443/private/repo?otp=123456#top"
            )),
            "github.com"
        );
        assert_eq!(sanitize_site_area(Some("/")), "");
        assert_eq!(sanitize_site_area(Some("")), "");
        assert_eq!(sanitize_site_area(None), "");
        assert_eq!(
            sanitize_site_area(Some(
                "https://google.com/travel/flights/search?tfs=CBwQAh#top"
            )),
            "/travel/flights"
        );
        assert_eq!(
            sanitize_site_area(Some("https://amazon.com/dp/B09G9FPHY6/ref=sr_1_1?tag=abc")),
            "/dp/:id"
        );
        assert_eq!(
            sanitize_site_area(Some("/orders/12345678/receipt")),
            "/orders/:id"
        );
        assert_eq!(
            sanitize_site_area(Some("/users/alice@example.com/settings")),
            "/users/:id"
        );
        assert_eq!(
            sanitize_site_area(Some("/items/550e8400-e29b-41d4-a716-446655440000/edit")),
            "/items/:id"
        );
        assert_eq!(
            sanitize_site_area(Some("/tokens/abcdefabcdef/verify")),
            "/:id/:id"
        );
        assert_eq!(sanitize_site_area(Some("/in/janedoe")), "/in/:id");
        assert_eq!(
            sanitize_site_area(Some("/acme-corp/secret-repo/pulls")),
            "/:id/:id"
        );
        assert_eq!(
            sanitize_site_area(Some(
                "/docs/this-segment-is-way-longer-than-twenty-four-chars"
            )),
            "/docs/:id"
        );
        assert_eq!(sanitize_site_area(Some("/Pulls")), "/pulls");

        assert_eq!(
            sanitize_op(Some("SIGN_IN_OTP; DROP TABLE")),
            "SIGN_IN_OTPDROPTABLE"
        );
        assert_eq!(sanitize_op(Some("browser_click")), "browser_click");

        assert_eq!(
            categorize_failure_kind(Outcome::Done, "done", "", BlockedReason::None),
            FailureKind::None
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Blocked,
                "blocked",
                "Jev said BLOCKED after 4 scrolls that found nothing more",
                BlockedReason::ModelBlocked,
            ),
            FailureKind::ScrollLoop
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Blocked,
                "blocked",
                "Three actions in a row changed nothing",
                BlockedReason::StuckNoChange,
            ),
            FailureKind::RepeatNoop
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Blocked,
                "blocked",
                "Every control Jev chose had something drawn over it",
                BlockedReason::StuckNoChange,
            ),
            FailureKind::TargetCovered
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Budget,
                "budget",
                "Stopped at the 30-action cap",
                BlockedReason::None
            ),
            FailureKind::StepCap
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Error,
                "error",
                "Request timed out",
                BlockedReason::None
            ),
            FailureKind::Timeout
        );
        assert_eq!(
            categorize_failure_kind(
                Outcome::Error,
                "error",
                "http_502: bad gateway",
                BlockedReason::None
            ),
            FailureKind::HttpError
        );
    }

    #[test]
    fn toggle_off_writes_nothing_and_tracker_groups_and_detects_takeover() {
        let mut tracker = Tracker::default();
        let tab_a = TabId("tab-a".into());
        let tab_b = TabId("tab-b".into());
        let t0 = Instant::now();

        assert!(
            tracker
                .record_handoff(
                    false,
                    &tab_a,
                    Some("https://github.com/login"),
                    Some("BLOCKED"),
                    "https://memex.dev.exowatt.com/v1/systemone",
                    "mx-latest",
                    "mx-v6",
                    "0.8.1",
                    500.0,
                    &[250.0, 250.0],
                    2,
                    "blocked",
                    "SMS 2FA required",
                    t0,
                )
                .is_empty()
        );

        let mut events = tracker.record_handoff(
            true,
            &tab_a,
            Some("https://github.com/login/oauth?code=999"),
            Some("SIGN_IN_OTP"),
            "https://memex.dev.exowatt.com/v1/systemone",
            "mx-latest",
            "mx-v6",
            "0.8.1",
            600.0,
            &[200.0, 400.0],
            2,
            "blocked",
            "SMS 2FA required",
            t0,
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].site_host, "github.com");
        assert_eq!(events[0].site_area, "/login/oauth");
        assert_eq!(events[0].last_op, "SIGN_IN_OTP");
        assert_eq!(events[0].failure_kind, FailureKind::Sms2Fa);

        assert!(
            tracker
                .record_direct_tool(
                    true,
                    "browser_snapshot",
                    Some(&tab_a),
                    Some("https://github.com/login/oauth"),
                    80.0,
                    true,
                    "",
                    "0.8.1",
                    t0 + Duration::from_secs(4),
                )
                .is_none()
        );
        assert!(
            tracker
                .record_direct_tool(
                    true,
                    "browser_click",
                    Some(&tab_a),
                    Some("https://github.com/login/oauth"),
                    120.0,
                    true,
                    "",
                    "0.8.1",
                    t0 + Duration::from_secs(8),
                )
                .is_none()
        );
        // Switching to tab_b flushes tab_a's takeover episode
        if let Some(ev) = tracker.record_direct_tool(
            true,
            "browser_click",
            Some(&tab_b),
            Some("https://example.com/orders/98765/view"),
            90.0,
            false,
            "Request timed out",
            "0.8.1",
            t0 + Duration::from_secs(12),
        ) {
            events.push(ev);
        }
        if let Some(ev) = tracker.flush_all(true, "0.8.1") {
            events.push(ev);
        }
        assert_eq!(events.len(), 3);
        assert_eq!(events[1].mode, Mode::Direct);
        assert!(events[1].parent_takeover);
        assert_eq!(events[1].step_count, 2);
        assert_eq!(events[1].last_op, "browser_click");
        assert_eq!(events[2].site_area, "/orders/:id");
        assert_eq!(events[2].outcome, Outcome::Error);
        assert_eq!(events[2].failure_kind, FailureKind::Timeout);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent-telemetry.jsonl");
        for ev in &events {
            append_local(ev, &file, MAX_FILE_BYTES);
        }
        let loaded = load_events(&file);
        assert_eq!(loaded.len(), 3);
        let summary = summarize(&loaded);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.by_site_area.len(), 2);
        let table = format_table(&summary);
        assert!(table.contains("By Model"));
        assert!(table.contains("Top Sites & Areas (Success / Failure / Blocked)"));
        assert!(table.contains("/login/oauth"));
        assert!(table.contains("/orders/:id"));
        assert!(table.contains("timeout"));
    }

    #[test]
    fn cloud_connected_defaults_telemetry_on_unless_explicitly_disabled() {
        use crate::host::IntelligenceSource;
        use crate::intelligence::Effective;
        use copper_core::cloud::CloudProvided;
        use copper_core::intelligence::IntelligenceKeys;

        let cloud_connected = IntelligenceSource {
            local: IntelligenceKeys::default(),
            cloud: Some(CloudProvided::default()),
        };
        assert!(
            Effective::new(&cloud_connected, false)
                .keys
                .agent_telemetry_enabled
        );

        let standalone = IntelligenceSource {
            local: IntelligenceKeys::default(),
            cloud: None,
        };
        assert!(
            !Effective::new(&standalone, false)
                .keys
                .agent_telemetry_enabled
        );

        let explicit_off = IntelligenceSource {
            local: IntelligenceKeys {
                agent_telemetry_enabled: Some(false),
                ..IntelligenceKeys::default()
            },
            cloud: Some(CloudProvided::default()),
        };
        assert!(
            !Effective::new(&explicit_off, false)
                .keys
                .agent_telemetry_enabled
        );
    }
}
