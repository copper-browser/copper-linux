//! Shared folders (Mac: `Fork/SharedFolders.swift`, docs/shared-folders.md):
//! a Saved folder shared with other people through a directory that some
//! service syncs — iCloud Drive, OneDrive, Dropbox, any folder —
//! two ways and live. `<root>/Copper Shared/<name>` holds no readable links:
//! each share has its own 256-bit key, and its files are iCloud sync's sealed
//! files ([`crypto`]): random names, ChaCha20-Poly1305, every file bound to
//! its path. The service carries the directory to the other person; the
//! invite — a `copper://folder/join` link, or the key as 24 words — opens it.
//!
//! Each side only ever adds files, a log of its changes, and every record
//! (`name`, `ln:<id>` per link) is last-writer-wins by hybrid clock
//! ([`replica`]). A cycle reads what is new, merges three ways against the
//! base ([`plan`]), applies the other side's changes to the sidebar and writes
//! this side's as one sealed log ([`sidebar`], [`engine`]). The files, the
//! records and the invite are the Mac's, byte for byte, so a Mac and this
//! computer can share one folder.

pub mod crypto;
pub mod engine;
pub mod phrase;
pub mod replica;
pub mod sidebar;

use crypto::SyncKeys;
use replica::{SyncClock, SyncFile, SyncOp, SyncReplica};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub use engine::{SharedSummary, default_shared_root};

/// The scope every share's files live in (`SharedFolders.scopeID`).
pub const SCOPE_ID: &str = "folder";
/// Where shares are made under the root.
pub const DIRECTORY: &str = "Copper Shared";
/// The key's service in the credential store; its account is the chain.
pub const SERVICE: &str = "Copper Shared Folder";
/// How often a platform's timer runs a cycle (Mac: every 20 s).
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(20);

/// What a shared folder holds, per link (`SharedLink`): its address and name
/// as shared, its subfolder (`Reading`, `Reading › Deep`; "" at the top) and
/// its place when it was added. Fields in sorted order, as they are encoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedLink {
    pub f: String,
    pub i: f64,
    pub t: String,
    pub u: String,
}

impl SharedLink {
    pub fn new(u: &str, t: &str, f: &str, i: f64) -> SharedLink {
        SharedLink {
            f: f.into(),
            i,
            t: t.into(),
            u: u.into(),
        }
    }
}

/// The `name` record's value: `{"n": <name>}`.
pub fn name_record(name: &str) -> String {
    replica::encode(&BTreeMap::from([("n", name)]))
}

// MARK: - the invite

/// Why an invite was refused (`FolderInvite.Problem`), in the Mac's words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InviteProblem {
    #[error(
        "That isn't a Copper shared folder invite. Paste the whole copper://folder/join link, or the 24 words."
    )]
    NotInvite,
    #[error("{0}")]
    Phrase(phrase::Problem),
}

/// An invite: the share's key, and the directory's name to look for first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInvite {
    pub key: [u8; 32],
    pub name: Option<String>,
}

impl FolderInvite {
    /// `copper://folder/join?k=<base64url key>&n=<name>`.
    pub fn link(&self) -> String {
        let mut out = format!("copper://folder/join?k={}", encode_key(&self.key));
        if let Some(name) = &self.name {
            out.push_str("&n=");
            out.push_str(&percent_encode(name));
        }
        out
    }

    /// The key as its 24 words.
    pub fn words(&self) -> Vec<String> {
        phrase::words_for(&self.key)
    }

    /// A link (anywhere in the text) or the 24 words.
    pub fn parse(text: &str) -> Result<FolderInvite, InviteProblem> {
        let trimmed = text.trim();
        // ASCII lowercasing keeps every byte offset.
        if let Some(at) = trimmed.to_ascii_lowercase().find("copper://folder/") {
            let link = trimmed[at..]
                .split(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>'))
                .next()
                .unwrap_or("");
            return Self::from_link(link).ok_or(InviteProblem::NotInvite);
        }
        match phrase::entropy(trimmed) {
            Ok(key) => Ok(FolderInvite { key, name: None }),
            Err(phrase::Problem::Count(n)) if n < 12 => Err(InviteProblem::NotInvite),
            Err(p) => Err(InviteProblem::Phrase(p)),
        }
    }

    /// `copper://folder/join?k=<key>&n=<name>`, or none.
    pub fn from_link(link: &str) -> Option<FolderInvite> {
        let (scheme, rest) = link.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("copper") {
            return None;
        }
        let rest = rest.split('#').next().unwrap_or("");
        let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, path) = place.find('/').map_or((place, ""), |i| place.split_at(i));
        if !host.eq_ignore_ascii_case("folder") || path != "/join" {
            return None;
        }
        let items: Vec<(String, Option<String>)> = query
            .split('&')
            .filter(|i| !i.is_empty())
            .map(|i| match i.split_once('=') {
                Some((n, v)) => (percent_decode(n), Some(percent_decode(v))),
                None => (percent_decode(i), None),
            })
            .collect();
        let value = |name: &str| {
            items
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, v)| v.clone())
        };
        let key: [u8; 32] = decode_key(&value("k")?)?.try_into().ok()?;
        let name = value("n")
            .map(|n| n.trim_matches([' ', '\t']).to_string())
            .filter(|n| !n.is_empty());
        Some(FolderInvite { key, name })
    }
}

/// base64url, no padding (`FolderInvite.encode`).
pub fn encode_key(key: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key)
}

/// base64url or base64, padded or not (`FolderInvite.decode`).
pub fn decode_key(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    LENIENT
        .decode(text.replace('+', "-").replace('/', "_"))
        .ok()
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `%XX` decoded; `+` stays `+`, as `URLComponents` reads a query.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).and_then(|b| hex(*b)),
                bytes.get(i + 2).and_then(|b| hex(*b)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// MARK: - the plan

/// One record to set here (none: deleted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    pub value: Option<String>,
}

/// One cycle's three-way merge (`SharedPlan.Result`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// What changed here, to go out (unstamped).
    pub ops: Vec<SyncOp>,
    /// What changed only there, to come in: `name` first.
    pub apply: Vec<Change>,
    /// What both sides will say after.
    pub base: BTreeMap<String, String>,
    /// Links that left this side all at once, held back by the brake.
    pub held: Vec<String>,
}

/// More than three links gone here in one go, and more than half the
/// folder: a lost session or a flattened sidebar, not a person tidying.
pub fn brake(deleted: usize, total: usize) -> bool {
    deleted > 3 && deleted * 2 > total
}

/// `SharedPlan.plan`: `local` is the folder here as records, `base` what both
/// sides last agreed, `remote` the directory's.
pub fn plan(
    local: &BTreeMap<String, String>,
    base: &BTreeMap<String, String>,
    remote: &BTreeMap<String, String>,
    let_through: bool,
) -> Plan {
    let mut out = Plan {
        base: remote.clone(),
        ..Default::default()
    };
    let keys: BTreeSet<&String> = local
        .keys()
        .chain(base.keys())
        .chain(remote.keys())
        .collect();
    let gone: BTreeSet<&String> = keys
        .iter()
        .copied()
        .filter(|k| {
            k.starts_with("ln:")
                && !local.contains_key(*k)
                && base.contains_key(*k)
                && remote.contains_key(*k)
        })
        .collect();
    let links = base.keys().filter(|k| k.starts_with("ln:")).count();
    let holding = !let_through && brake(gone.len(), links);
    for key in keys {
        let (here, was, there) = (local.get(key), base.get(key), remote.get(key));
        // A folder's name is never deleted: none there yet is files still on their way.
        if key == "name"
            && there.is_none()
            && let Some(was) = was
        {
            out.base.insert(key.clone(), was.clone());
            continue;
        }
        if here != was {
            if holding && gone.contains(key) {
                out.held.push(key.clone());
                if let Some(was) = was {
                    out.base.insert(key.clone(), was.clone());
                }
                continue;
            }
            if here != there {
                out.ops.push(SyncOp {
                    k: key.clone(),
                    h: String::new(),
                    v: here.cloned(),
                });
            }
            match here {
                Some(v) => out.base.insert(key.clone(), v.clone()),
                None => out.base.remove(key),
            };
        } else if there != was {
            out.apply.push(Change {
                key: key.clone(),
                value: there.cloned(),
            });
        }
    }
    // The name first: links filed into subfolders follow the folder's name.
    out.apply.sort_by_key(|c| c.key != "name");
    out
}

// MARK: - the binding

/// One share on this computer (`SharedFolders.Binding`), the Mac's field names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// The share's chain folder name: the same everywhere it is joined.
    pub id: String,
    /// The folder in the sidebar here (`groups.json` id).
    pub group: String,
    pub space: String,
    /// The directory.
    pub path: String,
    pub owner: bool,
    pub device: String,
    #[serde(default)]
    pub seq: i64,
    pub clock: SyncClock,
    #[serde(default)]
    pub replica: SyncReplica,
    #[serde(default)]
    pub base: BTreeMap<String, String>,
    /// Files read, by name.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<SyncFile>,
    #[serde(
        rename = "pendingName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub pending_name: Option<String>,
    /// Seconds since 1970.
    #[serde(rename = "lastSync", default, skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<f64>,
    pub added: f64,
}

impl Binding {
    /// A new share's binding, with a fresh device id.
    pub fn new(keys: &SyncKeys, group: &str, space: &str, path: &Path, owner: bool) -> Binding {
        let device = crypto::fresh_device();
        Binding {
            id: keys.chain(),
            group: group.into(),
            space: space.into(),
            path: path.to_string_lossy().into_owned(),
            owner,
            clock: SyncClock::new(&device),
            device,
            seq: 0,
            replica: SyncReplica::default(),
            base: BTreeMap::new(),
            files: Vec::new(),
            pending: None,
            pending_name: None,
            last_sync: None,
            added: copper_core::UnixTime::now().0,
        }
    }

    /// The directory's scope folder, where the sealed files are.
    pub fn scope_dir(&self, keys: &SyncKeys) -> PathBuf {
        Path::new(&self.path)
            .join(&self.id)
            .join(keys.scope(SCOPE_ID))
    }
}

/// `shared-folders.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SharedFoldersFile {
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// A test world's root (`bench shared root`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

impl copper_core::store::FileModel for SharedFoldersFile {
    const FILE: copper_core::DataFile = copper_core::DataFile::SharedFolders;
}

/// How a share is doing (`SharedFolders.Health`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Health {
    #[default]
    Updating,
    Updated,
    Waiting(usize),
    Missing,
    Failed(String),
    Held(usize),
}

impl Health {
    /// The Mac's words, "Mac" said as "computer".
    pub fn text(&self) -> String {
        match self {
            Health::Updating => "Updating…".into(),
            Health::Updated => "Up to date".into(),
            Health::Waiting(n) => format!(
                "Waiting for {n} file{} from iCloud",
                if *n == 1 { "" } else { "s" }
            ),
            Health::Missing => "The shared folder is missing from iCloud Drive".into(),
            Health::Failed(why) => format!("Not syncing: {why}"),
            Health::Held(n) => format!("{n} links left this computer at once — held"),
        }
    }

    pub fn is_held(&self) -> bool {
        matches!(self, Health::Held(_))
    }

    /// Shown red.
    pub fn bad(&self) -> bool {
        matches!(self, Health::Missing | Health::Failed(_) | Health::Held(_))
    }
}

/// Why sharing or joining failed (`SharedFolders.Failure`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("iCloud Drive isn't on this computer. Choose another folder that syncs.")]
    NoDrive,
    #[error("Copper couldn't keep the folder's key in the credential store.")]
    Keychain,
    #[error("This shared folder is already in your sidebar.")]
    Already,
    #[error(
        "Copper couldn't find {} in iCloud Drive. Accept the iCloud invitation first and give it a moment to download, or choose the folder.",
        .0.as_ref().map_or("the shared folder".to_string(), |n| format!("“{n}”"))
    )]
    NotFound(Option<String>),
    #[error("Copper couldn't use that folder: {0}")]
    Folder(String),
    #[error("{0}")]
    Invite(InviteProblem),
    /// Not a top-level Saved folder here.
    #[error("Only a folder in Saved can be shared.")]
    NoFolder,
}

// MARK: - the directory

/// A directory name from a folder's: no `/` or `:` (nor what else Windows
/// refuses), no leading dot, at most 100 characters.
pub fn safe_name(name: &str) -> String {
    let clean = name.replace(['/', ':', '\\', '<', '>', '"', '|', '?', '*'], "-");
    let clean = clean.trim().trim_start_matches('.');
    let clean: String = clean.chars().take(100).collect();
    if clean.is_empty() {
        "Shared Folder".into()
    } else {
        clean
    }
}

/// `<base>/<name>`, or `<name> 2`… when taken, with the share's own folders
/// inside it.
pub fn make_directory(
    base: &Path,
    name: &str,
    chain: &str,
    scope: &str,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(base)?;
    for n in 1..=200 {
        let dir = base.join(if n == 1 {
            name.to_string()
        } else {
            format!("{name} {n}")
        });
        if dir.exists() {
            continue;
        }
        std::fs::create_dir(&dir)?;
        std::fs::create_dir_all(dir.join(chain).join(scope))?;
        return Ok(dir);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "every name is taken",
    ))
}

/// The directory holding this share: by the invite's name first, then two
/// levels of the root — where a folder someone shared with you appears, and
/// where Copper makes them.
pub fn find(chain: &str, name: Option<&str>, root: &Path) -> Option<PathBuf> {
    let holds = |dir: &Path| dir.join(chain).is_dir();
    if let Some(name) = name {
        for dir in [root.join(name), root.join(DIRECTORY).join(name)] {
            if holds(&dir) {
                return Some(dir);
            }
        }
    }
    let children = |dir: &Path| -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        out.sort();
        out
    };
    let mut budget = 4000;
    for top in children(root) {
        if holds(&top) {
            return Some(top);
        }
        for inner in children(&top) {
            budget -= 1;
            if budget < 0 {
                return None;
            }
            if holds(&inner) {
                return Some(inner);
            }
        }
    }
    None
}

/// What one look at the directory found (`FolderSync.Pulled`).
#[derive(Debug, Default)]
pub struct Pulled {
    pub files: Vec<(String, SyncFile)>,
    pub listed: BTreeSet<String>,
    pub waiting: Vec<String>,
    pub damaged: Vec<String>,
    pub offline: Option<String>,
}

/// Every file in `scope` not read yet, opened (`FolderSync.pull`,
/// `SyncVault.list`). Slow when a sync service fetches files on demand:
/// never on the main thread.
pub fn pull(scope: &Path, keys: &SyncKeys, chain: &str, known: &BTreeSet<String>) -> Pulled {
    let mut out = Pulled::default();
    let entries = match std::fs::read_dir(scope) {
        Ok(e) => e,
        Err(e) => {
            out.offline = Some(e.to_string());
            return out;
        }
    };
    let scope_name = scope
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix = format!(".{}", crypto::SUFFIX);
    let mut ready = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // A Mac's iCloud stub: ".<name>.cps.icloud".
        if let Some(real) = name
            .strip_prefix('.')
            .and_then(|n| n.strip_suffix(".icloud"))
            .filter(|n| n.ends_with(&suffix))
        {
            out.waiting.push(real.to_string());
            continue;
        }
        if name.ends_with(&suffix) && !name.starts_with('.') {
            ready.push((name, entry.path()));
        }
    }
    out.listed = ready
        .iter()
        .map(|(n, _)| n.clone())
        .chain(out.waiting.iter().cloned())
        .collect();
    out.waiting.retain(|n| !known.contains(n));
    ready.sort();
    for (name, path) in ready {
        if known.contains(&name) {
            continue;
        }
        let file = std::fs::read(&path)
            .ok()
            .and_then(|sealed| keys.open(&sealed, chain, &scope_name, &name).ok())
            .and_then(|json| serde_json::from_slice::<SyncFile>(&json).ok());
        match file {
            Some(f) => out.files.push((name, f)),
            None => out.damaged.push(name),
        }
    }
    out
}

/// Sealed and written whole under its final name, or not at all
/// (`SharedFolders.write`, `SyncVault.write`).
pub fn write(
    scope: &Path,
    keys: &SyncKeys,
    chain: &str,
    file: &SyncFile,
    name: &str,
) -> Result<(), String> {
    let json = serde_json::to_vec(file).map_err(|e| e.to_string())?;
    let scope_name = scope
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sealed = keys.seal(&json, chain, &scope_name, name);
    std::fs::create_dir_all(scope).map_err(|e| e.to_string())?;
    // Hidden while it is written: a reader skips dot-files.
    let staged = scope.join(format!(".{name}.tmp"));
    std::fs::write(&staged, &sealed).map_err(|e| e.to_string())?;
    std::fs::rename(&staged, scope.join(name)).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(u: &str, f: &str, i: f64) -> String {
        replica::encode(&SharedLink::new(u, u, f, i))
    }

    fn s(u: &str) -> String {
        shared(u, "", 1.0)
    }

    fn map(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    fn keys_of(ops: &[SyncOp]) -> BTreeSet<&str> {
        ops.iter().map(|o| o.k.as_str()).collect()
    }

    /// `inviteLinkAndWordsRoundTrip`.
    #[test]
    fn invite_link_and_words_round_trip() {
        let key = crypto::random::<32>();
        let invite = FolderInvite {
            key,
            name: Some("Reading List".into()),
        };
        assert!(invite.link().starts_with("copper://folder/join?k="));
        assert!(invite.link().ends_with("&n=Reading%20List"));
        let back =
            FolderInvite::parse(&format!("Join my folder: {} — see you", invite.link())).unwrap();
        assert!(back.key == key && back.name.as_deref() == Some("Reading List"));
        let spoken = FolderInvite::parse(&invite.words().join(" ")).unwrap();
        assert!(spoken.key == key && spoken.name.is_none());
    }

    /// The link's exact form (`FolderInvite.link`): key bytes 0…31.
    #[test]
    fn invite_link_golden() {
        let invite = FolderInvite {
            key: std::array::from_fn(|i| i as u8),
            name: Some("Trip".into()),
        };
        assert_eq!(
            invite.link(),
            "copper://folder/join?k=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8&n=Trip"
        );
        // A Mac link with `+` in the name keeps it (URLComponents reads no `+` as space).
        let mac = FolderInvite::parse(
            "<COPPER://Folder/join?k=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8&n=%20A+B%20>",
        )
        .unwrap();
        assert_eq!(mac.name.as_deref(), Some("A+B"));
    }

    /// `badInvitesAreRefused`.
    #[test]
    fn bad_invites_are_refused() {
        assert_eq!(
            FolderInvite::parse("hello there"),
            Err(InviteProblem::NotInvite)
        );
        assert_eq!(
            FolderInvite::parse("copper://folder/join?k=short"),
            Err(InviteProblem::NotInvite)
        );
        let mut words = FolderInvite {
            key: crypto::random::<32>(),
            name: None,
        }
        .words();
        // The last word's low 8 bits are the checksum: flip one and only the checksum is wrong.
        let last = phrase::words()
            .iter()
            .position(|w| *w == words[23])
            .unwrap();
        words[23] = phrase::words()[last ^ 1].to_string();
        assert_eq!(
            FolderInvite::parse(&words.join(" ")),
            Err(InviteProblem::Phrase(phrase::Problem::Checksum))
        );
    }

    /// `threeWayMerge`.
    #[test]
    fn three_way_merge() {
        let name = name_record("Reading");
        let base = map(&[
            ("name", name.clone()),
            ("ln:a", s("https://a")),
            ("ln:b", s("https://b")),
        ]);
        // Here: b deleted, c added. There: a moved into a subfolder, d added.
        let local = map(&[
            ("name", name.clone()),
            ("ln:a", s("https://a")),
            ("ln:c", s("https://c")),
        ]);
        let remote = map(&[
            ("name", name),
            ("ln:a", shared("https://a", "Deep", 1.0)),
            ("ln:b", s("https://b")),
            ("ln:d", s("https://d")),
        ]);
        let p = plan(&local, &base, &remote, false);
        assert_eq!(keys_of(&p.ops), BTreeSet::from(["ln:b", "ln:c"]));
        assert!(p.ops.iter().find(|o| o.k == "ln:b").unwrap().v.is_none());
        let applied: BTreeSet<&str> = p.apply.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(applied, BTreeSet::from(["ln:a", "ln:d"]));
        assert!(!p.base.contains_key("ln:b") && p.base.contains_key("ln:c"));
        assert_eq!(p.base["ln:a"], shared("https://a", "Deep", 1.0));
        assert!(p.held.is_empty());
    }

    /// `bothChangedThisSideWinsAndNothingComesBackAgain`.
    #[test]
    fn both_changed_this_side_wins_and_nothing_comes_back_again() {
        let base = map(&[("ln:a", s("https://a"))]);
        let mine = map(&[("ln:a", shared("https://a", "Mine", 1.0))]);
        let p = plan(
            &mine,
            &base,
            &map(&[("ln:a", shared("https://a", "Theirs", 1.0))]),
            false,
        );
        assert!(keys_of(&p.ops) == BTreeSet::from(["ln:a"]) && p.apply.is_empty());
        let next = plan(&mine, &p.base, &mine, false);
        assert!(next.ops.is_empty() && next.apply.is_empty());
    }

    /// `theNameNeverReadsAsDeletedWhileFilesAreOnTheirWay`.
    #[test]
    fn the_name_never_reads_as_deleted_while_files_are_on_their_way() {
        let name = name_record("Reading 2");
        let here = map(&[("name", name.clone())]);
        let p = plan(&here, &here, &BTreeMap::new(), false);
        assert!(p.ops.is_empty() && p.apply.is_empty() && p.base["name"] == name);
    }

    /// `aFlattenedFolderIsHeldNotDeletedForEveryone`.
    #[test]
    fn a_flattened_folder_is_held_not_deleted_for_everyone() {
        let base: BTreeMap<String, String> = (0..6)
            .map(|n| (format!("ln:{n}"), s(&format!("https://{n}"))))
            .collect();
        let local = map(&[("ln:0", s("https://0"))]);
        let p = plan(&local, &base, &base, false);
        assert!(p.ops.is_empty() && p.held.len() == 5 && p.base == base);
        let through = plan(&local, &base, &base, true);
        assert!(through.ops.len() == 5 && through.ops.iter().all(|o| o.v.is_none()));
        // Three at once is a person tidying.
        let tidy: BTreeMap<String, String> = base
            .iter()
            .filter(|(k, _)| !["ln:1", "ln:2", "ln:3"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let p = plan(&tidy, &base, &base, false);
        assert!(p.ops.len() == 3 && p.held.is_empty());
    }

    /// `twoMacsConverge`: each side plans against its own base, writes its
    /// ops as a log, and both replicas end with the same folder.
    #[test]
    fn two_sides_converge() {
        let live = |r: &SyncReplica| r.live(|k| k == "name" || k.starts_with("ln:"));
        let mut replicas = [SyncReplica::default(), SyncReplica::default()];
        let mut clocks = [SyncClock::new("A"), SyncClock::new("B")];
        let mut seqs = [0i64, 0];
        let mut now = 1_000;
        let mut send = |ops: &[SyncOp], who: usize, replicas: &mut [SyncReplica; 2]| {
            if ops.is_empty() {
                return;
            }
            seqs[who] += 1;
            now += 1;
            let stamped = ops
                .iter()
                .map(|o| SyncOp {
                    k: o.k.clone(),
                    h: clocks[who].tick(now),
                    v: o.v.clone(),
                })
                .collect();
            let file = SyncFile::log(["A", "B"][who], seqs[who], stamped, 0.0);
            for r in replicas.iter_mut() {
                r.ingest_log(&file);
            }
        };
        let name = name_record("Trip");
        let mut local_a = map(&[
            ("name", name.clone()),
            ("ln:1", s("https://one")),
            ("ln:2", s("https://two")),
        ]);
        let plan_a = plan(&local_a, &BTreeMap::new(), &live(&replicas[0]), false);
        send(&plan_a.ops, 0, &mut replicas);
        let base_a = plan_a.base;
        let plan_b = plan(
            &map(&[("name", name.clone())]),
            &map(&[("name", name)]),
            &live(&replicas[1]),
            false,
        );
        let applied: BTreeSet<&str> = plan_b.apply.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(applied, BTreeSet::from(["ln:1", "ln:2"]));
        let mut local_b = live(&replicas[1]);
        let base_b = plan_b.base;
        local_a.remove("ln:2");
        local_b.insert("ln:3".into(), shared("https://three", "", 3.0));
        let plan_a = plan(&local_a, &base_a, &live(&replicas[0]), false);
        let plan_b = plan(&local_b, &base_b, &live(&replicas[1]), false);
        send(&plan_a.ops, 0, &mut replicas);
        send(&plan_b.ops, 1, &mut replicas);
        let next_a = plan(&local_a, &plan_a.base, &live(&replicas[0]), false);
        let next_b = plan(&local_b, &plan_b.base, &live(&replicas[1]), false);
        for c in next_a.apply {
            match c.value {
                Some(v) => local_a.insert(c.key, v),
                None => local_a.remove(&c.key),
            };
        }
        for c in next_b.apply {
            match c.value {
                Some(v) => local_b.insert(c.key, v),
                None => local_b.remove(&c.key),
            };
        }
        assert_eq!(local_a, local_b);
        let keys: BTreeSet<&str> = local_a.keys().map(String::as_str).collect();
        assert_eq!(keys, BTreeSet::from(["name", "ln:1", "ln:3"]));
        assert_eq!(live(&replicas[0]), live(&replicas[1]));
    }

    /// `theDirectoryIsFoundByItsChain`.
    #[test]
    fn the_directory_is_found_by_its_chain() {
        let root = tempfile::tempdir().unwrap();
        let keys = SyncKeys::new(&crypto::random::<32>());
        let base = root.path().join(DIRECTORY);
        let made = make_directory(&base, "Trip", &keys.chain(), &keys.scope(SCOPE_ID)).unwrap();
        assert_eq!(made.file_name().unwrap(), "Trip");
        let second = make_directory(&base, "Trip", "OTHER", "S").unwrap();
        assert_eq!(second.file_name().unwrap(), "Trip 2");
        assert_eq!(
            find(&keys.chain(), Some("Trip"), root.path()),
            Some(made.clone())
        );
        assert_eq!(find(&keys.chain(), None, root.path()), Some(made));
        assert_eq!(find("NOPE", Some("Trip"), root.path()), None);
        assert_eq!(safe_name("../a/b:c"), "-a-b-c");
        assert_eq!(safe_name("  "), "Shared Folder");
    }

    /// A file written here opens with the Mac's rules: bound to
    /// `<chain>/<scope>/<name>`, read back by [`pull`] once.
    #[test]
    fn written_files_pull_once() {
        let dir = tempfile::tempdir().unwrap();
        let keys = SyncKeys::new(&crypto::random::<32>());
        let scope = dir.path().join(keys.chain()).join(keys.scope(SCOPE_ID));
        let file = SyncFile::log("dev", 1, vec![], 5.0);
        let name = crypto::fresh_name();
        write(&scope, &keys, &keys.chain(), &file, &name).unwrap();
        std::fs::write(scope.join("junk.cps"), b"CPS1 not really").unwrap();
        let pulled = pull(&scope, &keys, &keys.chain(), &BTreeSet::new());
        assert_eq!(pulled.files, vec![(name.clone(), file)]);
        assert_eq!(pulled.damaged, vec!["junk.cps".to_string()]);
        let again = pull(
            &scope,
            &keys,
            &keys.chain(),
            &BTreeSet::from([name, "junk.cps".into()]),
        );
        assert!(again.files.is_empty() && again.damaged.is_empty() && again.listed.len() == 2);
    }
}
