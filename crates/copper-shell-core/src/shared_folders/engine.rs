//! The engine on the shell (Mac: `SharedFolders` the class): the bindings
//! in `shared-folders.json`, each share's key in the credential store
//! (service `Copper Shared Folder`, account the chain; a 0600 file in a test
//! world), sharing, joining, stopping, and the cycle a platform timer starts
//! every 20 s ([`Shell::sync_shared_folders`]) and 3 s after an edit
//! ([`Shell::schedule_shared_folders`]). Directory IO runs off the main
//! thread: a sync service may fetch a file on demand while it is read.

use super::crypto::{self, SyncKeys};
use super::sidebar::{self, Sidebar, TabKeys};
use super::{
    Binding, DIRECTORY, Failure, FolderInvite, Health, SCOPE_ID, SERVICE, SharedFoldersFile, find,
    make_directory, name_record, safe_name,
};
use crate::main_loop::MainLoop;
use crate::{Platform, Shell};
use base64::Engine;
use copper_core::TabId;
use copper_core::groups::TabGroup;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where shares are made and looked for by default: iCloud Drive for
/// Windows (`%USERPROFILE%\iCloudDrive`) when it is there; elsewhere none,
/// and the person picks a folder that syncs.
pub fn default_shared_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let dir = PathBuf::from(std::env::var_os("USERPROFILE")?).join("iCloudDrive");
        dir.is_dir().then_some(dir)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// A shared folder as its menu and sheet show it.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedSummary {
    /// The share's id (its chain).
    pub id: String,
    /// The directory.
    pub path: PathBuf,
    /// Shared from here, rather than joined.
    pub owner: bool,
    /// Seconds since 1970.
    pub last_sync: Option<f64>,
    pub health: Health,
    /// Files that wouldn't open.
    pub damaged: usize,
}

#[derive(Default)]
struct State {
    loaded: bool,
    bindings: Vec<Binding>,
    root: Option<String>,
    health: HashMap<String, Health>,
    damaged: HashMap<String, usize>,
    keys: HashMap<String, [u8; 32]>,
    tab_keys: HashMap<String, HashMap<TabId, String>>,
    let_through: HashSet<String>,
    running: bool,
    again: bool,
    waiters: Vec<tokio::sync::oneshot::Sender<()>>,
    due: Option<f64>,
}

thread_local! {
    /// One profile per process, the shell's thread only.
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// A test world keeps keys in 0600 files, never the credential store.
fn testing() -> bool {
    copper_core::platform::world().is_some()
}

/// `<data>/secrets/Copper_Shared_Folder-<chain>.key`, as the Mac names it.
fn secret_file(data: &Path, account: &str) -> PathBuf {
    let safe: String = format!("{SERVICE}-{account}")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    data.join("secrets").join(format!("{safe}.key"))
}

fn write_secret(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    std::io::Write::write_all(&mut open.open(file)?, text.as_bytes())
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

async fn save_key(data: PathBuf, account: String, key: [u8; 32]) -> bool {
    let text = b64().encode(key);
    if testing() {
        return write_secret(&secret_file(&data, &account), &text).is_ok();
    }
    crate::forms::rt::run(async move {
        let store = copper_creds::store::SecretStore::open_tagged(SERVICE).await?;
        store.save(SCOPE_ID, &account, &text, None).await
    })
    .await
    .is_some_and(|r| r.is_ok())
}

async fn load_key(data: PathBuf, account: String) -> Option<[u8; 32]> {
    let text = if testing() {
        std::fs::read_to_string(secret_file(&data, &account)).ok()?
    } else {
        crate::forms::rt::run(async move {
            let store = copper_creds::store::SecretStore::open_tagged(SERVICE)
                .await
                .ok()?;
            store.secret(SCOPE_ID, &account).await.ok().flatten()
        })
        .await
        .flatten()?
    };
    b64().decode(text.trim()).ok()?.try_into().ok()
}

async fn forget_key(data: PathBuf, account: String) {
    if testing() {
        let _ = std::fs::remove_file(secret_file(&data, &account));
        return;
    }
    crate::forms::rt::run(async move {
        if let Ok(store) = copper_creds::store::SecretStore::open_tagged(SERVICE).await {
            let _ = store.forget(SCOPE_ID, &account).await;
        }
    })
    .await;
}

fn note(text: &str) {
    tracing::info!(target: "copper::shared_folders", "{text}");
}

impl<P: Platform> Shell<P> {
    fn shared<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if !s.loaded {
                s.loaded = true;
                if let Ok(l) = self.store().load::<SharedFoldersFile>() {
                    s.bindings = l.value.bindings;
                    s.root = l.value.root;
                }
            }
            f(&mut s)
        })
    }

    fn shared_save(&self) {
        let file = self.shared(|s| SharedFoldersFile {
            bindings: s.bindings.clone(),
            root: s.root.clone(),
        });
        if let Err(e) = self.store().save(&file) {
            tracing::warn!(error = %e, "could not write shared-folders.json");
        }
    }

    fn shared_binding(&self, id: &str) -> Option<Binding> {
        self.shared(|s| s.bindings.iter().find(|b| b.id == id).cloned())
    }

    fn shared_set(&self, b: Binding) {
        self.shared(|s| {
            if let Some(at) = s.bindings.iter_mut().find(|x| x.id == b.id) {
                *at = b;
            }
        });
    }

    fn binding_of(&self, group_id: &str) -> Option<Binding> {
        self.shared(|s| {
            s.bindings
                .iter()
                .find(|b| b.group.eq_ignore_ascii_case(group_id))
                .cloned()
        })
    }

    fn data_dir(&self) -> PathBuf {
        self.store().paths().data.clone()
    }

    async fn shared_key(&self, id: &str) -> Option<[u8; 32]> {
        if let Some(key) = self.shared(|s| s.keys.get(id).copied()) {
            return Some(key);
        }
        let key = load_key(self.data_dir(), id.to_string()).await?;
        self.shared(|s| s.keys.insert(id.to_string(), key));
        Some(key)
    }

    /// Where shares are made and looked for: [`default_shared_root`]; a test
    /// world never touches it — its own folder, or the one it was given.
    pub fn shared_root(&self) -> Option<PathBuf> {
        if testing() {
            let given = self.shared(|s| s.root.clone());
            return Some(given.map_or_else(
                || self.data_dir().join("iCloud Drive (test)"),
                PathBuf::from,
            ));
        }
        default_shared_root()
    }

    /// The share a Saved folder is bound to, and how it is doing.
    pub fn shared_folder_of(&self, group_id: &str) -> Option<SharedSummary> {
        let b = self.binding_of(group_id)?;
        let (health, damaged) = self.shared(|s| {
            (
                s.health.get(&b.id).cloned().unwrap_or_default(),
                s.damaged.get(&b.id).copied().unwrap_or(0),
            )
        });
        Some(SharedSummary {
            id: b.id,
            path: PathBuf::from(b.path),
            owner: b.owner,
            last_sync: b.last_sync,
            health,
            damaged,
        })
    }

    /// The invite to a shared folder (Copy Invite Link, Show Words): its key
    /// (read by the share's first cycle after launch) and its directory's name.
    pub fn invite_of(&self, group_id: &str) -> Option<FolderInvite> {
        let b = self.binding_of(group_id)?;
        let key = self.shared(|s| s.keys.get(&b.id).copied())?;
        let name = Path::new(&b.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        Some(FolderInvite { key, name })
    }

    /// The space a folder's tabs are in, else its own, else the one on screen.
    fn space_of_group(&self, group_id: &str, groups: &[TabGroup]) -> String {
        let b = self.browser();
        b.all_tabs()
            .find(|t| {
                t.group
                    .as_deref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(group_id))
            })
            .map(|t| t.space.clone())
            .or_else(|| {
                groups
                    .iter()
                    .find(|g| g.id.eq_ignore_ascii_case(group_id))
                    .and_then(|g| g.space.clone())
                    .filter(|s| b.space(s).is_some())
            })
            .unwrap_or_else(|| b.current_space_id().to_string())
    }

    fn bind(&self, keys: &SyncKeys, key: [u8; 32], b: Binding) {
        self.shared(|s| {
            s.keys.insert(keys.chain(), key);
            s.health.insert(b.id.clone(), Health::Updating);
            s.bindings.retain(|x| x.id != b.id);
            s.bindings.push(b);
        });
        self.shared_save();
    }

    /// Share Folder…: a new directory under `<root>/Copper Shared` with a new
    /// key, this top-level Saved folder's links written into it. Shared
    /// already: the same invite again.
    pub async fn share_folder(&self, group_id: &str, root: &Path) -> Result<FolderInvite, Failure> {
        if let Some(b) = self.binding_of(group_id)
            && let Some(key) = self.shared_key(&b.id).await
        {
            let name = Path::new(&b.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            return Ok(FolderInvite { key, name });
        }
        let groups = crate::agents::groups::all(self);
        let top = groups
            .iter()
            .find(|g| g.id.eq_ignore_ascii_case(group_id) && !g.name.contains(crate::folders::MARK))
            .cloned()
            .ok_or(Failure::NoFolder)?;
        let key = crypto::random::<32>();
        let keys = SyncKeys::new(&key);
        let (base, name) = (root.join(DIRECTORY), safe_name(sidebar::leaf(&top.name)));
        let (chain, scope) = (keys.chain(), keys.scope(SCOPE_ID));
        let dir = crate::forms::rt::blocking(move || make_directory(&base, &name, &chain, &scope))
            .await
            .ok_or_else(|| Failure::Folder("interrupted".into()))?
            .map_err(|e| Failure::Folder(e.to_string()))?;
        if !save_key(self.data_dir(), keys.chain(), key).await {
            return Err(Failure::Keychain);
        }
        let space = self.space_of_group(&top.id, &groups);
        self.bind(&keys, key, Binding::new(&keys, &top.id, &space, &dir, true));
        note(&format!("Shared “{}” in {}", top.name, dir.display()));
        self.sync_shared_now().await;
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        Ok(FolderInvite { key, name })
    }

    /// Add Shared Folder…: the invite's key, its directory found — `root`
    /// itself when it is the share, else by name and two levels down — and
    /// a new folder in this space's Saved filled from it. Answers the
    /// folder's `groups.json` id.
    pub async fn join_shared_folder(&self, text: &str, root: &Path) -> Result<String, Failure> {
        let invite = FolderInvite::parse(text).map_err(Failure::Invite)?;
        let keys = SyncKeys::new(&invite.key);
        let chain = keys.chain();
        if self.shared_binding(&chain).is_some() {
            return Err(Failure::Already);
        }
        let (root, look, name) = (root.to_path_buf(), chain.clone(), invite.name.clone());
        let found = crate::forms::rt::blocking(move || {
            if root.join(&look).is_dir() {
                Some(root)
            } else {
                find(&look, name.as_deref(), &root)
            }
        })
        .await
        .flatten();
        let dir = found.ok_or_else(|| Failure::NotFound(invite.name.clone()))?;
        if !save_key(self.data_dir(), chain.clone(), invite.key).await {
            return Err(Failure::Keychain);
        }
        // Named for the directory until the folder's own name is read; its
        // base says so, so that name comes in rather than going out.
        let name = invite
            .name
            .clone()
            .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Shared Folder".into());
        let space = self.browser().current_space_id().to_string();
        let mut group = TabGroup::new(name.clone(), None);
        group.space = Some(space.clone());
        let group_id = group.id.clone();
        crate::agents::groups::edit(self, |f| f.groups.push(group));
        let mut b = Binding::new(&keys, &group_id, &space, &dir, false);
        b.base.insert("name".into(), name_record(&name));
        self.bind(&keys, invite.key, b);
        self.refresh_spaces();
        note(&format!("Joined “{name}” in {}", dir.display()));
        self.sync_shared_now().await;
        Ok(group_id)
    }

    fn refresh_spaces(&self) {
        crate::view::ShellView::refresh(self.view(), self, &crate::view::Refresh::spaces());
    }

    /// Stop Syncing Folder: the folder and its tabs stay here, the directory
    /// stays with everyone else; only the binding and the key go.
    pub fn stop_sharing(&self, id: &str) {
        self.stop_with(id, "Stopped syncing");
    }

    fn stop_with(&self, id: &str, why: &str) {
        let Some(b) = self.shared_binding(id) else {
            return;
        };
        self.shared(|s| {
            s.keys.remove(id);
            s.tab_keys.remove(id);
            s.health.remove(id);
            s.damaged.remove(id);
            s.let_through.remove(id);
            s.bindings.retain(|x| x.id != id);
        });
        self.shared_save();
        P::Loop::spawn_local(forget_key(self.data_dir(), id.to_string()));
        let name = Path::new(&b.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        note(&format!("{why}: {}", name.unwrap_or_default()));
    }

    /// The links held by the brake: gone for everyone, as they are here.
    pub fn delete_for_everyone(&self, id: &str) {
        self.shared(|s| s.let_through.insert(id.to_string()));
        self.sync_shared_folders();
    }

    /// The links held by the brake: back here, from the directory.
    pub fn put_back(&self, id: &str) {
        let Some(mut b) = self.shared_binding(id) else {
            return;
        };
        let groups = crate::agents::groups::all(self);
        let Some(top) = groups.iter().find(|g| g.id.eq_ignore_ascii_case(&b.group)) else {
            return;
        };
        let mut tab_keys: TabKeys = self.shared(|s| s.tab_keys.remove(id));
        let (local, _) = sidebar::local(&b, top, &self.browser(), &groups, &mut tab_keys);
        if let Some(keys) = tab_keys {
            self.shared(|s| s.tab_keys.insert(id.to_string(), keys));
        }
        b.base
            .retain(|k, _| !k.starts_with("ln:") || local.contains_key(k));
        self.shared_set(b);
        self.shared_save();
        self.sync_shared_folders();
    }

    /// A cycle in `seconds` (3 after an edit here), unless one is due sooner:
    /// a sidebar that keeps changing never pushes it off for ever.
    pub fn schedule_shared_folders(&self, seconds: f64) {
        let when = copper_core::UnixTime::now().0 + seconds;
        let go = self.shared(|s| {
            if s.bindings.is_empty() || s.due.is_some_and(|d| d <= when) {
                return false;
            }
            s.due = Some(when);
            true
        });
        if !go {
            return;
        }
        let me = self.clone();
        P::Loop::spawn_local(async move {
            P::Loop::sleep(Duration::from_secs_f64(seconds.max(0.0))).await;
            if me
                .shared(|s| (s.due == Some(when)).then(|| s.due = None))
                .is_some()
            {
                me.sync_shared_folders();
            }
        });
    }

    /// The cycle a platform timer starts every 20 s: every share, in the
    /// background; again after the one running, if any.
    pub fn sync_shared_folders(&self) {
        if self.shared(|s| s.bindings.is_empty()) {
            return;
        }
        let me = self.clone();
        P::Loop::spawn_local(async move { me.shared_cycle_all().await });
    }

    /// Sync Now: every share, awaited — after the cycle running.
    pub async fn sync_shared_now(&self) {
        let wait = self.shared(|s| {
            s.running.then(|| {
                s.again = true;
                let (tx, rx) = tokio::sync::oneshot::channel();
                s.waiters.push(tx);
                rx
            })
        });
        match wait {
            Some(rx) => {
                let _ = rx.await;
            }
            None => self.shared_cycle_all().await,
        }
    }

    async fn shared_cycle_all(&self) {
        let start = self.shared(|s| {
            if s.running {
                s.again = true;
                return false;
            }
            s.running = true;
            true
        });
        if !start {
            return;
        }
        loop {
            let ids: Vec<String> = self.shared(|s| {
                s.again = false;
                s.bindings.iter().map(|b| b.id.clone()).collect()
            });
            for id in ids {
                self.shared_cycle(&id).await;
            }
            if !self.shared(|s| s.again) {
                break;
            }
        }
        let done = self.shared(|s| {
            s.running = false;
            std::mem::take(&mut s.waiters)
        });
        for tx in done {
            let _ = tx.send(());
        }
    }

    fn group_exists(&self, id: &str) -> bool {
        crate::agents::groups::all(self)
            .iter()
            .any(|g| g.id.eq_ignore_ascii_case(id))
    }

    /// One share's cycle (`SharedFolders.cycle`): the directory read off the
    /// main thread, merged and applied here, this side's batch written off it.
    async fn shared_cycle(&self, id: &str) {
        let Some(start) = self.shared_binding(id) else {
            return;
        };
        let Some(key) = self.shared_key(id).await else {
            let why = "its key is missing — add it again with the invite".to_string();
            self.shared(|s| s.health.insert(id.to_string(), Health::Failed(why)));
            return;
        };
        let keys = SyncKeys::new(&key);
        if !self.group_exists(&start.group) {
            return self.stop_with(id, "Unbound: the folder left the sidebar");
        }
        self.shared(|s| {
            let h = s.health.entry(id.to_string()).or_default();
            if *h == Health::Missing {
                *h = Health::Updating;
            }
        });
        let (b, k) = (start.clone(), keys.clone());
        let Some(got) = crate::forms::rt::blocking(move || sidebar::read(&b, &k)).await else {
            return;
        };
        let Some(mut b) = self.shared_binding(id) else {
            return;
        };
        let (let_through, mut tab_keys) =
            self.shared(|s| (s.let_through.remove(id), s.tab_keys.remove(id)));
        let before = crate::agents::groups::all(self);
        let mut groups = before.clone();
        let now = super::replica::now_ms();
        let mut step = self.with_browser(|browser| {
            let mut side = Sidebar {
                browser,
                groups: &mut groups,
            };
            sidebar::merge(&mut b, got, &mut side, &mut tab_keys, let_through, now)
        });
        if let Some(keys) = tab_keys {
            self.shared(|s| s.tab_keys.insert(id.to_string(), keys));
        }
        if step.unbound {
            return self.stop_with(id, "Unbound: the folder left the sidebar");
        }
        if groups != before {
            crate::agents::groups::edit(self, |f| f.groups = groups);
            self.refresh_spaces();
        }
        for (tab, url) in &step.go {
            self.navigate(tab, url);
        }
        self.shared(|s| s.damaged.insert(id.to_string(), step.damaged));
        self.shared_set(b.clone());
        if let Some((file, name)) = step.write.clone() {
            // Saved as pending first: written next cycle if not now.
            self.shared_save();
            let (scope, chain, k) = (b.scope_dir(&keys), b.id.clone(), keys.clone());
            let written =
                crate::forms::rt::blocking(move || super::write(&scope, &k, &chain, &file, &name))
                    .await
                    .unwrap_or_else(|| Err("interrupted".into()));
            let Some(mut b) = self.shared_binding(id) else {
                return;
            };
            sidebar::finish(&mut b, &mut step, written);
            self.shared_set(b);
        }
        for text in &step.notes {
            note(text);
        }
        self.shared(|s| s.health.insert(id.to_string(), step.health.clone()));
        // Written only when something moved: a quiet cycle writes nothing.
        if let Some(mut b) = self.shared_binding(id)
            && b != start
        {
            b.last_sync = Some(copper_core::UnixTime::now().0);
            self.shared_set(b);
            self.shared_save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_world_keys_are_named_as_the_mac_names_them() {
        let file = secret_file(Path::new("/d"), "abc234");
        assert_eq!(
            file,
            Path::new("/d")
                .join("secrets")
                .join("Copper_Shared_Folder-abc234.key")
        );
        let dir = tempfile::tempdir().unwrap();
        let file = secret_file(dir.path(), "x");
        write_secret(&file, "aGk=").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "aGk=");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn no_default_root_off_windows() {
        assert_eq!(default_shared_root(), None);
    }
}
