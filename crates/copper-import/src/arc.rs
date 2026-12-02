//! The rest of Arc beside its spaces (macOS: `FlowArcExtras.swift`,
//! copper-browser/Copper#218): its Air Traffic Control rules
//! (`StorableLinkRouting.json`) and archived tabs
//! (`StorableArchiveItems.json`). Both sit beside `StorableSidebar.json`,
//! one folder above the `User Data` root ([`folder`]), and name spaces by
//! Arc's space id.
//!
//! Only what Arc writes is read: a rule with one `urlMatch` condition,
//! `contains` or `matches`, sent to a space, Little Arc or the most recent
//! space. Anything else is left out and counted.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// One Air Traffic Control rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The site pattern for Arc's text ([`site`]).
    pub site: String,
    /// Arc's space id; `None` for the most recent space.
    pub space: Option<String>,
    pub little: bool,
}

/// One archived tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archived {
    pub url: String,
    pub title: String,
    /// Arc's space id; `None` for Little Arc or an unknown source.
    pub space: Option<String>,
}

/// What both files hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Read {
    pub rules: Vec<Rule>,
    pub skipped: usize,
    /// Where everything else goes, only when Arc names a space for it (its
    /// own default, Little Arc in front, is not a choice to carry).
    pub fallback: Option<Rule>,
    /// Newest first.
    pub archived: Vec<Archived>,
}

pub const ROUTING_FILE: &str = "StorableLinkRouting.json";
pub const ARCHIVE_FILE: &str = "StorableArchiveItems.json";

/// Arc's own folder for a `User Data` root: its parent, where
/// `StorableSidebar.json` is (`…\LocalCache\Local\Arc` on Windows).
pub fn folder(root: &Path) -> Option<PathBuf> {
    root.parent().map(Path::to_path_buf)
}

/// Both files from Arc's folder, each read from a copy; a missing or
/// unreadable one is empty.
pub fn read(folder: &Path) -> Read {
    let mut out = Read::default();
    if let Ok(data) = crate::copy_read(&folder.join(ROUTING_FILE)) {
        routing(&data, &mut out);
    }
    if let Ok(data) = crate::copy_read(&folder.join(ARCHIVE_FILE)) {
        out.archived = archive(&data);
    }
    out
}

/// `StorableLinkRouting.json`'s rules and default into `out`.
pub fn routing(data: &[u8], out: &mut Read) {
    let Ok(root) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    for value in root
        .get("rules")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        match rule(value) {
            Some(r) => out.rules.push(r),
            None => out.skipped += 1,
        }
    }
    if let Some((Some(space), little)) = root.get("defaultDestination").and_then(destination) {
        out.fallback = Some(Rule {
            site: String::new(),
            space: Some(space),
            little,
        });
    }
}

/// An object with exactly one key, as Swift's Codable writes an enum.
fn only(value: &Value) -> Option<(&str, &Value)> {
    let d = value.as_object()?;
    if d.len() != 1 {
        return None;
    }
    d.iter().next().map(|(k, v)| (k.as_str(), v))
}

/// Arc's space id (`None`: the most recent) and whether it is Little Arc.
fn destination(value: &Value) -> Option<(Option<String>, bool)> {
    let (outer, inner) = only(value)?;
    if outer != "space" && outer != "littleArc" {
        return None;
    }
    let little = outer == "littleArc";
    let (kind, target) = only(inner.get("_0")?)?;
    if kind == "mostRecent" {
        return Some((None, little));
    }
    let id = target.get("_0")?.as_str().filter(|id| !id.is_empty())?;
    (kind == "space").then(|| (Some(id.to_string()), little))
}

fn rule(rule: &Value) -> Option<Rule> {
    let (space, little) = destination(rule.get("destination")?)?;
    let parts = rule.get("sourceComponents")?.as_array()?;
    if parts.len() != 1 {
        return None;
    }
    let (kind, matched) = only(parts[0].get("componentType")?)?;
    if kind != "urlMatch" {
        return None;
    }
    let (style, _) = only(matched.get("_0")?)?;
    if style != "contains" && style != "matches" {
        return None;
    }
    let site = site(matched.get("_1")?.as_str()?, style == "matches")?;
    Some(Rule {
        site,
        space,
        little,
    })
}

/// Arc's text as a site pattern: "contains" becomes `*text*` (over the
/// host, or host and path once the text has a slash), "matches" the plain
/// address. Scheme, `www.`, a trailing slash and any query are dropped.
/// Text that would then take every link (`/`, `www.`) is no rule.
pub fn site(text: &str, exact: bool) -> Option<String> {
    let mut t = text.trim().to_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(rest) = t.strip_prefix(scheme) {
            t = rest.to_string();
        }
    }
    if let Some(rest) = t.strip_prefix("www.") {
        t = rest.to_string();
    }
    if let Some(cut) = t.find(['?', '#']) {
        t.truncate(cut);
    }
    let t = t.trim_end_matches('/');
    if !t.chars().any(char::is_alphanumeric) {
        return None;
    }
    Some(if exact {
        t.to_string()
    } else {
        format!("*{t}*")
    })
}

/// Arc's archive, web pages only, newest first; a custom name wins.
pub fn archive(data: &[u8]) -> Vec<Archived> {
    let Ok(root) = serde_json::from_slice::<Value>(data) else {
        return Vec::new();
    };
    let mut out: Vec<(f64, Archived)> = root
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let item = entry.get("sidebarItem")?;
            let tab = item.get("data")?.get("tab")?;
            let raw = tab.get("savedURL")?.as_str()?;
            let url = url::Url::parse(raw).ok()?;
            if !matches!(url.scheme(), "http" | "https") {
                return None;
            }
            let at = entry.get("archivedAt")?.as_f64()?;
            let custom = item
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty());
            let title = custom
                .or_else(|| tab.get("savedTitle").and_then(Value::as_str))
                .unwrap_or_default();
            let space = entry
                .get("source")
                .and_then(|s| s.get("space"))
                .and_then(|s| s.get("_0"))
                .and_then(Value::as_str);
            Some((
                at,
                Archived {
                    url: raw.to_string(),
                    title: title.to_string(),
                    space: space.map(str::to_string),
                },
            ))
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, a)| a).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Arc's own JSON shape, as FlowArcExtrasTests (Copper#218) builds it.
    fn dest(outer: &str, inner: &str) -> String {
        format!(r#"{{"{outer}": {{"_0": {inner}}}}}"#)
    }
    const RECENT: &str = r#"{"mostRecent": {}}"#;
    fn space(id: &str) -> String {
        format!(r#"{{"space": {{"_0": "{id}"}}}}"#)
    }
    fn rule(to: &str, style: &str, text: &str, parts: usize) -> String {
        let part = format!(
            r#"{{"id": "C", "componentType": {{"urlMatch": {{"_0": {{"{style}": {{}}}}, "_1": "{text}"}}}}}}"#
        );
        format!(
            r#"{{"id": "R", "destination": {to}, "sourceComponents": [{}]}}"#,
            vec![part; parts].join(",")
        )
    }

    fn routing_json() -> String {
        let rules = [
            rule(&dest("space", RECENT), "contains", "meet.google.com", 1),
            rule(
                &dest("space", &space("S-WORK")),
                "contains",
                "jira.example/browse",
                1,
            ),
            rule(
                &dest("littleArc", RECENT),
                "contains",
                "https://www.docs.example/",
                1,
            ),
            rule(
                &dest("littleArc", &space("S-PERSONAL")),
                "matches",
                "calendar.example",
                1,
            ),
            rule(
                &dest("space", &space("S-DELETED")),
                "contains",
                "gone.example",
                1,
            ),
            rule(&dest("space", RECENT), "contains", "  ", 1),
            rule(&dest("space", RECENT), "startsWith", "x.example", 1),
            rule(&dest("space", RECENT), "contains", "a.example", 2),
            rule(
                &dest("space", r#"{"profile": {"_0": "P-1"}}"#),
                "contains",
                "profile.example",
                1,
            ),
        ]
        .join(",");
        format!(
            r#"{{"rules": [{rules}], "defaultDestination": {}, "version": 1}}"#,
            dest("littleArc", RECENT)
        )
    }

    fn archived(at: f64, url: &str, source: &str, title: Option<&str>, saved: &str) -> String {
        let custom = title.map_or("null".to_string(), |t| format!(r#""{t}""#));
        format!(
            r#""A", {{"archivedAt": {at}, "reason": "manual", "source": {source}, "sidebarItem": {{"id": "A", "title": {custom}, "data": {{"tab": {{"savedURL": "{url}", "savedTitle": "{saved}"}}}}}}}}"#
        )
    }

    fn archive_json() -> String {
        let items = [
            archived(100.0, "https://old-news.example/", r#"{"space": {"_0": "S-PERSONAL"}}"#, None, "Saved"),
            archived(300.0, "https://report.example/q3", r#"{"space": {"_0": "S-WORK"}}"#, Some("Report"), "Q3 report"),
            archived(400.0, "https://little.example/", r#"{"littleArc": {}}"#, None, "Saved"),
            archived(500.0, "file:///Users/someone/notes.txt", r#"{"space": {"_0": "S-WORK"}}"#, None, "Saved"),
            r#""B", {"archivedAt": 600, "reason": "manual", "source": {"unknown": {}}, "sidebarItem": {"id": "B", "data": {"list": {}}}}"#.to_string(),
        ]
        .join(",");
        format!(r#"{{"version": 1, "items": [{items}]}}"#)
    }

    #[test]
    fn rules_keep_their_order_and_leave_out_what_arc_cant_mean() {
        let mut read = Read::default();
        routing(routing_json().as_bytes(), &mut read);
        let sites: Vec<&str> = read.rules.iter().map(|r| r.site.as_str()).collect();
        assert_eq!(
            sites,
            [
                "*meet.google.com*",
                "*jira.example/browse*",
                "*docs.example*",
                "calendar.example",
                "*gone.example*"
            ]
        );
        let spaces: Vec<Option<&str>> = read.rules.iter().map(|r| r.space.as_deref()).collect();
        assert_eq!(
            spaces,
            [
                None,
                Some("S-WORK"),
                None,
                Some("S-PERSONAL"),
                Some("S-DELETED")
            ]
        );
        let little: Vec<bool> = read.rules.iter().map(|r| r.little).collect();
        assert_eq!(little, [false, false, true, true, false]);
        assert_eq!(read.skipped, 4); // blank text, unknown operator, two conditions, a profile
        assert_eq!(read.fallback, None); // Arc's own default is not carried

        let mut named = Read::default();
        let json = format!(
            r#"{{"rules": [], "defaultDestination": {}}}"#,
            dest("space", &space("S-WORK"))
        );
        routing(json.as_bytes(), &mut named);
        assert_eq!(
            named.fallback,
            Some(Rule {
                site: String::new(),
                space: Some("S-WORK".into()),
                little: false
            })
        );
    }

    #[test]
    fn arc_text_becomes_a_site() {
        assert_eq!(
            site("meet.google.com", false).as_deref(),
            Some("*meet.google.com*")
        );
        assert_eq!(
            site("jira.example/browse", false).as_deref(),
            Some("*jira.example/browse*")
        );
        assert_eq!(
            site("https://www.docs.example/", false).as_deref(),
            Some("*docs.example*")
        );
        assert_eq!(
            site("Figma.com/file?x=1", false).as_deref(),
            Some("*figma.com/file*")
        );
        assert_eq!(
            site("calendar.example", true).as_deref(),
            Some("calendar.example")
        );
        assert_eq!(
            site("http://a.example/#top", true).as_deref(),
            Some("a.example")
        );
        assert_eq!(site("www.", false), None);
        assert_eq!(site(" / ", true), None);
    }

    #[test]
    fn archive_is_web_tabs_newest_first_with_their_space() {
        let tabs = archive(archive_json().as_bytes());
        let urls: Vec<&str> = tabs.iter().map(|t| t.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://little.example/",
                "https://report.example/q3",
                "https://old-news.example/"
            ]
        );
        let spaces: Vec<Option<&str>> = tabs.iter().map(|t| t.space.as_deref()).collect();
        assert_eq!(spaces, [None, Some("S-WORK"), Some("S-PERSONAL")]);
        let titles: Vec<&str> = tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Saved", "Report", "Saved"]);
        assert!(archive(b"[1]").is_empty());
    }

    #[test]
    fn reads_both_files_beside_the_sidebar() {
        let base = std::env::temp_dir().join(format!("import-arc-extras-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("Arc").join("User Data");
        std::fs::create_dir_all(&root).unwrap();
        let arc = folder(&root).unwrap();
        assert_eq!(arc, base.join("Arc"));
        assert_eq!(read(&arc), Read::default()); // neither file: nothing, no error
        std::fs::write(arc.join(ROUTING_FILE), routing_json()).unwrap();
        std::fs::write(arc.join(ARCHIVE_FILE), archive_json()).unwrap();
        let both = read(&arc);
        assert_eq!(
            (both.rules.len(), both.skipped, both.archived.len()),
            (5, 4, 3)
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
