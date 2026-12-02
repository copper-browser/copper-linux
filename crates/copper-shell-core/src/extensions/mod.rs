//! Chrome extensions: what is installed and how it got there (Mac
//! `Extensions.swift` `Installed`, `install(from:)`, `installFolder`,
//! `remove`; `Crx.swift`). The engine runs them — WebView2 from each
//! extension's folder; WebKitGTK has no WebExtensions — and this is the
//! engine-free half: the list, the Chrome Web Store install, the folder
//! install, what a manifest says, and the words for what it may do.
//!
//! Files as the Mac keeps them: `<data>/Extensions/installed.json` (the
//! list, the Mac's JSON) and `<data>/Extensions/<id>/` (each unpacked
//! extension). An install is unpacked into `.staging-<id>` first, asked
//! about, then moved into place — on no, nothing is left behind.
//!
//! Ids: a store extension keeps its Chrome Web Store id; one loaded from a
//! folder is `local-` and eight hex digits, as on the Mac. So that the
//! engine runs it under a stable Chrome id (its `chrome-extension://` origin,
//! where its storage lives), each unpacked copy carries a manifest `key`: the
//! store's own public key, or for a folder one made from its local id.

pub mod crx;
pub mod zip;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub use crx::Refused;

/// The engine's own content-filter extensions are named this way
/// (WebView2's `dnr::EXTENSION_NAME_PREFIX`); never listed as the person's.
pub const INTERNAL_PREFIX: &str = "Copper filter: ";

/// An extension of Copper's own, not one the person installed.
pub fn is_internal(name: &str) -> bool {
    name.starts_with(INTERNAL_PREFIX)
}

/// One installed extension, as Settings lists it (the Mac's `Installed`,
/// field for field, so the file reads the same).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    /// The Chrome Web Store id, or `local-…` for one loaded from a folder.
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub from_store: bool,
    /// The permissions it was installed with.
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    /// For one loaded from a folder: where that folder is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The profiles it runs in ("" is Shared); `None`: every profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<String>>,
}

/// `<data>/Extensions`.
pub fn folder(data: &Path) -> PathBuf {
    data.join("Extensions")
}

/// Where extension `id` is unpacked.
pub fn folder_for(data: &Path, id: &str) -> PathBuf {
    folder(data).join(id)
}

fn list_path(data: &Path) -> PathBuf {
    folder(data).join("installed.json")
}

/// The installed list (empty when there is none or it doesn't read).
pub fn load(data: &Path) -> Vec<Installed> {
    fs::read(list_path(data))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Write the installed list.
pub fn save(data: &Path, list: &[Installed]) -> Result<(), String> {
    let bytes = serde_json::to_vec(list).map_err(|e| e.to_string())?;
    fs::create_dir_all(folder(data)).map_err(|e| e.to_string())?;
    copper_core::store::write_atomic(&list_path(data), &bytes, false, false)
        .map_err(|e| e.to_string())
}

/// What a manifest says, with `__MSG_…__` names read from its default locale.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub name: String,
    pub version: String,
    pub description: String,
    /// The largest icon's path in the folder.
    pub icon: Option<String>,
    /// The toolbar button's popup page (`action` / `browser_action`).
    pub popup: Option<String>,
    /// Its options page (`options_ui.page` / `options_page`).
    pub options: Option<String>,
    /// API permissions, sorted.
    pub permissions: Vec<String>,
    /// Sites: host permissions and content-script matches.
    pub sites: Vec<String>,
    /// The manifest's `key`, base64.
    pub key: Option<String>,
}

/// Read `dir/manifest.json`.
pub fn facts(dir: &Path) -> Result<Facts, String> {
    let m = read_manifest(dir)?;
    let s = |v: &Value| v.as_str().map(str::to_string);
    let text = |k: &str| m.get(k).and_then(s).unwrap_or_default();
    let locale = m.get("default_locale").and_then(Value::as_str);
    let msg = |t: String| localized(dir, locale, &t).unwrap_or(t);
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .map(|a| a.iter().filter_map(s).collect())
            .unwrap_or_default()
    };
    let mut permissions = Vec::new();
    let mut sites = Vec::new();
    // MV2 mixes sites into `permissions`.
    for p in strings(m.get("permissions")) {
        if p.contains("://") || p == "<all_urls>" {
            sites.push(p);
        } else {
            permissions.push(p);
        }
    }
    sites.extend(strings(m.get("host_permissions")));
    for cs in m
        .get("content_scripts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        sites.extend(strings(cs.get("matches")));
    }
    permissions.sort();
    permissions.dedup();
    sites.dedup();
    let icon = m.get("icons").and_then(Value::as_object).and_then(|o| {
        o.iter()
            .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, s(v)?)))
            .max_by_key(|(size, _)| *size)
            .map(|(_, p)| p)
    });
    let popup = ["action", "browser_action", "page_action"]
        .iter()
        .find_map(|k| m.get(*k)?.get("default_popup").and_then(s))
        .filter(|p| !p.is_empty());
    let options = m
        .get("options_ui")
        .and_then(|o| o.get("page"))
        .and_then(s)
        .or_else(|| m.get("options_page").and_then(s))
        .filter(|p| !p.is_empty());
    Ok(Facts {
        name: msg(text("name")),
        version: text("version"),
        description: msg(text("description")),
        icon,
        popup,
        options,
        permissions,
        sites,
        key: m.get("key").and_then(s),
    })
}

fn read_manifest(dir: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let bytes = fs::read(dir.join("manifest.json")).map_err(|_| "no manifest.json".to_string())?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("manifest.json isn't an object".into()),
        Err(e) => Err(format!("manifest.json: {e}")),
    }
}

/// `__MSG_name__` from `_locales/<locale>/messages.json` (keys any case).
fn localized(dir: &Path, locale: Option<&str>, text: &str) -> Option<String> {
    let key = text.strip_prefix("__MSG_")?.strip_suffix("__")?;
    let file = dir
        .join("_locales")
        .join(locale.unwrap_or("en"))
        .join("messages.json");
    let messages: serde_json::Map<String, Value> =
        serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    messages
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| v.get("message")?.as_str())
        .map(str::to_string)
}

/// What it will be able to do, in the Mac's sentences (`describe`).
pub fn describe(f: &Facts) -> Vec<String> {
    let mut out = Vec::new();
    let host = |p: &str| p.split("://").nth(1)?.split('/').next().map(str::to_string);
    let everywhere = f
        .sites
        .iter()
        .any(|p| p == "<all_urls>" || host(p).as_deref() == Some("*"));
    if everywhere {
        out.push("Read and change everything on every website".to_string());
    } else if !f.sites.is_empty() {
        let mut hosts: Vec<String> = f
            .sites
            .iter()
            .filter_map(|p| host(p))
            .map(|h| h.trim_start_matches("*.").to_string())
            .filter(|h| !h.is_empty())
            .collect();
        hosts.dedup();
        let more = hosts.len().saturating_sub(4);
        let mut line = format!(
            "Read and change what's on {}",
            hosts[..hosts.len().min(4)].join(", ")
        );
        if more > 0 {
            line.push_str(&format!(" and {more} more"));
        }
        out.push(line);
    }
    const WORDS: &[(&str, &str)] = &[
        ("tabs", "See your open tabs and their addresses"),
        ("cookies", "Read and change cookies"),
        ("webNavigation", "See where you go"),
        ("webRequest", "See the requests pages make"),
        (
            "declarativeNetRequest",
            "Block or change requests pages make",
        ),
        ("clipboardWrite", "Write to the clipboard"),
        ("nativeMessaging", "Talk to apps on this computer"),
        ("scripting", "Run scripts in pages"),
        ("userScripts", "Run scripts you add to it on websites"),
        ("history", "Read and change your history"),
        ("bookmarks", "Read and change your bookmarks"),
        ("downloads", "Manage your downloads"),
        ("privacy", "Change your privacy settings"),
        ("browsingData", "Clear your browsing data"),
        ("management", "See your other extensions"),
        ("notifications", "Show notifications"),
    ];
    for (perm, sentence) in WORDS {
        if f.permissions.iter().any(|p| p == perm) {
            out.push((*sentence).to_string());
        }
    }
    out
}

/// The install question's detail (`ask(install:wants:)`).
pub fn wants_detail(wants: &[String]) -> String {
    if wants.is_empty() {
        "It doesn't ask for anything special.".into()
    } else {
        format!("It will be able to:\n• {}", wants.join("\n• "))
    }
}

/// The Chrome id an unpacked folder runs under: its manifest `key`'s.
pub fn chrome_id(dir: &Path) -> Option<String> {
    let key = facts(dir).ok()?.key?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(key.split_whitespace().collect::<String>())
        .ok()?;
    Some(crx::id_of_key(&bytes))
}

/// Give `dir`'s manifest a `key` unless it has one: `key` bytes, else a
/// key made from the local id (`local-…`). Chromium takes the id from it.
fn ensure_key(dir: &Path, key: Option<&[u8]>, local_id: &str) -> Result<(), String> {
    let mut m = read_manifest(dir)?;
    if m.get("key").and_then(Value::as_str).is_some() {
        return Ok(());
    }
    let bytes = match key {
        Some(k) => k.to_vec(),
        None => Sha256::digest(format!("copper-local:{local_id}")).to_vec(),
    };
    m.insert(
        "key".into(),
        Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)),
    );
    let out = serde_json::to_vec_pretty(&Value::Object(m)).map_err(|e| e.to_string())?;
    fs::write(dir.join("manifest.json"), out).map_err(|e| e.to_string())
}

/// An install unpacked and read, waiting on the person's yes.
#[derive(Clone, Debug)]
pub struct Staged {
    pub id: String,
    pub dir: PathBuf,
    pub facts: Facts,
    pub from_store: bool,
    pub source: Option<PathBuf>,
}

fn staging(data: &Path, id: &str) -> PathBuf {
    folder(data).join(format!(".staging-{id}"))
}

/// Fetch, check and unpack store extension `id`. Blocking: run on a thread.
pub fn stage_from_store(data: &Path, id: &str) -> Result<Staged, String> {
    let crx = crx::fetch(id).map_err(|e| e.to_string())?;
    stage_crx(data, id, &crx)
}

/// Check and unpack a CRX the store gave for `id`.
pub fn stage_crx(data: &Path, id: &str, crx: &[u8]) -> Result<Staged, String> {
    let v = crx::verified(crx, id).map_err(|e| e.to_string())?;
    let dir = staging(data, id);
    let _ = fs::remove_dir_all(&dir);
    let unpacked = zip::unpack(&v.zip, &dir).and_then(|()| ensure_key(&dir, Some(&v.key), id));
    let read = unpacked.and_then(|()| facts(&dir));
    match read {
        Ok(facts) => Ok(Staged {
            id: id.to_string(),
            dir,
            facts,
            from_store: true,
            source: None,
        }),
        Err(e) => {
            tracing::warn!("extension {id}: {e}");
            let _ = fs::remove_dir_all(&dir);
            Err(Refused::Unpack.to_string())
        }
    }
}

/// Copy an unpacked extension in from `source` (a developer's own, or one
/// exported from another browser), so moving the original breaks nothing.
pub fn stage_folder(data: &Path, source: &Path) -> Result<Staged, String> {
    if !source.join("manifest.json").is_file() {
        return Err("That folder has no manifest.json".into());
    }
    let id = format!("local-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let dir = staging(data, &id);
    let _ = fs::remove_dir_all(&dir);
    let made = copy_dir(source, &dir)
        .and_then(|()| ensure_key(&dir, None, &id))
        .and_then(|()| facts(&dir));
    match made {
        Ok(facts) => Ok(Staged {
            id,
            dir,
            facts,
            from_store: false,
            source: Some(source.to_path_buf()),
        }),
        Err(e) => {
            tracing::warn!("extension folder {}: {e}", source.display());
            let _ = fs::remove_dir_all(&dir);
            Err("Couldn't copy the extension".into())
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let dest = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), dest).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The person said no: nothing is left behind.
pub fn discard(staged: &Staged) {
    let _ = fs::remove_dir_all(&staged.dir);
}

/// The person said yes: moved into place and put on `list` (replacing one
/// with its id), enabled, for every profile. Saves the list.
pub fn admit(data: &Path, staged: &Staged, list: &mut Vec<Installed>) -> Result<(), String> {
    let target = folder_for(data, &staged.id);
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staged.dir, &target).map_err(|e| e.to_string())?;
    let f = &staged.facts;
    list.retain(|i| i.id != staged.id);
    list.push(Installed {
        id: staged.id.clone(),
        name: if f.name.is_empty() {
            staged.id.clone()
        } else {
            f.name.clone()
        },
        version: if f.version.is_empty() {
            "?".into()
        } else {
            f.version.clone()
        },
        enabled: true,
        from_store: staged.from_store,
        permissions: f.permissions.clone(),
        pinned: None,
        source: staged
            .source
            .as_ref()
            .map(|s| s.to_string_lossy().into_owned()),
        profiles: None,
    });
    save(data, list)
}

/// Take `id` off `list` and delete its folder. Saves the list.
pub fn remove(data: &Path, id: &str, list: &mut Vec<Installed>) -> Result<(), String> {
    list.retain(|i| i.id != id);
    let _ = fs::remove_dir_all(folder_for(data, id));
    save(data, list)
}

/// Turn `id` on or off. Saves the list.
pub fn set_enabled(data: &Path, id: &str, on: bool, list: &mut [Installed]) -> Result<(), String> {
    if let Some(i) = list.iter_mut().find(|i| i.id == id) {
        i.enabled = on;
    }
    save(data, list)
}

/// An extension's page, as its origin serves it.
pub fn page_url(chrome_id: &str, path: &str) -> String {
    format!(
        "chrome-extension://{chrome_id}/{}",
        path.trim_start_matches('/')
    )
}

/// A Chrome Web Store page (where an "Add to Copper" offer belongs).
pub fn is_store_page(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    host == "chromewebstore.google.com"
        || (host == "chrome.google.com" && u.path().starts_with("/webstore"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn the_list_reads_the_macs_json() {
        let mac = r#"[{"id":"cjpalhdlnbpafiamejdnhcphjbkeiagm","name":"uBlock Origin","version":"1.60.0","enabled":true,"fromStore":true,"permissions":["storage","tabs"],"pinned":true},
                      {"id":"local-1a2b3c4d","name":"Mine","version":"0.1","enabled":false,"fromStore":false,"permissions":[],"source":"/Users/c/ext","profiles":["Work"]}]"#;
        let list: Vec<Installed> = serde_json::from_str(mac).unwrap();
        assert_eq!(list[0].pinned, Some(true));
        assert!(list[0].from_store);
        assert_eq!(list[1].source.as_deref(), Some("/Users/c/ext"));
        assert_eq!(list[1].profiles, Some(vec!["Work".to_string()]));
        // Written back the Mac's way: camelCase, nil left out.
        let out = serde_json::to_string(&list[0]).unwrap();
        assert!(out.contains("\"fromStore\":true"));
        assert!(!out.contains("source"));
        assert!(!out.contains("profiles"));

        let d = data();
        save(d.path(), &list).unwrap();
        assert_eq!(load(d.path()), list);
        assert!(d.path().join("Extensions/installed.json").is_file());
    }

    #[test]
    fn a_store_install_is_staged_checked_and_admitted() {
        let d = data();
        let id = crx::tests::ID.trim();
        let staged = stage_crx(d.path(), id, crx::tests::CRX3).unwrap();
        assert!(staged.dir.ends_with(format!("Extensions/.staging-{id}")));
        let f = &staged.facts;
        assert_eq!(f.name, "Copper test"); // __MSG_appName__ from _locales/en
        assert_eq!(f.version, "1.2.3");
        assert_eq!(f.description, "A test.");
        assert_eq!(f.popup.as_deref(), Some("popup.html"));
        assert_eq!(f.options.as_deref(), Some("options.html"));
        assert_eq!(f.icon.as_deref(), Some("i128.png"));
        assert_eq!(f.permissions, vec!["storage", "tabs"]);
        // The store's key went into the manifest: the engine runs it under the store's id.
        assert_eq!(chrome_id(&staged.dir).as_deref(), Some(id));

        let mut list = Vec::new();
        admit(d.path(), &staged, &mut list).unwrap();
        assert!(!staged.dir.exists());
        assert!(folder_for(d.path(), id).join("manifest.json").is_file());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Copper test");
        assert!(list[0].enabled && list[0].from_store);
        assert_eq!(load(d.path()), list);

        set_enabled(d.path(), id, false, &mut list).unwrap();
        assert!(!load(d.path())[0].enabled);
        remove(d.path(), id, &mut list).unwrap();
        assert!(list.is_empty());
        assert!(!folder_for(d.path(), id).exists());
    }

    #[test]
    fn a_crx_under_the_wrong_id_leaves_nothing() {
        let d = data();
        let e = stage_crx(
            d.path(),
            "abcdefghijklmnopabcdefghijklmnop",
            crx::tests::CRX3,
        )
        .unwrap_err();
        assert_eq!(e, "The extension's signature doesn't hold up");
        assert!(!folder(d.path()).exists());
    }

    #[test]
    fn a_folder_is_copied_in_under_a_local_id() {
        let d = data();
        let src = data();
        fs::write(
            src.path().join("manifest.json"),
            r#"{"manifest_version":3,"name":"Dev","version":"0.1","permissions":["https://*.example.com/*","nativeMessaging"]}"#,
        )
        .unwrap();
        fs::create_dir(src.path().join("js")).unwrap();
        fs::write(src.path().join("js/bg.js"), "1").unwrap();
        let staged = stage_folder(d.path(), src.path()).unwrap();
        assert!(staged.id.starts_with("local-") && staged.id.len() == 14);
        assert!(staged.dir.join("js/bg.js").is_file());
        assert_eq!(staged.facts.sites, vec!["https://*.example.com/*"]);
        // A stable Chrome id from the local one; the source is left as it was.
        let cid = chrome_id(&staged.dir).unwrap();
        assert_eq!(cid.len(), 32);
        assert!(
            !fs::read_to_string(src.path().join("manifest.json"))
                .unwrap()
                .contains("key")
        );
        assert_eq!(
            describe(&staged.facts),
            vec![
                "Read and change what's on example.com",
                "Talk to apps on this computer"
            ]
        );
        let mut list = Vec::new();
        admit(d.path(), &staged, &mut list).unwrap();
        assert!(!list[0].from_store);
        assert_eq!(
            list[0].source.as_deref(),
            Some(src.path().to_string_lossy().as_ref())
        );
        assert_eq!(chrome_id(&folder_for(d.path(), &list[0].id)), Some(cid));

        let empty = data();
        assert_eq!(
            stage_folder(d.path(), empty.path()).unwrap_err(),
            "That folder has no manifest.json"
        );
    }

    #[test]
    fn a_manifest_with_its_own_key_keeps_it() {
        let d = data();
        let key = base64::engine::general_purpose::STANDARD.encode(b"some key");
        fs::write(
            d.path().join("manifest.json"),
            format!(r#"{{"name":"K","version":"1","key":"{key}"}}"#),
        )
        .unwrap();
        ensure_key(d.path(), None, "local-x").unwrap();
        assert_eq!(chrome_id(d.path()), Some(crx::id_of_key(b"some key")));
    }

    #[test]
    fn describe_says_every_site_once() {
        let f = Facts {
            sites: vec!["<all_urls>".into()],
            permissions: vec!["cookies".into(), "storage".into()],
            ..Facts::default()
        };
        assert_eq!(
            describe(&f),
            vec![
                "Read and change everything on every website",
                "Read and change cookies"
            ]
        );
        let many = Facts {
            sites: ["a.com", "b.com", "c.com", "d.com", "e.com", "f.com"]
                .iter()
                .map(|h| format!("https://{h}/*"))
                .collect(),
            ..Facts::default()
        };
        assert_eq!(
            describe(&many),
            vec!["Read and change what's on a.com, b.com, c.com, d.com and 2 more"]
        );
        assert!(
            describe(&Facts {
                sites: vec!["*://*/*".into()],
                ..Facts::default()
            })[0]
                .contains("every website")
        );
        assert_eq!(wants_detail(&[]), "It doesn't ask for anything special.");
        assert_eq!(
            wants_detail(&["A".into(), "B".into()]),
            "It will be able to:\n• A\n• B"
        );
    }

    /// The real store (network): `cargo test -p copper-shell-core live_store -- --ignored`.
    #[test]
    #[ignore]
    fn live_store() {
        let d = data();
        // uBlock Origin Lite.
        let s = stage_from_store(d.path(), "ddkjiahejlhfcafbddmgiahcphecmpfh").unwrap();
        assert_eq!(
            chrome_id(&s.dir).as_deref(),
            Some("ddkjiahejlhfcafbddmgiahcphecmpfh")
        );
        assert!(!s.facts.name.is_empty() && !s.facts.name.starts_with("__MSG_"));
        eprintln!("{:?}\n{:?}", s.facts, describe(&s.facts));
    }

    #[test]
    fn internal_filters_and_store_pages_are_told_apart() {
        assert!(is_internal("Copper filter: shield"));
        assert!(!is_internal("uBlock Origin"));
        assert!(is_store_page(
            "https://chromewebstore.google.com/detail/x/cjpalhdlnbpafiamejdnhcphjbkeiagm"
        ));
        assert!(is_store_page("https://chrome.google.com/webstore/detail/x"));
        assert!(!is_store_page("https://chrome.google.com/other"));
        assert!(!is_store_page("not a url"));
        assert_eq!(
            page_url("abc", "/options.html"),
            "chrome-extension://abc/options.html"
        );
    }
}
