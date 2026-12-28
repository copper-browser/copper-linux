//! The models Jev mode asks (Fork/Intelligence.swift): TypeSafe's Jev
//! (System One) for typed choices, and the router — an OpenAI-compatible
//! gateway, or the Claude account lane through the host — for free text.
//!
//! Keys: this machine's `intelligence.json` merged with what Copper Cloud
//! provides (`cloud-intelligence.json`), field by field as
//! `Intelligence.merge` does. Never log a key.
//!
//! A headless Copper (an agent's own browser, where the cloud's gateway is
//! out of reach) can name its router in the environment instead:
//! `COPPER_ROUTER_URL` and `COPPER_ROUTER_KEY` (both, or neither counts),
//! and optionally `COPPER_ROUTER_MODEL` for every tier. They beat both
//! files, and the sources say `env` ([`RouterOverride`]).
//!
//! Jev authenticates with `Authorization: Bearer <jevKey>` and a
//! `copper/<version>` user agent, POSTing `{model, state, questions}` to
//! `jevEndpoint` (default `https://api.typesafe.ai/v1/systemone`); the answer
//! is `{answers: {name: {choice, confidence, probabilities} | {noul} |
//! {score}}, usage}`. The router POSTs a chat completion to
//! `<routerURL>/v1/chat/completions` with `Authorization: Bearer <routerKey>`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use copper_core::cloud::CloudProvided;
use copper_core::intelligence::IntelligenceKeys;
use copper_core::{DataFile, Store};
use serde_json::{Map, Value, json};

use crate::host::IntelligenceSource;

pub mod check;

/// Where the model comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lane {
    /// An API key for the gateway.
    #[default]
    Key,
    /// The Claude account.
    Claude,
}

/// The three sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Haiku,
    #[default]
    Sonnet,
    Opus,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Haiku => "haiku",
            Tier::Sonnet => "sonnet",
            Tier::Opus => "opus",
        }
    }
    pub fn parse(s: &str) -> Option<Tier> {
        match s {
            "haiku" => Some(Tier::Haiku),
            "sonnet" => Some(Tier::Sonnet),
            "opus" => Some(Tier::Opus),
            _ => None,
        }
    }
}

pub const DEFAULT_JEV_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub const DEFAULT_JEV_MODEL: &str = "jev-latest";
pub const DEFAULT_ROUTER_URL: &str = "https://llm.dev.exowatt.com";

fn default_claude_models() -> BTreeMap<String, String> {
    [
        ("haiku", "claude-haiku-4-5"),
        ("sonnet", "claude-sonnet-5"),
        ("opus", "claude-opus-5-5"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

fn default_router_models() -> BTreeMap<String, String> {
    ["haiku", "sonnet", "opus"]
        .into_iter()
        .map(|t| (t.to_string(), t.to_string()))
        .collect()
}

/// `Intelligence.Keys`, decoded and defaulted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys {
    pub jev_key: String,
    pub jev_model: String,
    pub jev_endpoint: String,
    pub router_key: String,
    pub router_url: String,
    pub router_model: String,
    pub lane: Lane,
    pub tier: Tier,
    pub claude_models: BTreeMap<String, String>,
    pub router_models: BTreeMap<String, String>,
    /// Jev mode's text writer; empty: the chosen model.
    pub text_model: String,
    /// Jev mode's Fast mode (`jevFast`): runs take the shipped strategy.
    pub jev_fast: bool,
    /// Agent telemetry: explicit local choice when set, else ON whenever
    /// connected to Copper Cloud, OFF otherwise.
    pub agent_telemetry_enabled: bool,
    /// Explicit collector URL for remote Agent Telemetry POSTs; None = local-only
    /// (never derived from `jev_endpoint`).
    pub telemetry_endpoint: Option<String>,
    /// Optional bearer key for `telemetry_endpoint` (defaults to `jev_key` when None).
    pub telemetry_key: Option<String>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            jev_key: String::new(),
            jev_model: DEFAULT_JEV_MODEL.into(),
            jev_endpoint: DEFAULT_JEV_ENDPOINT.into(),
            router_key: String::new(),
            router_url: DEFAULT_ROUTER_URL.into(),
            router_model: "sonnet".into(),
            lane: Lane::Key,
            tier: Tier::Sonnet,
            claude_models: default_claude_models(),
            router_models: default_router_models(),
            text_model: String::new(),
            jev_fast: true,
            agent_telemetry_enabled: false,
            telemetry_endpoint: None,
            telemetry_key: None,
        }
    }
}

impl Keys {
    /// The file's fields with the Mac's defaults and name migration
    /// (`Keys.init(from:)`).
    pub fn from_file(file: &IntelligenceKeys) -> Keys {
        let fresh = Keys::default();
        let mut k = Keys {
            jev_key: file.jev_key.clone().unwrap_or_default(),
            jev_model: file.jev_model.clone().unwrap_or(fresh.jev_model),
            jev_endpoint: file.jev_endpoint.clone().unwrap_or(fresh.jev_endpoint),
            router_key: file.router_key.clone().unwrap_or_default(),
            router_url: file.router_url.clone().unwrap_or(fresh.router_url),
            router_model: file.router_model.clone().unwrap_or(fresh.router_model),
            lane: match file.lane.as_deref() {
                Some("claude") => Lane::Claude,
                _ => Lane::Key,
            },
            tier: file
                .tier
                .as_deref()
                .and_then(Tier::parse)
                .unwrap_or_default(),
            claude_models: fresh.claude_models,
            router_models: fresh.router_models,
            text_model: file.text_model.clone().unwrap_or_default(),
            jev_fast: file.jev_fast(),
            agent_telemetry_enabled: file.agent_telemetry_enabled(),
            telemetry_endpoint: file.telemetry_endpoint().map(str::to_string),
            telemetry_key: None,
        };
        if let Some(saved) = &file.claude_models {
            k.claude_models
                .extend(saved.iter().map(|(a, b)| (a.clone(), b.clone())));
        }
        if let Some(saved) = &file.router_models {
            k.router_models
                .extend(saved.iter().map(|(a, b)| (a.clone(), b.clone())));
        } else if family(&k.router_model).is_none() {
            k.router_models
                .insert("sonnet".into(), k.router_model.clone());
        }
        k.migrate_model_names();
        k
    }

    fn migrate_model_names(&mut self) {
        for name in self.router_models.values_mut() {
            *name = gateway_name(name);
        }
        for (tier, name) in self.claude_models.iter_mut() {
            *name = claude_name(name, Tier::parse(tier));
        }
        self.router_model = gateway_name(&self.router_model);
        let text = self.text_model.trim();
        if !text.is_empty() {
            self.text_model = match family(text) {
                Some(t) => t.name().to_string(),
                None => unprefixed(text),
            };
        }
    }
}

/// The tier a Claude model name belongs to, however it is spelled.
pub fn family(raw: &str) -> Option<Tier> {
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        regex::Regex::new(
            r"^(?:claude-)?(?:\d+(?:[.-]\d+)*-)?(haiku|sonnet|opus)(?:-\d+(?:[.-]\d+)*)?(?:-latest)?$",
        )
        .expect("valid pattern")
    });
    let mut name = unprefixed(raw).to_lowercase();
    if let Some(rest) = name.strip_prefix("anthropic/") {
        name = rest.to_string();
    }
    let caps = pattern.captures(&name)?;
    Tier::parse(caps.get(1)?.as_str())
}

/// Without phi's `exowatt/` provider prefix.
pub fn unprefixed(raw: &str) -> String {
    let name = raw.trim();
    if name.to_lowercase().starts_with("exowatt/") {
        name["exowatt/".len()..].to_string()
    } else {
        name.to_string()
    }
}

/// What the gateway is sent for a name.
pub fn gateway_name(raw: &str) -> String {
    match family(raw) {
        Some(t) => t.name().to_string(),
        None => unprefixed(raw),
    }
}

/// What the Claude-account lane is sent for a name.
pub fn claude_name(raw: &str, tier: Option<Tier>) -> String {
    let name = raw.trim();
    let fam = family(name).or(if name.is_empty() { tier } else { None });
    if let Some(f) = fam
        && let Some(current) = default_claude_models().get(f.name())
    {
        return current.clone();
    }
    unprefixed(name)
}

/// The name a tier is sent as on a lane.
pub fn name_for(tier: Tier, lane: Lane, keys: &Keys) -> String {
    if lane == Lane::Claude {
        return claude_name(
            keys.claude_models
                .get(tier.name())
                .map_or("", String::as_str),
            Some(tier),
        );
    }
    let named = keys.router_models.get(tier.name()).map_or("", |s| s.trim());
    if named.is_empty() {
        tier.name().to_string()
    } else {
        gateway_name(named)
    }
}

/// Resolve a tier name or pass a full model name through
/// (`Intelligence.model`); `keys` are the effective ones.
pub fn model(keys: &Keys, named: Option<&str>) -> String {
    let candidate = named.unwrap_or("").trim();
    if !candidate.is_empty() {
        if let Some(t) = family(candidate) {
            return name_for(t, keys.lane, keys);
        }
        return if keys.lane == Lane::Key {
            unprefixed(candidate)
        } else {
            candidate.to_string()
        };
    }
    name_for(keys.tier, keys.lane, keys)
}

fn web(s: Option<&str>) -> Option<String> {
    let v = s.unwrap_or("").trim();
    let url = url::Url::parse(v).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host().is_some()).then(|| v.to_string())
}

/// This machine's keys merged with Copper Cloud's, and where each came
/// from (`Intelligence.merge`).
pub fn merge(local: &Keys, cloud: Option<&CloudProvided>) -> (Keys, BTreeMap<String, String>) {
    let fresh = Keys::default();
    let mut out = local.clone();
    let mut sources = BTreeMap::new();
    let mut src = |k: &str, v: &str| {
        sources.insert(k.to_string(), v.to_string());
    };
    let trimmed = |s: Option<&str>| s.unwrap_or("").trim().to_string();
    let custom = |value: &str, standard: &str| {
        let v = value.trim();
        !v.is_empty() && v.trim_matches('/') != standard.trim_matches('/')
    };
    let cloud_jev = cloud.and_then(|c| c.jev.as_ref());
    let cloud_router = cloud.and_then(|c| c.router.as_ref());

    // Jev
    let jev_source = if !local.jev_key.trim().is_empty() {
        "local"
    } else if !trimmed(cloud_jev.and_then(|j| j.key.as_deref())).is_empty() {
        out.jev_key = trimmed(cloud_jev.and_then(|j| j.key.as_deref()));
        "cloud"
    } else {
        "none"
    };
    src("jevKey", jev_source);
    if custom(&local.jev_endpoint, &fresh.jev_endpoint) {
        src("jevEndpoint", "local");
    } else if jev_source == "cloud"
        && let Some(endpoint) = web(cloud_jev.and_then(|j| j.endpoint.as_deref()))
    {
        out.jev_endpoint = endpoint;
        src("jevEndpoint", "cloud");
    } else {
        out.jev_endpoint = fresh.jev_endpoint.clone();
        src("jevEndpoint", "default");
    }
    if custom(&local.jev_model, &fresh.jev_model) {
        src("jevModel", "local");
    } else if !trimmed(cloud_jev.and_then(|j| j.model.as_deref())).is_empty() {
        out.jev_model = trimmed(cloud_jev.and_then(|j| j.model.as_deref()));
        src("jevModel", "cloud");
    } else {
        out.jev_model = fresh.jev_model.clone();
        src("jevModel", "default");
    }

    // The router: the cloud's gateway key wins the key, its address and the lane.
    let router_source = if !trimmed(cloud_router.and_then(|r| r.key.as_deref())).is_empty() {
        out.router_key = trimmed(cloud_router.and_then(|r| r.key.as_deref()));
        "cloud"
    } else if !local.router_key.trim().is_empty() {
        "local"
    } else {
        "none"
    };
    src("routerKey", router_source);
    if router_source == "cloud" {
        out.lane = Lane::Key;
        src("lane", "cloud");
    } else {
        src("lane", "local");
    }
    if router_source == "cloud"
        && let Some(url) = web(cloud_router.and_then(|r| r.url.as_deref()))
    {
        out.router_url = url;
        src("routerURL", "cloud");
    } else if custom(&local.router_url, &fresh.router_url) {
        src("routerURL", "local");
    } else {
        out.router_url = fresh.router_url.clone();
        src("routerURL", "default");
    }
    let cloud_tel = cloud.and_then(|c| c.telemetry.as_ref());
    if let Some(ep) = web(local.telemetry_endpoint.as_deref()) {
        out.telemetry_endpoint = Some(ep);
        out.telemetry_key = local
            .telemetry_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    } else if let Some(ep) = web(cloud_tel.and_then(|t| t.endpoint.as_deref())) {
        out.telemetry_endpoint = Some(ep);
        out.telemetry_key = cloud_tel
            .and_then(|t| t.key.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    } else {
        out.telemetry_endpoint = None;
        out.telemetry_key = None;
    }
    (out, sources)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// `path` is there but doesn't read as [`IntelligenceKeys`].
fn unreadable(path: &Path) -> bool {
    path.exists() && read_json::<IntelligenceKeys>(path).is_none()
}

/// `intelligence.json` and `cloud-intelligence.json`, read without side
/// effects (an unreadable file reads as absent).
pub fn read_files(store: &Store) -> IntelligenceSource {
    IntelligenceSource {
        local: read_json(&store.path(DataFile::Intelligence)).unwrap_or_default(),
        cloud: read_json(&store.path(DataFile::CloudIntelligence)),
    }
}

pub const ROUTER_URL_ENV: &str = "COPPER_ROUTER_URL";
pub const ROUTER_KEY_ENV: &str = "COPPER_ROUTER_KEY";
pub const ROUTER_MODEL_ENV: &str = "COPPER_ROUTER_MODEL";

/// A router named by the environment: an OpenAI-compatible gateway that
/// beats both `intelligence.json` and the cloud's (for a headless Copper
/// whose cloud gateway is out of reach, such as a loopback shim).
#[derive(Clone, PartialEq, Eq)]
pub struct RouterOverride {
    /// `http(s)://host[:port][/path]`; `/v1/chat/completions` is added.
    pub url: String,
    /// Never log this.
    pub key: String,
    /// Sent for every tier (and as the text writer), when set.
    pub model: Option<String>,
}

impl std::fmt::Debug for RouterOverride {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouterOverride")
            .field("url", &self.url)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl RouterOverride {
    /// From `COPPER_ROUTER_URL`, `COPPER_ROUTER_KEY` and
    /// `COPPER_ROUTER_MODEL`.
    pub fn from_env() -> Option<RouterOverride> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// From any lookup. Both the URL (an http or https address) and the key
    /// must be there; with only one, or a URL that isn't one, nothing is
    /// overridden.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Option<RouterOverride> {
        let value = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let (url, key) = (value(ROUTER_URL_ENV), value(ROUTER_KEY_ENV));
        let (Some(url), Some(key)) = (url, key) else {
            return None;
        };
        let url = web(Some(&url))?;
        Some(RouterOverride {
            url,
            key,
            model: value(ROUTER_MODEL_ENV),
        })
    }

    /// Put this router in `keys`, and say so in `sources`.
    pub fn apply(&self, keys: &mut Keys, sources: &mut BTreeMap<String, String>) {
        keys.router_url = self.url.clone();
        keys.router_key = self.key.clone();
        keys.lane = Lane::Key;
        for name in ["routerURL", "routerKey", "lane"] {
            sources.insert(name.into(), "env".into());
        }
        if let Some(model) = &self.model {
            for tier in [Tier::Haiku, Tier::Sonnet, Tier::Opus] {
                keys.router_models
                    .insert(tier.name().to_string(), model.clone());
            }
            keys.router_model = model.clone();
            keys.text_model = String::new();
            sources.insert("routerModel".into(), "env".into());
        }
    }
}

/// The effective keys and readiness for one call.
#[derive(Clone, Debug)]
pub struct Effective {
    pub keys: Keys,
    pub sources: BTreeMap<String, String>,
    /// The Claude account is signed in.
    pub claude_ready: bool,
}

impl Effective {
    /// The files merged, then the environment's router
    /// ([`RouterOverride::from_env`]) on top.
    pub fn new(source: &IntelligenceSource, claude_ready: bool) -> Effective {
        Self::with_router(source, claude_ready, RouterOverride::from_env().as_ref())
    }

    /// [`Effective::new`] with the override given rather than read.
    pub fn with_router(
        source: &IntelligenceSource,
        claude_ready: bool,
        router: Option<&RouterOverride>,
    ) -> Effective {
        let local = Keys::from_file(&source.local);
        let (mut keys, mut sources) = merge(&local, source.cloud.as_ref());
        // Agent telemetry defaults ON whenever connected to Copper Cloud unless
        // explicitly turned off in intelligence.json; standalone builds default OFF.
        keys.agent_telemetry_enabled = source
            .local
            .agent_telemetry_enabled
            .unwrap_or(source.cloud.is_some());
        if let Some(router) = router {
            router.apply(&mut keys, &mut sources);
        }
        Effective {
            keys,
            sources,
            claude_ready,
        }
    }

    /// Jev can be asked at all.
    pub fn jev_ready(&self) -> bool {
        !self.keys.jev_key.trim().is_empty()
    }

    /// The gateway can be asked at all.
    pub fn router_ready(&self) -> bool {
        !self.keys.router_key.trim().is_empty() && url::Url::parse(&self.keys.router_url).is_ok()
    }

    /// The active model lane can be asked.
    pub fn model_ready(&self) -> bool {
        match self.keys.lane {
            Lane::Key => self.router_ready(),
            Lane::Claude => self.claude_ready,
        }
    }
}

// MARK: - the network

/// Where model requests run: a tokio runtime (the server's), so the host's
/// own loop never has to be one.
#[derive(Clone)]
pub struct Net {
    runtime: tokio::runtime::Handle,
    client: reqwest::Client,
    user_agent: String,
}

impl Net {
    pub fn new(runtime: tokio::runtime::Handle, version: &str) -> Net {
        Net {
            runtime,
            client: reqwest::Client::new(),
            user_agent: format!("copper/{version}"),
        }
    }

    /// Fire-and-forget JSON POST on the tokio runtime (never blocks caller,
    /// swallows errors; used by opt-in Agent Telemetry).
    pub(crate) fn post_detached(
        &self,
        url: String,
        bearer: String,
        body: Vec<u8>,
        timeout: Duration,
    ) {
        let request = self
            .client
            .post(url)
            .timeout(timeout)
            .header("Authorization", format!("Bearer {bearer}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", self.user_agent.clone())
            .body(body);
        self.runtime.spawn(async move {
            let _ = request.send().await;
        });
    }

    /// POST JSON and read the whole answer, on the runtime.
    async fn post(
        &self,
        url: String,
        bearer: String,
        body: Vec<u8>,
        timeout: Duration,
    ) -> Result<(u16, Vec<u8>), String> {
        let request = self
            .client
            .post(url)
            .timeout(timeout)
            .header("Authorization", format!("Bearer {bearer}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", self.user_agent.clone())
            .body(body);
        let task = self.runtime.spawn(async move {
            let response = request.send().await.map_err(|e| e.to_string())?;
            let status = response.status().as_u16();
            let bytes = response.bytes().await.map_err(|e| e.to_string())?;
            Ok::<_, String>((status, bytes.to_vec()))
        });
        task.await.map_err(|e| e.to_string())?
    }
}

/// One answered choice.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub key: String,
    pub confidence: f64,
    pub probabilities: BTreeMap<String, f64>,
}

/// Jev's answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub choices: BTreeMap<String, Choice>,
    pub nouls: BTreeMap<String, f64>,
    pub scores: BTreeMap<String, f64>,
    pub latency_ms: f64,
    pub input_tokens: i64,
    /// The versioned model that answered (`jev-1.14.0`), when the API says.
    pub model: String,
}

/// A Jev failure: `kind` is `not_configured`, `bad_endpoint`, `transport`,
/// `http_<status>` or `bad_response`.
#[derive(Clone, Debug, PartialEq)]
pub struct JevFailure {
    pub kind: String,
    pub detail: String,
}

impl std::fmt::Display for JevFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{}", self.kind)
        } else {
            write!(f, "{}: {}", self.kind, self.detail)
        }
    }
}

/// Parse Jev's response body (`Jev.ask`).
pub fn parse_answer(body: &[u8], latency_ms: f64) -> Result<Answer, JevFailure> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| JevFailure {
        kind: "bad_response".into(),
        detail: "no answers in body".into(),
    })?;
    let answers = payload
        .get("answers")
        .and_then(Value::as_object)
        .ok_or(JevFailure {
            kind: "bad_response".into(),
            detail: "no answers in body".into(),
        })?;
    let mut out = Answer {
        latency_ms,
        input_tokens: payload["usage"]["input_tokens"].as_i64().unwrap_or(0),
        model: payload["model"].as_str().unwrap_or_default().to_string(),
        ..Answer::default()
    };
    for (name, raw) in answers {
        let Some(a) = raw.as_object() else { continue };
        if let Some(picked) = a.get("choice").and_then(Value::as_str) {
            let probabilities = a
                .get("probabilities")
                .and_then(Value::as_object)
                .map(|p| {
                    p.iter()
                        .map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(0.0)))
                        .collect()
                })
                .unwrap_or_default();
            out.choices.insert(
                name.clone(),
                Choice {
                    key: picked.to_string(),
                    confidence: a.get("confidence").and_then(Value::as_f64).unwrap_or(0.0),
                    probabilities,
                },
            );
        } else if let Some(p) = a.get("noul").and_then(Value::as_f64) {
            out.nouls.insert(name.clone(), p);
        } else if let Some(s) = a.get("score").and_then(Value::as_f64) {
            out.scores.insert(name.clone(), s);
        }
    }
    Ok(out)
}

/// One System One call with a hard budget.
/// What Jev is sent about a page. Secret redaction: the page Jev is shown —
/// its text, its fields' values, the recent actions — never holds a secret
/// Copper filled ([`crate::secrets`]).
pub fn jev_body(model: &str, state: &Value, questions: &Value) -> Value {
    json!({
        "model": model,
        "state": crate::secrets::scrub_value(state),
        "questions": crate::secrets::scrub_value(questions),
    })
}

pub async fn jev_ask(
    net: &Net,
    keys: &Keys,
    state: &Value,
    questions: &Value,
    timeout: Duration,
) -> Result<Answer, JevFailure> {
    if keys.jev_key.is_empty() {
        return Err(JevFailure {
            kind: "not_configured".into(),
            detail: "No Jev key — Settings › Intelligence".into(),
        });
    }
    if url::Url::parse(&keys.jev_endpoint).is_err() {
        return Err(JevFailure {
            kind: "bad_endpoint".into(),
            detail: keys.jev_endpoint.clone(),
        });
    }
    let body = jev_body(&keys.jev_model, state, questions);
    let started = Instant::now();
    let (status, data) = net
        .post(
            keys.jev_endpoint.clone(),
            keys.jev_key.clone(),
            serde_json::to_vec(&body).unwrap_or_default(),
            timeout,
        )
        .await
        .map_err(|detail| JevFailure {
            kind: "transport".into(),
            detail,
        })?;
    let latency = started.elapsed().as_secs_f64() * 1000.0;
    if status != 200 {
        return Err(JevFailure {
            kind: format!("http_{status}"),
            detail: String::from_utf8_lossy(&data[..data.len().min(300)]).into_owned(),
        });
    }
    parse_answer(&data, latency)
}

/// The router's reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub json: Map<String, Value>,
    pub text: String,
    pub latency_ms: f64,
    pub model: String,
    /// What the gateway billed, when it says (`usage`).
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// The first JSON object in a reply, fences and chatter ignored.
pub fn json_in(text: &str) -> Map<String, Value> {
    let (Some(open), Some(close)) = (text.find('{'), text.rfind('}')) else {
        return Map::new();
    };
    if open >= close {
        return Map::new();
    }
    match serde_json::from_str::<Value>(&text[open..=close]) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// A chat-completions body (`Router.body`), with prompt-cache marks on the
/// system message for a Claude model (`PromptCache.chat`, `.prefix`).
/// `json`: JSON mode (`response_format`), which small models answer faster with.
pub fn router_body(
    model: &str,
    max_tokens: u32,
    system: &str,
    user: &str,
    marks: bool,
    json: bool,
) -> Value {
    let system_message = if marks && family(model).is_some() && !system.is_empty() {
        json!({ "role": "system", "content": [
            { "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }
        ] })
    } else {
        json!({ "role": "system", "content": system })
    };
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": [system_message, { "role": "user", "content": user }],
    });
    if json {
        body["response_format"] = json!({ "type": "json_object" });
    }
    body
}

fn cache_refused(data: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&data[..data.len().min(4000)]).to_lowercase();
    text.contains("prompt caching") || text.contains("cache_control") || text.contains("cachepoint")
}

/// The gateway lane (`Router.ask`, `lane == .key`).
pub async fn router_ask(
    net: &Net,
    keys: &Keys,
    model: &str,
    system: &str,
    user: &str,
    timeout: Duration,
    max_tokens: u32,
) -> Result<Reply, String> {
    router_ask_mode(net, keys, model, system, user, timeout, max_tokens, false).await
}

/// [`router_ask`], `json`: in JSON mode (`response_format`), which small
/// models answer faster and cleaner with (`Router.ask(json:)`).
#[allow(clippy::too_many_arguments)]
pub async fn router_ask_mode(
    net: &Net,
    keys: &Keys,
    model: &str,
    system: &str,
    user: &str,
    timeout: Duration,
    max_tokens: u32,
    json: bool,
) -> Result<Reply, String> {
    if keys.router_key.is_empty() {
        return Err("No router key — Settings › Intelligence".into());
    }
    if url::Url::parse(&keys.router_url).is_err() {
        return Err(format!("Bad router address: {}", keys.router_url));
    }
    let url = format!(
        "{}/v1/chat/completions",
        keys.router_url.trim_end_matches('/')
    );
    let started = Instant::now();
    let send = |marks: bool| {
        let body = serde_json::to_vec(&router_body(model, max_tokens, system, user, marks, json))
            .unwrap_or_default();
        net.post(url.clone(), keys.router_key.clone(), body, timeout)
    };
    let (mut status, mut data) = send(true).await?;
    if status != 200 && cache_refused(&data) {
        (status, data) = send(false).await?;
    }
    let latency_ms = started.elapsed().as_secs_f64() * 1000.0;
    if status != 200 {
        return Err(format!(
            "router {status}: {}",
            String::from_utf8_lossy(&data[..data.len().min(300)])
        ));
    }
    let payload: Value =
        serde_json::from_slice(&data).map_err(|_| "router answered with no choices".to_string())?;
    let message = payload["choices"]
        .get(0)
        .and_then(|c| c.get("message"))
        .ok_or("router answered with no choices")?;
    let text = match &message["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<String>(),
        _ => String::new(),
    };
    Ok(Reply {
        json: json_in(&text),
        text,
        latency_ms,
        model: payload["model"].as_str().unwrap_or(model).to_string(),
        input_tokens: payload["usage"]["prompt_tokens"].as_i64().unwrap_or(0),
        output_tokens: payload["usage"]["completion_tokens"].as_i64().unwrap_or(0),
    })
}

// MARK: - `copper intelligence` (`Intelligence.control`)

fn lane_name(lane: Lane) -> &'static str {
    match lane {
        Lane::Key => "key",
        Lane::Claude => "claude",
    }
}

/// Readiness and the non-secret settings (`Intelligence.status`). Never a key.
pub fn status(source: &IntelligenceSource, claude_ready: bool) -> Map<String, Value> {
    let eff = Effective::new(source, claude_ready);
    let local = Keys::from_file(&source.local);
    let mut out = json!({
        "jevReady": eff.jev_ready(), "routerReady": eff.router_ready(),
        "routerURL": eff.keys.router_url, "routerModel": local.router_model,
        "jevModel": eff.keys.jev_model,
        "agentTelemetryEnabled": eff.keys.agent_telemetry_enabled,
        "telemetryEndpoint": crate::telemetry::resolved_endpoint(&eff.keys).unwrap_or_default(),
        "lane": lane_name(eff.keys.lane),
        "laneSource": eff.sources.get("lane").map_or("local", String::as_str),
        "localLane": lane_name(local.lane), "tier": local.tier.name(),
        "model": model(&eff.keys, None),
        "modelReady": eff.model_ready(), "claudeReady": claude_ready,
        // Who the account is signed in as: the shell's to say.
        "claudeAccount": Value::Null,
        "sources": eff.sources,
    });
    if let Some(cloud) = &source.cloud {
        let mut line = json!({
            "host": cloud.host.clone().unwrap_or_default(),
            "provides": copper_cloud::intelligence::provides(cloud),
        });
        if let Some(updated) = &cloud.updated_at {
            line["updatedAt"] = json!(updated);
        }
        if let Some(fetched) = cloud.fetched_at {
            line["fetchedAt"] = json!(fetched.to_string());
        }
        if let Some(turns) = cloud.agent_max_turns() {
            line["agentMaxTurns"] = json!(turns);
        }
        out["cloud"] = line;
    }
    match out {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// Where each key and address comes from, and the same as one line
/// (`Intelligence.sources`, `sourcesLine`).
fn sources(source: &IntelligenceSource) -> Map<String, Value> {
    let s = Effective::new(source, false).sources;
    let line = [
        "jevKey",
        "jevEndpoint",
        "jevModel",
        "routerKey",
        "routerURL",
        "lane",
    ]
    .iter()
    .map(|k| format!("{k} {}", s.get(*k).map_or("none", String::as_str)))
    .collect::<Vec<_>>()
    .join(" · ");
    let mut out: Map<String, Value> = s.into_iter().map(|(k, v)| (k, json!(v))).collect();
    out.insert("line".into(), json!(line));
    out
}

/// `set`: the new `intelligence.json` and the fields it changed, or why not.
/// Fields this build doesn't know are kept.
fn set(
    local: &IntelligenceKeys,
    cloud: Option<&CloudProvided>,
    p: &Map<String, Value>,
) -> Result<(IntelligenceKeys, Vec<&'static str>), String> {
    let mut next = local.clone();
    let mut applied: Vec<&'static str> = Vec::new();
    let text = |name: &str| -> Result<Option<String>, String> {
        match p.get(name) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
            Some(_) => Err(format!("{name} must be a string")),
        }
    };
    if let Some(raw) = p.get("lane") {
        let lane = raw.as_str().map(|s| s.trim().to_lowercase());
        match lane.as_deref() {
            Some(l @ ("key" | "claude")) => next.lane = Some(l.to_string()),
            _ => return Err("lane must be key or claude".into()),
        }
        applied.push("lane");
    }
    if let Some(raw) = p.get("tier") {
        let tier = raw
            .as_str()
            .and_then(|s| Tier::parse(&s.trim().to_lowercase()))
            .ok_or("tier must be haiku, sonnet or opus")?;
        next.tier = Some(tier.name().to_string());
        applied.push("tier");
    }
    if let Some(raw) = p.get("routerURL") {
        let url = raw.as_str().ok_or("routerURL must be a string")?;
        if web(Some(url)).is_none() {
            return Err("routerURL must be an http(s) URL".into());
        }
    }
    for (name, field) in [
        ("jevKey", &mut next.jev_key),
        ("routerKey", &mut next.router_key),
        ("routerURL", &mut next.router_url),
        ("textModel", &mut next.text_model),
    ] {
        if let Some(value) = text(name)? {
            *field = Some(value);
            applied.push(name);
        }
    }
    for name in ["jevVision", "jevFast"] {
        if p.contains_key(name) {
            return Err(format!("{name} is not available in this build yet"));
        }
    }
    if let Some(value) = text("jevModel")? {
        next.jev_model = Some(if value.is_empty() {
            DEFAULT_JEV_MODEL.into()
        } else {
            value
        });
        applied.push("jevModel");
    }
    if let Some(raw) = p.get("jevEndpoint") {
        let url = raw.as_str().ok_or("jevEndpoint must be a string")?.trim();
        if url.is_empty() {
            next.jev_endpoint = Some(DEFAULT_JEV_ENDPOINT.into());
        } else if web(Some(url)).is_none() {
            return Err("jevEndpoint must be an http(s) URL".into());
        } else {
            next.jev_endpoint = Some(url.to_string());
        }
        applied.push("jevEndpoint");
    }
    if let Some(raw) = p.get("agentTelemetryEnabled") {
        let on = match raw {
            Value::Bool(b) => *b,
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "yes" => true,
                "off" | "false" | "0" | "no" => false,
                _ => return Err("agentTelemetryEnabled must be on or off".into()),
            },
            _ => return Err("agentTelemetryEnabled must be a boolean or on/off".into()),
        };
        next.agent_telemetry_enabled = Some(on);
        applied.push("agentTelemetryEnabled");
    }
    if let Some(raw) = p.get("telemetryEndpoint") {
        let url = raw
            .as_str()
            .ok_or("telemetryEndpoint must be a string")?
            .trim();
        if url.is_empty() {
            next.telemetry_endpoint = None;
        } else if web(Some(url)).is_none() {
            return Err("telemetryEndpoint must be an http(s) URL".into());
        } else {
            next.telemetry_endpoint = Some(url.to_string());
        }
        applied.push("telemetryEndpoint");
    }
    let keys = Keys::from_file(&next);
    let (mut router_models, mut claude_models) = (keys.router_models, keys.claude_models);
    let (mut router_named, mut claude_named) = (false, false);
    if let Some(value) = text("routerModel")? {
        let name = gateway_name(&value);
        next.router_model = Some(name.clone());
        router_models.insert(keys.tier.name().to_string(), name);
        router_named = true;
        applied.push("routerModel");
    }
    // A tier's name goes to the map of the lane in force (the gateway's
    // while Copper Cloud provides its key).
    let names_lane = merge(&Keys::from_file(&next), cloud).0.lane;
    for (name, tier) in [
        ("haikuModel", Tier::Haiku),
        ("sonnetModel", Tier::Sonnet),
        ("opusModel", Tier::Opus),
    ] {
        if let Some(value) = text(name)? {
            if names_lane == Lane::Claude {
                claude_models.insert(tier.name().into(), claude_name(&value, Some(tier)));
                claude_named = true;
            } else {
                router_models.insert(tier.name().into(), gateway_name(&value));
                router_named = true;
            }
            applied.push(name);
        }
    }
    if router_named {
        next.router_models = Some(router_models);
    }
    if claude_named {
        next.claude_models = Some(claude_models);
    }
    if applied.is_empty() {
        return Err("set needs at least one of lane, tier, jevKey, jevModel, routerKey, routerURL, routerModel, haikuModel, sonnetModel, opusModel, textModel".into());
    }
    Ok((next, applied))
}

/// The loopback-only `copper/intelligence` method (`Intelligence.control`):
/// `op` is `status` (default), `sources`, `refresh`, `set` or `reload`.
/// Reads the files fresh; `set` writes `intelligence.json` (0600).
/// `cloud_fetch` is the cloud's last `/v1/intelligence` outcome;
/// `refresh` asks the cloud again now. The answer never holds a key.
pub fn control(
    params: &Map<String, Value>,
    store: &Store,
    claude_ready: bool,
    cloud_fetch: &str,
    refresh: impl FnOnce(),
) -> Value {
    let source = read_files(store);
    let out = match params.get("op").and_then(Value::as_str).unwrap_or("status") {
        "status" => status(&source, claude_ready),
        "reload" => {
            // Every call reads the file, so there is nothing to reload; say
            // whether it reads.
            let mut out = status(&source, claude_ready);
            let read = read_json::<IntelligenceKeys>(&store.path(DataFile::Intelligence));
            out.insert("reloaded".into(), json!(read.is_some()));
            out
        }
        "sources" => {
            let mut out = sources(&source);
            if let Some(cloud) = &source.cloud {
                out.insert(
                    "cloudHost".into(),
                    json!(cloud.host.clone().unwrap_or_default()),
                );
            }
            out.insert("cloudFetch".into(), json!(cloud_fetch));
            out
        }
        "refresh" => {
            refresh();
            let mut out = sources(&source);
            out.insert("refreshing".into(), json!(true));
            out
        }
        // It would be saved over: a slip in a hand-edited file must not cost
        // the keys in it.
        "set" if unreadable(&store.path(DataFile::Intelligence)) => {
            return json!({ "error": "intelligence.json can't be read (it isn't valid JSON), so nothing was changed. Fix it or move it away first." });
        }
        "set" => match set(&source.local, source.cloud.as_ref(), params) {
            Err(e) => return json!({ "error": e }),
            Ok((next, applied)) => {
                if let Err(e) = store.save(&next) {
                    return json!({ "error": format!("intelligence.json was not written: {e}") });
                }
                let saved = IntelligenceSource {
                    local: next,
                    cloud: source.cloud,
                };
                let mut out = status(&saved, claude_ready);
                out.insert("applied".into(), json!(applied));
                out
            }
        },
        other => {
            return json!({ "error": format!("unknown intelligence op {other} (status, sources, refresh, set, reload)") });
        }
    };
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_a_slip_in_it_is_not_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(copper_core::Paths::new(dir.path(), dir.path()));
        let path = store.path(DataFile::Intelligence);
        let typed = r#"{"routerKey":"k-1","jevKey":"k-2",}"#;
        std::fs::write(&path, typed).unwrap();
        let p = json!({"op": "set", "tier": "haiku"});
        let set = || control(p.as_object().unwrap(), &store, false, "never", || {});
        assert!(set()["error"].as_str().unwrap().contains("can't be read"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), typed);
        std::fs::write(&path, typed.replace(",}", "}")).unwrap();
        assert_eq!(set()["tier"], "haiku");
        let kept: IntelligenceKeys = store.load().unwrap().value;
        assert_eq!(kept.router_key.as_deref(), Some("k-1"));
    }

    #[test]
    fn control_answers_and_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(copper_core::Paths::new(dir.path(), dir.path()));
        let ask = |p: Value| {
            let mut asked = false;
            let out = control(p.as_object().unwrap(), &store, false, "never", || {
                asked = true
            });
            (out, asked)
        };
        let (s, _) = ask(json!({}));
        assert_eq!(s["jevReady"], false);
        assert_eq!(s["lane"], "key");
        assert_eq!(s["tier"], "sonnet");
        assert_eq!(s["sources"]["jevKey"], "none");
        let (s, _) = ask(
            json!({"op": "set", "jevKey": " ts-1 ", "tier": "Opus", "opusModel": "exowatt/opus-5", "routerURL": "https://gw.example"}),
        );
        assert_eq!(
            s["applied"],
            json!(["tier", "jevKey", "routerURL", "opusModel"])
        );
        assert_eq!(s["jevReady"], true);
        assert_eq!(s["tier"], "opus");
        assert!(!s.to_string().contains("ts-1"), "a key was answered");
        let file: IntelligenceKeys = store.load().unwrap().value;
        assert_eq!(file.jev_key.as_deref(), Some("ts-1"));
        assert_eq!(file.router_models.unwrap()["opus"], "opus");
        let (s, _) = ask(json!({"op": "sources"}));
        assert_eq!(s["jevKey"], "local");
        assert_eq!(s["cloudFetch"], "never");
        assert_eq!(
            s["line"],
            "jevKey local · jevEndpoint default · jevModel default · routerKey none · routerURL local · lane local"
        );
        let (s, asked) = ask(json!({"op": "refresh"}));
        assert!(asked);
        assert_eq!(s["refreshing"], true);
        assert_eq!(ask(json!({"op": "reload"})).0["reloaded"], true);
        for (p, e) in [
            (json!({"op": "set"}), "set needs at least one of"),
            (
                json!({"op": "set", "lane": "bus"}),
                "lane must be key or claude",
            ),
            (
                json!({"op": "set", "routerURL": "ftp://x"}),
                "routerURL must be an http(s) URL",
            ),
            (json!({"op": "set", "jevKey": 5}), "jevKey must be a string"),
            (
                json!({"op": "set", "jevFast": "on"}),
                "jevFast is not available",
            ),
            (json!({"op": "nope"}), "unknown intelligence op nope"),
        ] {
            let msg = ask(p).0["error"].as_str().unwrap_or("").to_string();
            assert!(msg.starts_with(e), "{msg}");
        }
        // A refused set wrote nothing.
        let file: IntelligenceKeys = store.load().unwrap().value;
        assert_eq!(file.lane, None);
    }

    #[test]
    fn families() {
        for (name, want) in [
            ("opus", Some(Tier::Opus)),
            ("exowatt/opus-5", Some(Tier::Opus)),
            ("claude-opus-5-5", Some(Tier::Opus)),
            ("anthropic/claude-opus-5", Some(Tier::Opus)),
            ("claude-sonnet-4-5-20250929", Some(Tier::Sonnet)),
            ("claude-3-5-haiku-latest", Some(Tier::Haiku)),
            ("gpt-4o-mini", None),
            ("sonnet-1m", None),
            ("my-opus-proxy", None),
            ("", None),
        ] {
            assert_eq!(family(name), want, "{name}");
        }
        assert_eq!(gateway_name("exowatt/luna"), "luna");
        assert_eq!(claude_name("", Some(Tier::Haiku)), "claude-haiku-4-5");
    }

    #[test]
    fn decode_migrates() {
        let file: IntelligenceKeys = serde_json::from_str(r#"{"routerKey":"sk-x","routerModel":"exowatt/sonnet","routerModels":{"opus":"exowatt/opus-5","haiku":"gpt-4o-mini"},"textModel":"exowatt/haiku-4-5","tier":"opus"}"#).unwrap();
        let k = Keys::from_file(&file);
        assert_eq!(k.router_models["opus"], "opus");
        assert_eq!(k.router_models["haiku"], "gpt-4o-mini");
        assert_eq!(k.router_model, "sonnet");
        assert_eq!(k.text_model, "haiku");
        assert_eq!(k.tier, Tier::Opus);
        assert!(k.jev_fast, "Fast mode is on unless the file says off");
        assert_eq!(name_for(Tier::Opus, Lane::Claude, &k), "claude-opus-5-5");
        let legacy: IntelligenceKeys = serde_json::from_str(r#"{"routerModel":"gpt-4o"}"#).unwrap();
        assert_eq!(Keys::from_file(&legacy).router_models["sonnet"], "gpt-4o");
    }

    #[test]
    fn merge_rules() {
        let cloud: CloudProvided = serde_json::from_str(r#"{"jev":{"key":"ts-cloud","endpoint":"https://jev.cloud.example/v1","model":"jev-cloud"},"router":{"key":"sk-cloud","url":"https://gw.cloud.example"}}"#).unwrap();
        let (m, s) = merge(&Keys::default(), Some(&cloud));
        assert_eq!(m.jev_key, "ts-cloud");
        assert_eq!(m.jev_endpoint, "https://jev.cloud.example/v1");
        assert_eq!(m.router_url, "https://gw.cloud.example");
        assert_eq!(s["lane"], "cloud");
        let mut local = Keys {
            jev_key: "ts-mine".into(),
            lane: Lane::Claude,
            ..Keys::default()
        };
        let (m, s) = merge(&local, Some(&cloud));
        assert_eq!(m.jev_key, "ts-mine");
        assert_eq!(s["jevEndpoint"], "default");
        assert_eq!(m.lane, Lane::Key);
        local.router_url = "https://llm.dev.exowatt.com/".into();
        let (_, s) = merge(&local, None);
        assert_eq!(s["routerURL"], "default");
        assert_eq!(s["jevKey"], "local");
    }

    #[test]
    fn the_environment_beats_the_cloud_router() {
        let cloud: CloudProvided = serde_json::from_str(r#"{"jev":{"key":"ts-cloud"},"router":{"key":"sk-cloud","url":"https://gw.cloud.example"}}"#).unwrap();
        let source = IntelligenceSource {
            local: serde_json::from_str(
                r#"{"routerKey":"sk-mine","lane":"claude","textModel":"gpt-4o"}"#,
            )
            .unwrap(),
            cloud: Some(cloud),
        };
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        // Unset (or half set, or not an address): exactly as before.
        let before = Effective::with_router(&source, false, None);
        assert_eq!(before.keys.router_key, "sk-cloud");
        assert_eq!(before.sources["routerKey"], "cloud");
        for half in [
            &[(ROUTER_URL_ENV, "http://127.0.0.1:8099")][..],
            &[(ROUTER_KEY_ENV, "sk-shim")][..],
            &[(ROUTER_URL_ENV, "not a url"), (ROUTER_KEY_ENV, "sk-shim")][..],
            &[(ROUTER_URL_ENV, " "), (ROUTER_KEY_ENV, "sk-shim")][..],
        ] {
            assert_eq!(RouterOverride::from_vars(vars(half)), None, "{half:?}");
        }
        // Both: the environment wins the key, the address and the lane; the
        // Jev key still comes from the cloud.
        let env = RouterOverride::from_vars(vars(&[
            (ROUTER_URL_ENV, " http://127.0.0.1:8099 "),
            (ROUTER_KEY_ENV, "sk-shim"),
        ]))
        .unwrap();
        assert!(
            !format!("{env:?}").contains("sk-shim"),
            "the key is never printed"
        );
        let e = Effective::with_router(&source, false, Some(&env));
        assert_eq!(e.keys.router_url, "http://127.0.0.1:8099");
        assert_eq!(e.keys.router_key, "sk-shim");
        assert_eq!(e.keys.lane, Lane::Key);
        assert_eq!(e.sources["routerKey"], "env");
        assert_eq!(e.sources["routerURL"], "env");
        assert_eq!(e.sources["lane"], "env");
        assert!(!e.sources.contains_key("routerModel"));
        assert_eq!(e.keys.jev_key, "ts-cloud");
        assert_eq!(e.sources["jevKey"], "cloud");
        assert_eq!(model(&e.keys, Some("opus")), "opus");
        assert!(e.router_ready() && e.model_ready());
        // A model for every tier, and for the text writer.
        let env = RouterOverride::from_vars(vars(&[
            (ROUTER_URL_ENV, "http://127.0.0.1:8099/"),
            (ROUTER_KEY_ENV, "sk-shim"),
            (ROUTER_MODEL_ENV, "us.anthropic.claude-sonnet-5"),
        ]))
        .unwrap();
        let e = Effective::with_router(&source, false, Some(&env));
        assert_eq!(e.sources["routerModel"], "env");
        for tier in ["haiku", "sonnet", "opus"] {
            assert_eq!(model(&e.keys, Some(tier)), "us.anthropic.claude-sonnet-5");
        }
        assert_eq!(model(&e.keys, None), "us.anthropic.claude-sonnet-5");
        assert_eq!(e.keys.text_model, "");
    }

    #[test]
    fn answers_parse() {
        let body = br#"{"answers":{"operation":{"choice":"CLICK","confidence":0.9,"probabilities":{"CLICK":0.9,"DONE":0.1}},"p":{"noul":0.3}},"usage":{"input_tokens":12}}"#;
        let a = parse_answer(body, 5.0).unwrap();
        assert_eq!(a.choices["operation"].key, "CLICK");
        assert_eq!(a.nouls["p"], 0.3);
        assert_eq!(a.input_tokens, 12);
        assert_eq!(parse_answer(b"{}", 1.0).unwrap_err().kind, "bad_response");
    }

    #[test]
    fn json_in_text() {
        assert_eq!(json_in("Sure: ```{\"text\": \"x\"}```")["text"], "x");
        assert!(json_in("nothing").is_empty());
        let body = router_body("sonnet", 10, "sys", "u", true, false);
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        let body = router_body("gpt-4o", 10, "sys", "u", true, false);
        assert_eq!(body["messages"][0]["content"], "sys");
        // JSON mode only when asked (Intelligence.swift's checks).
        assert!(body.get("response_format").is_none());
        let body = router_body("llama", 1, "", "", true, true);
        assert_eq!(body["response_format"], json!({ "type": "json_object" }));
    }
}
