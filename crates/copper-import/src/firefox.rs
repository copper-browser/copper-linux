//! Firefox and Zen (Mozilla's engine, Gecko; macOS: `FlowFirefox.swift`,
//! copper-browser/Copper#212).
//!
//! Each profile in `profiles.ini` with a `places.sqlite` is read; the one
//! this install opens comes first and its spaces wear the shared jar, as
//! Chrome's `Default` does.
//!
//! - **Open tabs** from the newest session file
//!   (`sessionstore-backups/recovery.jsonlz4` while it runs,
//!   `sessionstore.jsonlz4` after a quit, Zen's `zen-sessions.jsonlz4`),
//!   mozLz4-wrapped JSON. Firefox: a space per window, pinned tabs as pins,
//!   tab groups. Zen: a space per Zen space (name and emoji), Essentials as
//!   pins, a space's pinned tabs as Saved, Glance previews left out.
//! - **Bookmarks and history** from `places.sqlite`, copied with its `-wal`
//!   (the newest rows while the browser runs). [`crate::bookmarks::read`]
//!   and [`crate::history::read_all`] take a Firefox profile folder as they
//!   take a Chromium one.
//!
//! Passwords (`logins.json` + `key4.db`) aren't read here: they come over
//! through Firefox's own export (about:logins), like every browser's on
//! Windows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use copper_core::bookmarks::Bookmark;
use copper_core::date::SwiftDate;
use copper_core::groups::TabGroup;
use copper_core::session::Space;
use rusqlite::Connection;
use serde_json::Value;

use crate::history::Place;
use crate::tabs::{ImportedSpace, OpenTab};
use crate::{Copied, ImportError};

/// One profile as `profiles.ini` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Under the root (`Profiles/ab12.default-release`) or absolute.
    pub path: String,
    pub name: String,
    /// The one this install opens: its `[Install…] Default`, else `Default=1`.
    pub everyday: bool,
}

/// `profiles.ini`'s profiles, in file order.
pub fn ini(text: &str) -> Vec<Profile> {
    let mut sections: Vec<(String, HashMap<String, String>)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), HashMap::new()));
        } else if let Some((k, v)) = line.split_once('=')
            && let Some((_, keys)) = sections.last_mut()
        {
            keys.insert(k.to_string(), v.to_string());
        }
    }
    let opened = sections
        .iter()
        .find(|(n, _)| n.starts_with("Install"))
        .and_then(|(_, k)| k.get("Default"))
        .or_else(|| {
            sections
                .iter()
                .find(|(n, k)| {
                    n.starts_with("Profile") && k.get("Default").map(String::as_str) == Some("1")
                })
                .and_then(|(_, k)| k.get("Path"))
        })
        .cloned();
    sections
        .iter()
        .filter(|(n, _)| n.starts_with("Profile"))
        .filter_map(|(_, k)| {
            let path = k.get("Path")?.clone();
            Some(Profile {
                name: k.get("Name").cloned().unwrap_or_else(|| path.clone()),
                everyday: opened.as_ref() == Some(&path),
                path,
            })
        })
        .collect()
}

/// A profile's folder (`Path::join` keeps an absolute path as it is).
pub fn folder(root: &Path, path: &str) -> PathBuf {
    root.join(path)
}

/// The profiles under `root` with something in them (a `places.sqlite`),
/// the everyday one first. No `profiles.ini` (a copy of the folder): every
/// folder under `Profiles/`.
pub fn profiles(root: &Path) -> Vec<Profile> {
    let mut found = std::fs::read_to_string(root.join("profiles.ini"))
        .map(|t| ini(&t))
        .unwrap_or_default();
    if found.is_empty() {
        let mut names: Vec<String> = std::fs::read_dir(root.join("Profiles"))
            .map(|r| {
                r.flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        found = names
            .into_iter()
            .map(|n| Profile {
                path: format!("Profiles/{n}"),
                name: n,
                everyday: false,
            })
            .collect();
    }
    found.retain(|p| folder(root, &p.path).join("places.sqlite").is_file());
    if !found.iter().any(|p| p.everyday)
        && let Some(first) = found.first_mut()
    {
        first.everyday = true;
    }
    found.sort_by_key(|p| !p.everyday);
    found
}

// MARK: - open tabs

/// Firefox's LZ4 wrapper: `mozLz40\0`, the size (u32, little-endian), then
/// one raw LZ4 block.
pub fn moz_lz4(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() <= 12 || &data[..8] != b"mozLz40\0" {
        return None;
    }
    let size = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    if size == 0 || size >= 1 << 30 {
        return None;
    }
    lz4_flex::block::decompress(&data[12..], size)
        .ok()
        .filter(|d| !d.is_empty())
}

/// A profile's session files, newest first.
fn session_files(profile: &Path) -> Vec<PathBuf> {
    let modified = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut files: Vec<PathBuf> = [
        "sessionstore-backups/recovery.jsonlz4",
        "sessionstore.jsonlz4",
        "zen-sessions.jsonlz4",
        "sessionstore-backups/recovery.baklz4",
    ]
    .iter()
    .map(|f| profile.join(f))
    .filter(|p| p.is_file())
    .collect();
    files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
    files
}

/// Every profile's open tabs. A profile with no session file has none
/// open; when every file there is unreadable, that is the error.
pub fn read_tabs(root: &Path, source: &str) -> Result<Vec<ImportedSpace>, ImportError> {
    let picked: Vec<(PathBuf, Profile)> = profiles(root)
        .into_iter()
        .map(|p| (folder(root, &p.path), p))
        .collect();
    read_these(&picked, source)
}

/// One profile folder's open tabs, named and worn as [`read_tabs`] would.
pub fn read_profile_tabs(dir: &Path, source: &str) -> Result<Vec<ImportedSpace>, ImportError> {
    let listed = dir
        .ancestors()
        .skip(1)
        .find(|a| a.join("profiles.ini").is_file())
        .and_then(|root| {
            profiles(root)
                .into_iter()
                .find(|p| folder(root, &p.path) == dir)
        });
    let profile = listed.unwrap_or_else(|| Profile {
        path: String::new(),
        name: String::new(),
        everyday: true,
    });
    read_these(&[(dir.to_path_buf(), profile)], source)
}

fn read_these(
    picked: &[(PathBuf, Profile)],
    source: &str,
) -> Result<Vec<ImportedSpace>, ImportError> {
    let mut out = Vec::new();
    let (mut files, mut read, mut in_use) = (false, false, false);
    for (dir, profile) in picked {
        for file in session_files(dir) {
            files = true;
            let data = match crate::copy_read(&file) {
                Ok(d) => d,
                Err(e) => {
                    in_use |= crate::copy::is_in_use(&e);
                    continue;
                }
            };
            let Some(top) = moz_lz4(&data).and_then(|t| serde_json::from_slice::<Value>(&t).ok())
            else {
                continue;
            };
            read = true;
            let (name, worn) = if profile.everyday {
                (source.to_string(), None)
            } else {
                (
                    format!("{source} · {}", profile.name),
                    Some(profile.path.as_str()),
                )
            };
            out.extend(spaces(&top, &name, worn));
            break;
        }
    }
    if files && !read {
        let what = format!("{source}'s session files");
        return Err(if in_use {
            ImportError::InUse(what)
        } else {
            ImportError::Unreadable(what)
        });
    }
    Ok(out)
}

/// One session file as spaces. Firefox: a space per window ("Firefox",
/// "Firefox 2"), pinned tabs as pins, tab groups. Zen: a space per Zen
/// space, Essentials as pins, a space's pinned tabs as Saved. Zen's own
/// `zen-sessions` file is one window: its tabs and spaces at the top.
pub fn spaces(top: &Value, base: &str, profile: Option<&str>) -> Vec<ImportedSpace> {
    let windows: Vec<&Value> = match top.get("windows").and_then(Value::as_array) {
        Some(w) => w.iter().collect(),
        None if top.get("tabs").is_some() => vec![top],
        None => Vec::new(),
    };
    let list = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    let new_space = |name: String, icon: Option<String>| {
        let mut space = Space::new(name);
        space.profile = profile.map(str::to_string);
        space.icon = icon;
        ImportedSpace {
            space,
            groups: Vec::new(),
            tabs: Vec::new(),
        }
    };
    let mut out: Vec<ImportedSpace> = Vec::new();
    let mut zen: HashMap<String, usize> = HashMap::new();
    for window in windows.into_iter().filter(|w| !flag(w, "isPrivate")) {
        let mut groups: HashMap<String, TabGroup> = HashMap::new();
        for raw in list(window, "groups")
            .iter()
            .chain(&list(window, "folders"))
        {
            let Some(id) = text(raw, "id") else { continue };
            if groups.contains_key(&id) {
                continue;
            }
            let label = text(raw, "name").unwrap_or_default();
            let mut group = TabGroup::new(
                if label.is_empty() {
                    "Tab Group".into()
                } else {
                    label
                },
                hue(raw.get("color").and_then(Value::as_str)),
            );
            group.collapsed = flag(raw, "collapsed");
            groups.insert(id, group);
        }
        let zen_spaces = list(window, "spaces");
        let mut home = out.len();
        if zen_spaces.is_empty() {
            let number = out.len() + 1;
            out.push(new_space(
                if number == 1 {
                    base.to_string()
                } else {
                    format!("{base} {number}")
                },
                None,
            ));
        } else {
            for space in &zen_spaces {
                let Some(uuid) = text(space, "uuid") else {
                    continue;
                };
                if zen.contains_key(&uuid) {
                    continue;
                }
                let label = text(space, "name").unwrap_or_default();
                zen.insert(uuid, out.len());
                out.push(new_space(
                    if label.is_empty() {
                        base.to_string()
                    } else {
                        label
                    },
                    text(space, "icon"),
                ));
            }
            home = text(window, "activeZenSpace")
                .and_then(|u| zen.get(&u).copied())
                .or_else(|| text(&zen_spaces[0], "uuid").and_then(|u| zen.get(&u).copied()))
                .unwrap_or(home);
            if home >= out.len() {
                continue;
            }
        }
        let selected = window
            .get("selected")
            .and_then(Value::as_i64)
            .map(|s| s - 1);
        for (index, raw) in list(window, "tabs").iter().enumerate() {
            if flag(raw, "zenIsGlance") {
                continue;
            }
            let Some((url, title)) = page(raw) else {
                continue;
            };
            let target = text(raw, "zenWorkspace")
                .and_then(|u| zen.get(&u).copied())
                .unwrap_or(home);
            let pinned = flag(raw, "pinned");
            let essential = flag(raw, "zenEssential");
            let mut tab = OpenTab {
                url,
                title,
                pinned: if zen_spaces.is_empty() {
                    pinned
                } else {
                    essential
                },
                saved: !zen_spaces.is_empty() && pinned && !essential,
                group: None,
                seen: raw
                    .get("lastAccessed")
                    .and_then(Value::as_f64)
                    .map(|ms| ms / 1000.0),
                active: Some(index as i64) == selected,
            };
            if let Some(group) = text(raw, "groupId").and_then(|id| groups.get(&id)) {
                tab.group = Some(group.id.clone());
                if !out[target].groups.iter().any(|g| g.id == group.id) {
                    out[target].groups.push(group.clone());
                }
            }
            out[target].tabs.push(tab);
        }
    }
    out
}

/// The page a session tab shows: its current history entry (`index` is
/// 1-based), or what was typed into a tab that never loaded. Web pages
/// only; no title is its host.
fn page(tab: &Value) -> Option<(String, String)> {
    let entries = tab
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let index = tab
        .get("index")
        .and_then(Value::as_i64)
        .unwrap_or(entries.len() as i64)
        - 1;
    let empty = Value::Null;
    let entry = usize::try_from(index)
        .ok()
        .and_then(|i| entries.get(i))
        .or(entries.last())
        .unwrap_or(&empty);
    let text = entry
        .get("url")
        .and_then(Value::as_str)
        .or_else(|| tab.get("userTypedValue").and_then(Value::as_str))?;
    let url = url::Url::parse(text).ok()?;
    let host = url.host_str()?.to_string();
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let title = entry.get("title").and_then(Value::as_str).unwrap_or("");
    Some((
        text.to_string(),
        if title.is_empty() { host } else { title.into() },
    ))
}

/// Firefox's tab group colours on Copper's hue wheel; grey has none.
fn hue(color: Option<&str>) -> Option<f64> {
    Some(match color? {
        "red" => 0.0,
        "orange" => 0.08,
        "yellow" => 0.15,
        "green" => 0.35,
        "cyan" => 0.5,
        "blue" => 0.6,
        "purple" => 0.75,
        "pink" => 0.9,
        _ => return None,
    })
}

// MARK: - places.sqlite

/// A private copy of a SQLite file and its `-wal`, opened read-write so
/// the log is applied (the browser's own file is only ever copied).
fn open_copy(file: &Path) -> Result<(Copied, Connection), ImportError> {
    let what = file.display().to_string();
    let copy = Copied::of(file).map_err(|e| crate::copy::read_error(what.clone(), &e))?;
    let db = Connection::open(&copy.path).map_err(|_| ImportError::Unreadable(what))?;
    Ok((copy, db))
}

/// One `places.sqlite`'s bookmark roots: the toolbar, the Bookmarks Menu,
/// Other Bookmarks and Mobile, by their fixed guids.
pub(crate) type Roots = [Vec<Bookmark>; 4];

pub(crate) fn bookmark_roots(file: &Path) -> Option<Roots> {
    struct Row {
        id: i64,
        folder: bool,
        title: String,
        url: Option<String>,
    }
    let (_copy, db) = open_copy(file).ok()?;
    let mut st = db
        .prepare(
            "SELECT b.id, b.type, b.parent, b.title, p.url, b.guid FROM moz_bookmarks b \
             LEFT JOIN moz_places p ON p.id = b.fk ORDER BY b.parent, b.position",
        )
        .ok()?;
    let mut children: HashMap<i64, Vec<Row>> = HashMap::new();
    let mut roots: HashMap<String, i64> = HashMap::new();
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .ok()?;
    for row in rows {
        let (id, kind, parent, title, url, guid) = row.ok()?;
        if let Some(g) = guid {
            roots.insert(g, id);
        }
        // 1 a bookmark, 2 a folder, 3 a separator.
        if !matches!(kind, Some(1 | 2)) {
            continue;
        }
        children.entry(parent.unwrap_or(0)).or_default().push(Row {
            id,
            folder: kind == Some(2),
            title: title.unwrap_or_default(),
            url,
        });
    }
    fn build(
        parent: i64,
        children: &HashMap<i64, Vec<Row>>,
        seen: &mut std::collections::HashSet<i64>,
    ) -> Vec<Bookmark> {
        if !seen.insert(parent) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for row in children.get(&parent).map(Vec::as_slice).unwrap_or_default() {
            if row.folder {
                let title = if row.title.is_empty() {
                    "Folder"
                } else {
                    &row.title
                };
                out.push(Bookmark::folder(title, build(row.id, children, seen)));
            } else if let Some(address) = &row.url
                && url::Url::parse(address).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
            {
                out.push(Bookmark::site(&row.title, address));
            }
        }
        out
    }
    let mut seen = std::collections::HashSet::new();
    Some(
        [
            "toolbar_____",
            "menu________",
            "unfiled_____",
            "mobile______",
        ]
        .map(|guid| {
            roots
                .get(guid)
                .map(|id| build(*id, &children, &mut seen))
                .unwrap_or_default()
        }),
    )
}

/// One `places.sqlite`'s visible web pages with a visit, newest first, at
/// most `limit`.
pub(crate) fn places(file: &Path, limit: usize) -> Result<Vec<Place>, ImportError> {
    let (_copy, db) = open_copy(file)?;
    let unreadable = |_| ImportError::Unreadable(file.display().to_string());
    let mut st = db
        .prepare(
            "SELECT url, title, visit_count, last_visit_date FROM moz_places \
             WHERE hidden = 0 AND visit_count > 0 AND (url LIKE 'http://%' OR url LIKE 'https://%') \
             ORDER BY last_visit_date DESC LIMIT ?1",
        )
        .map_err(unreadable)?;
    let now = SwiftDate::now();
    let rows = st
        .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(unreadable)?;
    Ok(rows
        .flatten()
        .filter_map(|(url, title, count, micros)| {
            let url = url.filter(|u| url::Url::parse(u).is_ok())?;
            Some(Place {
                url,
                title: title.unwrap_or_default(),
                count: count.unwrap_or(1).max(1),
                // Microseconds since 1970.
                last: micros
                    .filter(|m| *m > 0)
                    .map(|m| SwiftDate::from_unix(m as f64 / 1_000_000.0))
                    .unwrap_or(now),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    // FlowFirefoxTests (Copper#212), on small synthetic profiles.
    use super::*;
    use serde_json::json;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("gecko-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Scratch(root)
        }

        /// A profile folder with a places.sqlite, so it counts.
        fn profile(&self, path: &str, sql: &str) -> PathBuf {
            let dir = self.0.join(path);
            std::fs::create_dir_all(&dir).unwrap();
            let db = Connection::open(dir.join("places.sqlite")).unwrap();
            db.execute_batch("CREATE TABLE IF NOT EXISTS x (y);")
                .unwrap();
            db.execute_batch(sql).unwrap();
            dir
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_installs_profile_comes_first() {
        let found = ini(
            "[General]\nStartWithLastProfile=1\n\n[Profile1]\nName=default\nIsRelative=1\nPath=Profiles/b.default\nDefault=1\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/a.default-release\n\n[Install2656FF1E876E9973]\nDefault=Profiles/a.default-release\nLocked=1\n",
        );
        let paths: Vec<&str> = found.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["Profiles/b.default", "Profiles/a.default-release"]);
        assert_eq!(
            found.iter().map(|p| p.everyday).collect::<Vec<_>>(),
            [false, true]
        );
        // No [Install…]: Default=1 is the one.
        let old = ini("[Profile0]\nName=a\nPath=a\n[Profile1]\nName=b\nPath=b\nDefault=1\n");
        assert_eq!(
            old.iter().map(|p| p.everyday).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn only_profiles_with_something_in_them_are_listed() {
        let s = Scratch::new("listed");
        s.profile("Profiles/a.default-release", "");
        std::fs::create_dir_all(s.0.join("Profiles/b.default")).unwrap();
        std::fs::write(
            s.0.join("profiles.ini"),
            "[Profile1]\nName=default\nPath=Profiles/b.default\nDefault=1\n[Profile0]\nName=default-release\nPath=Profiles/a.default-release\n",
        )
        .unwrap();
        // b is Default=1 but has nothing; a is the one there is, so the everyday one.
        let found = profiles(&s.0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "Profiles/a.default-release");
        assert!(found[0].everyday);
        // The same through the crate's own profile list and picker.
        assert_eq!(crate::profiles(&s.0), ["Profiles/a.default-release"]);
        assert_eq!(
            crate::profile_infos(&s.0)[0].name.as_deref(),
            Some("default-release")
        );
    }

    #[test]
    fn without_profiles_ini_every_folder_under_profiles() {
        let s = Scratch::new("noini");
        s.profile("Profiles/z.two", "");
        s.profile("Profiles/a.one", "");
        let found = profiles(&s.0);
        let paths: Vec<&str> = found.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["Profiles/a.one", "Profiles/z.two"]);
        assert!(found[0].everyday && !found[1].everyday);
    }

    fn pack(json: &[u8]) -> Vec<u8> {
        let mut out = b"mozLz40\0".to_vec();
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend(lz4_flex::block::compress(json));
        out
    }

    #[test]
    fn moz_lz4_round_trips() {
        let json = format!(
            r#"{{"windows":[{{"tabs":[]}}],"padding":"{}"}}"#,
            "abc".repeat(400)
        );
        let file = pack(json.as_bytes());
        assert!(file.len() < json.len());
        assert_eq!(moz_lz4(&file).as_deref(), Some(json.as_bytes()));
        assert_eq!(moz_lz4(b"not a session"), None);
        let mut bad = file.clone();
        bad[3] = b'X'; // a wrong magic
        assert_eq!(moz_lz4(&bad), None);
        let mut short = file.clone();
        short[8..12].copy_from_slice(&3u32.to_le_bytes()); // says smaller than it is
        assert_eq!(moz_lz4(&short), None);
        assert_eq!(moz_lz4(&file[..file.len() - 5]), None); // cut off
    }

    fn tab(url: &str, title: &str, extra: Value) -> Value {
        let mut out = json!({
            "entries": [{"url": "https://old.example/", "title": "Old"}, {"url": url, "title": title}],
            "index": 2,
        });
        for (k, v) in extra.as_object().unwrap() {
            out[k] = v.clone();
        }
        out
    }

    fn host(t: &OpenTab) -> String {
        url::Url::parse(&t.url)
            .unwrap()
            .host_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn firefox_windows_are_spaces_with_pins_and_groups() {
        let session = json!({"windows": [
            {"selected": 2, "groups": [{"id": "g1", "name": "Research", "color": "blue", "collapsed": true}],
             "tabs": [
                tab("https://pinned.example/", "Pinned", json!({"pinned": true, "lastAccessed": 1_795_000_000_000.0})),
                tab("https://loose.example/", "", json!({})),
                tab("about:blank", "", json!({})),
                tab("https://grouped.example/", "", json!({"groupId": "g1"})),
             ]},
            {"isPrivate": true, "tabs": [tab("https://secret.example/", "", json!({}))]},
            {"tabs": [tab("https://second.example/", "", json!({}))]},
        ]});
        let spaces = spaces(&session, "Firefox", None);
        let names: Vec<&str> = spaces.iter().map(|s| s.space.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "Firefox 2"]);
        let first = &spaces[0];
        assert_eq!(
            first.tabs.iter().map(host).collect::<Vec<_>>(),
            ["pinned.example", "loose.example", "grouped.example"]
        );
        assert!(first.tabs[0].pinned && !first.tabs[0].saved);
        assert_eq!(first.tabs[0].title, "Pinned");
        assert_eq!(first.tabs[0].seen, Some(1_795_000_000.0));
        assert_eq!(first.tabs[1].title, "loose.example"); // no title: its host
        assert!(first.tabs[1].active);
        assert_eq!(first.groups.len(), 1);
        let g = &first.groups[0];
        assert!(g.name == "Research" && g.collapsed && g.hue == Some(0.6));
        assert_eq!(first.tabs[2].group.as_ref(), Some(&g.id));
        assert_eq!(
            spaces[1].tabs.iter().map(host).collect::<Vec<_>>(),
            ["second.example"]
        );
        assert!(spaces.iter().all(|s| s.space.profile.is_none()));
    }

    #[test]
    fn zen_spaces_essentials_and_pinned_tabs() {
        let (home, work) = ("{07d9b62a}", "{6c375391}");
        let session = json!({"windows": [{
            "activeZenSpace": home,
            "spaces": [{"uuid": home, "name": "Space"}, {"uuid": work, "name": "Work", "icon": "💼"}],
            "tabs": [
                tab("https://essential.example/", "", json!({"pinned": true, "zenEssential": true})),
                tab("https://saved.example/", "", json!({"pinned": true, "zenWorkspace": home})),
                tab("https://home.example/", "", json!({"zenWorkspace": home})),
                tab("https://glance.example/", "", json!({"zenWorkspace": home, "zenIsGlance": true})),
                tab("https://work.example/", "", json!({"zenWorkspace": work})),
            ],
        }]});
        let spaces = spaces(&session, "Zen", Some("Profiles/x"));
        let names: Vec<&str> = spaces.iter().map(|s| s.space.name.as_str()).collect();
        assert_eq!(names, ["Space", "Work"]);
        assert_eq!(spaces[1].space.icon.as_deref(), Some("💼"));
        assert!(
            spaces
                .iter()
                .all(|s| s.space.profile.as_deref() == Some("Profiles/x"))
        );
        assert_eq!(
            spaces[0].tabs.iter().map(host).collect::<Vec<_>>(),
            ["essential.example", "saved.example", "home.example"]
        );
        assert!(spaces[0].tabs[0].pinned && !spaces[0].tabs[0].saved); // Essentials: pins
        assert!(!spaces[0].tabs[1].pinned && spaces[0].tabs[1].saved); // a space's pinned tab: Saved
        assert_eq!(
            spaces[1].tabs.iter().map(host).collect::<Vec<_>>(),
            ["work.example"]
        );
        // Zen's own zen-sessions file: one window at the top.
        let flat = json!({"spaces": [{"uuid": work, "name": "Work"}], "tabs": [tab("https://w.example/", "", json!({}))]});
        assert_eq!(super::spaces(&flat, "Zen", None)[0].tabs.len(), 1);
    }

    #[test]
    fn session_files_read_through_the_crates_tabs_entry_points() {
        let s = Scratch::new("tabs");
        let a = s.profile("Profiles/a.default", "");
        let b = s.profile("Profiles/b.work", "");
        std::fs::write(
            s.0.join("profiles.ini"),
            "[Profile0]\nName=default\nPath=Profiles/a.default\nDefault=1\n[Profile1]\nName=Work\nPath=Profiles/b.work\n",
        )
        .unwrap();
        let one = |url: &str| {
            pack(
                json!({"windows": [{"tabs": [tab(url, "", json!({}))]}]})
                    .to_string()
                    .as_bytes(),
            )
        };
        std::fs::write(a.join("sessionstore.jsonlz4"), one("https://a.example/")).unwrap();
        std::fs::create_dir_all(b.join("sessionstore-backups")).unwrap();
        std::fs::write(
            b.join("sessionstore-backups/recovery.jsonlz4"),
            one("https://b.example/"),
        )
        .unwrap();

        let all = crate::tabs::read(&s.0, "Firefox").unwrap();
        let names: Vec<&str> = all.iter().map(|s| s.space.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "Firefox · Work"]);
        assert_eq!(all[0].space.profile, None);
        assert_eq!(all[1].space.profile.as_deref(), Some("Profiles/b.work"));
        let work = crate::tabs::read_profile(&s.0.join("Profiles/b.work"), "Firefox").unwrap();
        assert_eq!(work[0].space.name, "Firefox · Work");
        assert_eq!(work[0].tabs[0].url, "https://b.example/");

        // Every session file unreadable: trouble, not "no tabs".
        std::fs::write(a.join("sessionstore.jsonlz4"), b"mozLz40\0junk").unwrap();
        std::fs::write(b.join("sessionstore-backups/recovery.jsonlz4"), b"junk").unwrap();
        assert!(matches!(
            crate::tabs::read(&s.0, "Firefox"),
            Err(ImportError::Unreadable(_))
        ));
    }

    #[test]
    fn bookmarks_and_history() {
        let s = Scratch::new("places");
        let micros = (copper_core::date::now_unix() * 1_000_000.0) as i64;
        let dir = s.profile(
            "Profiles/a.default",
            &format!(
                "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_date INTEGER);
                 CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT, guid TEXT);
                 INSERT INTO moz_places VALUES (1, 'https://a.example/', 'A', 3, 0, {micros}), (2, 'https://b.example/', 'B', 1, 0, {}),
                   (3, 'https://never.example/', 'Never visited', 0, 0, NULL), (4, 'place:sort=8', 'Query', 1, 1, NULL);
                 INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, 0, '', 'root________'),
                   (2, 2, NULL, 1, 0, 'menu', 'menu________'), (3, 2, NULL, 1, 1, 'toolbar', 'toolbar_____'),
                   (4, 2, NULL, 1, 3, 'unfiled', 'unfiled_____'), (5, 2, NULL, 1, 4, 'mobile', 'mobile______'),
                   (10, 1, 1, 3, 0, 'A on the bar', 'x1'), (11, 2, NULL, 3, 1, 'Reading', 'x2'), (12, 1, 2, 11, 0, 'B', 'x3'),
                   (13, 3, NULL, 11, 1, '', 'x4'), (14, 1, 4, 11, 2, 'Query', 'x5'), (15, 1, 3, 2, 0, 'In the menu', 'x6');",
                micros - 5_000_000
            ),
        );
        let read = crate::bookmarks::read(std::slice::from_ref(&dir));
        assert!(read.complete());
        let titles: Vec<&str> = read.nodes.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["A on the bar", "Reading", "Bookmarks Menu"]);
        // The separator and the place: query stay.
        let reading: Vec<&str> = read.nodes[1]
            .kids()
            .iter()
            .map(|n| n.title.as_str())
            .collect();
        assert_eq!(reading, ["B"]);
        assert_eq!(read.count(), 3);

        let places = crate::history::read_all(std::slice::from_ref(&dir), 100);
        assert!(places.complete());
        let urls: Vec<&str> = places.places.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://a.example/", "https://b.example/"]);
        assert_eq!(places.places[0].count, 3);
        assert!((places.places[0].last.unix() - micros as f64 / 1e6).abs() < 0.01);
        assert_eq!(
            crate::history::read_all(std::slice::from_ref(&dir), 1)
                .places
                .len(),
            1
        );

        // A places.sqlite that isn't one is reported, never "nothing there".
        let broken = s.0.join("Profiles/broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("places.sqlite"), b"not sqlite").unwrap();
        assert!(!crate::bookmarks::read(std::slice::from_ref(&broken)).complete());
        assert!(!crate::history::read_all(&[broken], 10).complete());
    }
}
