//! The lists behind the blocker (Mac `Fork/ShieldLists.swift`, #211, #238):
//! EasyList, EasyPrivacy, uBlock's own filters, the cookie-notice lists and a
//! regional list for each language the person reads, turned into WebKit rule
//! JSON before a Mac release (`tools/shield/refresh.py` in
//! copper-browser/Copper, with AdGuard's SafariConverterLib) and carried here
//! byte for byte as `assets/shield` (xz, the Mac's own files and
//! `index.json`). Element hiding in them is held to documents
//! (`resource-type: document`, Mac #238).
//!
//! Each file is one [`Piece`], compiled once per version (its id carries the
//! file's hash) into the engine's filter store. Settings › Privacy turns each
//! [`Kind`] on or off (`shield.ads`, `shield.trackers`, `shield.cookies`,
//! `shield.regional`, `shield.custom`, all on by default) and takes your own
//! filters ([`convert`]: `shield.custom.rules`, and the list at
//! `shield.custom.url`, fetched again once a day).

use std::io::Cursor;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};

/// One kind of list, as Settings › Privacy › Blocking lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Ads,
    Trackers,
    Cookies,
    Regional,
    Custom,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Ads,
        Kind::Trackers,
        Kind::Cookies,
        Kind::Regional,
        Kind::Custom,
    ];

    /// `ads`, `trackers`, …: the index's `group` and `shield.<key>`.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Ads => "ads",
            Kind::Trackers => "trackers",
            Kind::Cookies => "cookies",
            Kind::Regional => "regional",
            Kind::Custom => "custom",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Ads => "Ads",
            Kind::Trackers => "Trackers",
            Kind::Cookies => "Cookie banners",
            Kind::Regional => "Regional lists",
            Kind::Custom => "Your own filters",
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }
}

/// One shard of a bundled list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileEntry {
    pub file: String,
    pub rules: usize,
    pub sha: String,
}

/// One bundled list, as `index.json` has it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListEntry {
    pub id: String,
    pub group: String,
    pub title: String,
    pub lang: Vec<String>,
    pub files: Vec<FileEntry>,
}

impl ListEntry {
    pub fn kind(&self) -> Kind {
        Kind::from_key(&self.group).unwrap_or(Kind::Ads)
    }
    pub fn rules(&self) -> usize {
        self.files.iter().map(|f| f.rules).sum()
    }
}

#[derive(Deserialize)]
struct Index {
    lists: Vec<ListEntry>,
}

/// The Mac's `index.json`.
pub const INDEX: &str = include_str!("../assets/shield/index.json");

macro_rules! packed {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/shield/", $name)) as &[u8])),*]
    };
}

/// Every bundled file, xz-packed as the Mac carries it.
const PACKED: &[(&str, &[u8])] = packed![
    "ads.json.xz",
    "alb-0.json.xz",
    "ara-0.json.xz",
    "bgr-0.json.xz",
    "chn-0.json.xz",
    "cookies.json.xz",
    "cze-0.json.xz",
    "deu-0.json.xz",
    "est-0.json.xz",
    "fin-0.json.xz",
    "fra-0.json.xz",
    "grc-0.json.xz",
    "hrv-0.json.xz",
    "hun-0.json.xz",
    "idn-0.json.xz",
    "ind-0.json.xz",
    "irn-0.json.xz",
    "isl-0.json.xz",
    "isr-0.json.xz",
    "ita-0.json.xz",
    "jpn-1.json.xz",
    "kor-1.json.xz",
    "ltu-0.json.xz",
    "lva-0.json.xz",
    "mkd-0.json.xz",
    "nld-0.json.xz",
    "nor-0.json.xz",
    "pol-0.json.xz",
    "pol-3.json.xz",
    "rou-1.json.xz",
    "rus-0.json.xz",
    "spa-0.json.xz",
    "spa-1.json.xz",
    "svn-0.json.xz",
    "swe-1.json.xz",
    "tha-0.json.xz",
    "trackers.json.xz",
    "tur-0.json.xz",
    "ukr-0.json.xz",
    "vie-1.json.xz",
];

/// The bundled lists, in the index's order.
pub fn bundled() -> &'static [ListEntry] {
    static LISTS: OnceLock<Vec<ListEntry>> = OnceLock::new();
    LISTS.get_or_init(|| {
        serde_json::from_str::<Index>(INDEX)
            .map(|i| i.lists)
            .unwrap_or_default()
    })
}

fn packed(file: &str) -> Option<&'static [u8]> {
    PACKED.iter().find(|(n, _)| *n == file).map(|(_, b)| *b)
}

/// The two-letter languages of `preferred` (BCP 47 or POSIX locale tags), in
/// order, once each: `de-CH` → `de`, `pt_BR.UTF-8` → `pt`; `C`/`POSIX` are
/// none.
pub fn languages<S: AsRef<str>>(preferred: &[S]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for tag in preferred {
        let code: String = tag
            .as_ref()
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let ok = (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase());
        if ok && !seen.contains(&code) {
            seen.push(code);
        }
    }
    seen
}

/// The regional lists for `languages` (none for English: EasyList is
/// English).
pub fn regional<'a>(languages: &[String], lists: &'a [ListEntry]) -> Vec<&'a ListEntry> {
    lists
        .iter()
        .filter(|l| l.kind() == Kind::Regional && l.lang.iter().any(|g| languages.contains(g)))
        .collect()
}

/// `84134` → `84,134`, as the Mac's `formatted()` writes it in English.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a kind blocks with, from the bundled index: Settings' line under
/// each switch (Mac `ShieldListLines.detail`).
pub fn detail(kind: Kind, languages: &[String]) -> String {
    let lists: Vec<&ListEntry> = match kind {
        Kind::Regional => regional(languages, bundled()),
        Kind::Custom => return String::new(),
        _ => bundled().iter().filter(|l| l.kind() == kind).collect(),
    };
    let rules = thousands(lists.iter().map(|l| l.rules()).sum());
    match kind {
        Kind::Ads => format!("EasyList and uBlock filters · {rules} rules"),
        Kind::Trackers => format!("EasyPrivacy and uBlock privacy · {rules} rules"),
        Kind::Cookies => {
            format!("Hides consent pop-ups: EasyList Cookie, uBlock and AdGuard · {rules} rules")
        }
        _ if lists.is_empty() => {
            let name = match languages.first().map(String::as_str) {
                None | Some("en") => "English",
                Some(_) => "your language",
            };
            format!("None needed for {name} — EasyList covers it")
        }
        _ => {
            let titles: Vec<&str> = lists.iter().map(|l| l.title.as_str()).collect();
            format!("{}, from your languages · {rules} rules", titles.join(", "))
        }
    }
}

/// One rule list as the engine keeps it: its id carries the version, so a
/// new release's lists are new ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    /// As the index counts them (your own: once converted).
    pub rules: usize,
    source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Bundled(String),
    /// Your own filters, converted when read.
    Text(String),
}

fn pieces(list: &ListEntry) -> Vec<Piece> {
    let n = list.files.len();
    list.files
        .iter()
        .enumerate()
        .map(|(i, f)| Piece {
            id: format!("shield-{}-{}", f.file.trim_end_matches(".json.xz"), f.sha),
            title: if n > 1 {
                format!("{} ({} of {n})", list.title, i + 1)
            } else {
                list.title.clone()
            },
            kind: list.kind(),
            rules: f.rules,
            source: Source::Bundled(f.file.clone()),
        })
        .collect()
}

/// Every bundled piece, on or not.
pub fn every() -> Vec<Piece> {
    bundled().iter().flat_map(pieces).collect()
}

/// Your rules plus the last copy of your list (`fetched`), as one piece
/// named by an FNV-1a hash of the text; `None` when there is nothing.
pub fn custom(typed: &str, fetched: &str) -> Option<Piece> {
    let text = format!("{typed}\n{fetched}").trim().to_string();
    if text.is_empty() {
        return None;
    }
    let mut hash: u64 = 14_695_981_039_346_656_037;
    for b in text.bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(1_099_511_628_211);
    }
    Some(Piece {
        id: format!("shield-custom-{hash:016x}"),
        title: Kind::Custom.title().into(),
        kind: Kind::Custom,
        rules: 0,
        source: Source::Text(text),
    })
}

/// The pieces to put on pages now: the kinds `on`, the regional lists for
/// `languages`, and your own filters (`custom`) when that kind is on.
pub fn wanted(
    on: impl Fn(Kind) -> bool,
    languages: &[String],
    custom: Option<Piece>,
) -> Vec<Piece> {
    let lists = bundled();
    let mut chosen: Vec<&ListEntry> = lists
        .iter()
        .filter(|l| l.kind() != Kind::Regional && on(l.kind()))
        .collect();
    if on(Kind::Regional) {
        chosen.extend(regional(languages, lists));
    }
    let mut out: Vec<Piece> = chosen.into_iter().flat_map(pieces).collect();
    if on(Kind::Custom) {
        out.extend(custom);
    }
    out
}

impl Piece {
    /// The piece's JSON and its rule count; `None` when it can't be read
    /// (or your own filters came to nothing). Slow for the big lists (the
    /// ads list is 16 MB): off the main thread.
    pub fn read(&self) -> Option<(String, usize)> {
        match &self.source {
            Source::Text(text) => {
                let made = convert(text);
                (made.rules > 0).then_some((made.json, made.rules))
            }
            Source::Bundled(file) => {
                let mut out = Vec::new();
                lzma_rs::xz_decompress(&mut Cursor::new(packed(file)?), &mut out).ok()?;
                Some((String::from_utf8(out).ok()?, self.rules))
            }
        }
    }
}

/// What [`convert`] made of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub json: String,
    pub rules: usize,
    pub skipped: usize,
}

/// Rules typed into a one-line field (pasted newlines come in as spaces)
/// back into one rule a line, as `shield.custom.rules` keeps them: each
/// word a rule, a hosts-file `0.0.0.0 host` pair kept together.
// shortcut: a selector with a space in it is split; a multi-line editor
// would keep it whole.
pub fn rules_from_line(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut words = line.split_whitespace().peekable();
    while let Some(w) = words.next() {
        match words.peek() {
            Some(host) if matches!(w, "0.0.0.0" | "127.0.0.1") => {
                out.push(format!("{w} {host}"));
                words.next();
            }
            _ => out.push(w.to_string()),
        }
    }
    out.join("\n")
}

fn is_host(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// Filters in the forms people paste: `||host^` (`$third-party` too), a
/// bare host or a hosts-file line, `##selector`, `site.com,other.org##selector`.
/// A list already in WebKit's JSON (it starts with `[`) is taken as it is.
// shortcut: only these forms (the Mac's); paths, other `$` options, `@@` and
// scriptlets are counted as skipped. A big list goes through refresh.py.
pub fn convert(text: &str) -> Converted {
    let body = text.trim();
    if body.starts_with('[')
        && let Ok(Value::Array(rules)) = serde_json::from_str::<Value>(body)
    {
        return Converted {
            json: body.to_string(),
            rules: rules.len(),
            skipped: 0,
        };
    }
    let mut rules: Vec<Value> = Vec::new();
    let mut skipped = 0;
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('!')
            || line.starts_with('[')
            || line.starts_with("# ")
            || line == "#"
        {
            continue;
        }
        if let Some((before, selector)) = line.split_once("##") {
            let selector = selector.trim();
            let sites: Vec<String> = before
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if selector.is_empty() || sites.iter().any(|s| s.starts_with('~') || !is_host(s)) {
                skipped += 1;
                continue;
            }
            // Documents only, as the bundled lists (Mac #238).
            let mut trigger = Map::new();
            trigger.insert("url-filter".into(), json!(".*"));
            trigger.insert("resource-type".into(), json!(["document"]));
            if !sites.is_empty() {
                let domains: Vec<String> = sites.iter().map(|s| format!("*{s}")).collect();
                trigger.insert("if-domain".into(), json!(domains));
            }
            // One rule each: WebKit drops a rule whose selector it can't
            // read, not its neighbours.
            rules.push(json!({"trigger": trigger, "action": {"type": "css-display-none", "selector": selector}}));
            continue;
        }
        let mut host = line.to_string();
        let mut third_party = false;
        if let Some(rest) = line.strip_prefix("||") {
            let mut rest = rest;
            if let Some((h, options)) = rest.split_once('$') {
                if !matches!(options, "third-party" | "3p") {
                    skipped += 1;
                    continue;
                }
                third_party = true;
                rest = h;
            }
            let Some(h) = rest.strip_suffix('^') else {
                skipped += 1;
                continue;
            };
            host = h.to_string();
        } else {
            let parts: Vec<&str> = line.split_whitespace().collect();
            match parts.as_slice() {
                [ip, h] if matches!(*ip, "0.0.0.0" | "127.0.0.1") => host = h.to_string(),
                [_] => {}
                _ => {
                    skipped += 1;
                    continue;
                }
            }
        }
        let host = host.to_lowercase();
        if !is_host(&host) || !host.contains('.') {
            skipped += 1;
            continue;
        }
        let mut trigger = Map::new();
        trigger.insert(
            "url-filter".into(),
            json!(format!(
                "^[^:]+://+([^:/]+\\.)?{}[/:]",
                host.replace('.', "\\.")
            )),
        );
        if third_party {
            trigger.insert("load-type".into(), json!(["third-party"]));
        }
        rules.push(json!({"trigger": trigger, "action": {"type": "block"}}));
    }
    Converted {
        rules: rules.len(),
        json: serde_json::to_string(&rules).unwrap_or_else(|_| "[]".into()),
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(json: &str) -> Vec<Value> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn your_own_filters_the_forms_people_paste() {
        let made = convert(
            "! a comment\n[Adblock Plus 2.0]\n||ads.example.com^\n||t.example.net^$third-party\n\
             0.0.0.0 bad.example.org\ntracker.example.io\n##.banner\n\
             news.example.com, other.example.org##div.popup\n@@||allowed.example^\n\
             ||example.com/path/ad.js\n~site.example##.x\n",
        );
        assert_eq!(made.rules, 6);
        assert_eq!(made.skipped, 3);
        let all = rules(&made.json);
        let blocks: Vec<&Value> = all
            .iter()
            .filter(|r| r["action"]["type"] == "block")
            .collect();
        assert_eq!(blocks.len(), 4);
        let filter = blocks[0]["trigger"]["url-filter"].as_str().unwrap();
        assert!(filter.contains(r"ads\.example\.com"), "{filter}");
        let re = regex::Regex::new(filter).unwrap();
        assert!(re.is_match("https://cdn.ads.example.com/x.js"));
        assert!(!re.is_match("https://ads.example.com.evil.test/x.js"));
        assert_eq!(blocks[1]["trigger"]["load-type"], json!(["third-party"]));
        let hides: Vec<&Value> = all
            .iter()
            .filter(|r| r["action"]["type"] == "css-display-none")
            .collect();
        assert_eq!(hides.len(), 2);
        assert_eq!(
            hides[1]["trigger"]["if-domain"],
            json!(["*news.example.com", "*other.example.org"])
        );
        // Element hiding on documents only (Mac #238).
        assert!(
            hides
                .iter()
                .all(|h| h["trigger"]["resource-type"] == json!(["document"]))
        );
        assert!(hides[0]["trigger"].get("if-domain").is_none());
    }

    #[test]
    fn rules_typed_on_one_line() {
        let text = rules_from_line(
            "  ||ads.example.com^  0.0.0.0 bad.example.org ##.banner\tx.test 127.0.0.1",
        );
        assert_eq!(
            text,
            "||ads.example.com^\n0.0.0.0 bad.example.org\n##.banner\nx.test\n127.0.0.1"
        );
        assert_eq!(convert(&text).rules, 5);
        assert_eq!(rules_from_line(" "), "");
    }

    #[test]
    fn a_list_already_in_webkit_json_is_taken_as_it_is() {
        let json = r#"[{"trigger":{"url-filter":"ads"},"action":{"type":"block"}}]"#;
        let made = convert(&format!("\n{json}\n"));
        assert_eq!(
            made,
            Converted {
                json: json.into(),
                rules: 1,
                skipped: 0
            }
        );
    }

    #[test]
    fn regional_lists_follow_the_languages() {
        assert_eq!(
            languages(&["de-CH", "en-US", "de", "pt-BR"]),
            ["de", "en", "pt"]
        );
        assert_eq!(
            languages(&["pt_BR.UTF-8", "C", "POSIX", "fr_FR@euro"]),
            ["pt", "fr"]
        );
        let ids = |l: &[&str]| -> Vec<String> {
            let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            regional(&l, bundled())
                .iter()
                .map(|e| e.id.clone())
                .collect()
        };
        assert!(ids(&["en"]).is_empty());
        assert_eq!(ids(&["de"]), ["deu-0"]);
        assert_eq!(ids(&["fr", "ja"]), ["fra-0", "jpn-1"]);
    }

    #[test]
    fn settings_lines() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(84134), "84,134");
        assert_eq!(thousands(1234567), "1,234,567");
        let en = vec!["en".to_string()];
        assert_eq!(
            detail(Kind::Regional, &en),
            "None needed for English — EasyList covers it"
        );
        let de = vec!["de".to_string()];
        assert!(
            detail(Kind::Regional, &de).starts_with("EasyList Germany, from your languages · "),
            "{}",
            detail(Kind::Regional, &de)
        );
        assert!(detail(Kind::Ads, &en).starts_with("EasyList and uBlock filters · 84,"));
        assert_eq!(detail(Kind::Custom, &en), "");
    }

    #[test]
    fn the_index_and_the_files_agree() {
        let lists = bundled();
        assert!(lists.len() >= 40);
        for kind in ["ads", "trackers", "cookies", "regional"] {
            assert!(lists.iter().any(|l| l.group == kind), "{kind}");
        }
        let files: Vec<&str> = lists
            .iter()
            .flat_map(|l| l.files.iter().map(|f| f.file.as_str()))
            .collect();
        assert_eq!(files.len(), PACKED.len());
        for f in files {
            assert!(packed(f).is_some(), "{f} is in index.json but not bundled");
        }
        let ads = &every()[0];
        assert_eq!(ads.kind, Kind::Ads);
        assert!(ads.id.starts_with("shield-ads-") && ads.id.len() == "shield-ads-".len() + 16);
    }

    #[test]
    fn what_is_wanted() {
        let de = vec!["de".to_string()];
        let all = wanted(|_| true, &de, custom("||x.test^", ""));
        let kinds: Vec<Kind> = all.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Ads,
                Kind::Trackers,
                Kind::Cookies,
                Kind::Regional,
                Kind::Custom
            ]
        );
        let some = wanted(|k| k == Kind::Trackers || k == Kind::Custom, &de, None);
        assert_eq!(some.len(), 1);
        assert_eq!(some[0].kind, Kind::Trackers);
        assert!(wanted(|_| false, &de, custom("||x.test^", "")).is_empty());
        assert!(custom(" \n ", "").is_none());
        let a = custom("||x.test^", "").unwrap();
        let b = custom("||x.test^", "||y.test^").unwrap();
        assert!(a.id.starts_with("shield-custom-") && a.id.len() == "shield-custom-".len() + 16);
        assert_ne!(a.id, b.id);
        assert_eq!(b.read().unwrap().1, 2);
        assert!(custom("@@||nothing.test^", "").unwrap().read().is_none());
    }

    #[test]
    fn every_bundled_list_reads_back() {
        for piece in every() {
            let (json, n) = piece
                .read()
                .unwrap_or_else(|| panic!("{} didn't read", piece.id));
            let parsed = rules(&json);
            assert_eq!(parsed.len(), n, "{}", piece.id);
            assert!(n <= 150_000, "{}", piece.id);
            // Element hiding is held to documents (Mac #238).
            for r in &parsed {
                if r["action"]["type"] == "css-display-none" {
                    assert!(
                        r["trigger"]["resource-type"].is_array(),
                        "{}: {r}",
                        piece.id
                    );
                }
            }
        }
    }
}
