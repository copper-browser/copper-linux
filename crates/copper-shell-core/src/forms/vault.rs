//! Every place a saved sign-in can live, behind one handle the main loop
//! uses: the platform's secret store ([`SecretStore`]: the Secret Service,
//! Credential Manager), Bitwarden (`bw`), 1Password (`op`) and a paired
//! BotPass server ([`BotPass`]: its grants decide what is offered on which
//! origin; secrets are fetched per fill). All of it runs on the lane's Tokio runtime
//! ([`super::rt`]); the main loop reads a [`Snapshot`] and awaits answers.
//!
//! Secrets leave here only as the return value of [`Vault::secret`] /
//! [`Vault::totp`], which the caller puts straight into the page's fill
//! script. Nothing here logs one.

use copper_botpass::{BotPass, BpSnapshot};
use copper_creds::bitwarden::{BwConfig, BwState};
use copper_creds::credential::{
    self, AgentHint, AutofillCard, AutofillIdentity, Credential, CredentialId, Source,
};
use copper_creds::onepassword::{Mode, OnePassword, OpConfig, OpState, Remembered};
use copper_creds::store::{SecretStore, StoreError};
use copper_creds::{Login, bitwarden::Bitwarden};
use copper_import::ImportedLogin;
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::Mutex;

tokio::task_local! {
    /// The profile of the tab a fill, a save or an agent's call is for
    /// (Mac `Profiles.bound`).
    static BOUND: Option<String>;
}

/// Run `f` for a tab in `profile` (`None`: Shared): the keyring it reads
/// and writes is that profile's drawer, then Shared's (Mac
/// copper-browser/Copper#225). Unbound, the page in front's profile is
/// used ([`Vault::set_front_profile`]).
pub async fn in_profile<F: Future>(profile: Option<String>, f: F) -> F::Output {
    BOUND.scope(profile, f).await
}

/// The drawers a window of `profile` sees, its own first (`Credentials.drawers`).
pub fn drawers(profile: Option<&str>) -> Vec<Option<String>> {
    match profile {
        Some(p) => vec![Some(p.to_string()), None],
        None => vec![None],
    }
}

/// The keyring tag a drawer's items carry: Shared's is the store's own
/// (`Copper`), a profile's adds its name (`Copper · Work`), as the Mac's
/// keychain label does.
pub fn drawer_tag(base: &str, drawer: Option<&str>) -> String {
    match drawer {
        Some(p) => format!("{base} · {p}"),
        None => base.to_string(),
    }
}

/// The drawers' logins as one list: the first drawer's copy of an account
/// wins, and the rest keep their order.
pub fn merged(lists: Vec<Vec<Login>>) -> Vec<Login> {
    let mut seen = std::collections::HashSet::new();
    lists
        .into_iter()
        .flatten()
        .filter(|l| seen.insert((l.host.clone(), l.user.clone())))
        .collect()
}

/// Whether the Secret Service answered.
///
/// Copper never opens the keyring at launch: oo7 creates (or asks to unlock)
/// the default collection the moment it connects, and on a session without
/// one (i3, sway, XFCE, a fresh account) that is a "Choose password for new
/// keyring" prompt over a window that has not even loaded a page. Launch only
/// *looks* ([`Vault::probe`], plain D-Bus reads that never prompt); the store is
/// opened by the first fill, save, import or visit to Settings › Passwords.
/// (Credential Manager on Windows never prompts; it reads as `Closed`, there
/// and unlocked, until the first use opens it.)
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Keyring {
    #[default]
    Unknown,
    /// A Secret Service is there (or can be started) and Copper has not
    /// opened it yet. `has_default`: `Some(false)` = no default keyring yet
    /// (the first save asks the desktop to make one), `None` = not known
    /// (not running yet, or a Flatpak, where the portal decides). `locked`:
    /// the default keyring exists and is locked.
    Closed {
        has_default: Option<bool>,
        locked: bool,
    },
    Ready,
    /// No Secret Service (or it never answered): why, in one line.
    Unavailable(String),
    Locked,
}

/// A vault item's custom field an agent asked for by name. Holds its value:
/// it goes into the page and nowhere else.
pub struct FieldHit {
    /// The item's autofill id as shared (`bw:<id>`, `op:<id>`).
    pub id: String,
    pub item: String,
    pub name: String,
    pub value: String,
    /// The item is saved for the page's exact address.
    pub owned: bool,
    pub hint: AgentHint,
}

/// What the UI shows without waiting on anything.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub keyring: Keyring,
    pub bw_state: Option<BwState>,
    /// (logins, identities, cards)
    pub bw_counts: (usize, usize, usize),
    pub bw_stay: bool,
    pub bw_server: Option<String>,
    pub op_state: Option<OpState>,
    pub op_mode: Option<Mode>,
    pub op_account: Option<String>,
    pub op_accounts: Vec<String>,
    pub op_counts: (usize, usize, usize),
    pub op_problem: Option<String>,
    pub op_save_vault: Option<String>,
    pub op_remembered: Remembered,
    pub bp: BpSnapshot,
}

impl Snapshot {
    pub fn bw_unlocked(&self) -> bool {
        matches!(self.bw_state, Some(BwState::Unlocked { .. }))
    }

    pub fn bw_locked(&self) -> bool {
        matches!(self.bw_state, Some(BwState::Locked { .. }))
    }

    pub fn op_unlocked(&self) -> bool {
        self.op_state == Some(OpState::Unlocked)
    }

    pub fn op_locked(&self) -> bool {
        self.op_state == Some(OpState::Locked)
    }

    pub fn bp_locked(&self) -> bool {
        self.bp.locked()
    }

    /// Whether passwords can go to the keyring: open, or there to open on
    /// the first save.
    pub fn keyring_ready(&self) -> bool {
        matches!(self.keyring, Keyring::Ready | Keyring::Closed { .. })
    }
}

/// Why the store is wanted; decides whether opening it may prompt.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Keep something (save, import, forget, Set Up): may create the
    /// default keyring.
    Write,
    /// Fill or answer an agent: opens an existing keyring (an unlock prompt
    /// is fine, the person or agent asked), never creates one.
    Read,
    /// Show a list (Settings): opens only an existing, unlocked keyring.
    View,
}

/// How the platform's secret store is looked at without opening it: never
/// a prompt, any thread, blocking. `start`: a service that is not running
/// may be started (Settings, the first fill); otherwise it is left alone
/// (launch). GTK's reads the session's Secret Service over plain D-Bus;
/// a store that is always open uses [`always_there`].
pub type Look = fn(start: bool) -> Keyring;

/// A store that is there whenever the user is signed in and never prompts
/// to open (Windows' Credential Manager).
pub fn always_there(_start: bool) -> Keyring {
    Keyring::Closed {
        has_default: Some(true),
        locked: false,
    }
}

pub struct Vault {
    pub bw: Mutex<Bitwarden>,
    pub op: Mutex<OnePassword>,
    /// BotPass (`botpass.json` in the data folder; re-read when it changes).
    pub bp: BotPass,
    store: Mutex<Option<Arc<SecretStore>>>,
    /// Each profile's own drawer of the keyring, opened on first use.
    profiles: Mutex<HashMap<String, Arc<SecretStore>>>,
    /// The profile of the page in front (`None`: Shared).
    front: StdMutex<Option<String>>,
    snap: StdMutex<Snapshot>,
    look: Look,
}

const NO_ORIGIN: &str = "BotPass fills only on the page it was asked for";

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl Vault {
    pub fn new(data_dir: &Path, bw_stay: bool, op_stay: bool, look: Look) -> Arc<Vault> {
        let bw = Bitwarden::new(BwConfig::in_data_dir(data_dir), bw_stay);
        let op = OnePassword::new(OpConfig::in_data_dir(data_dir), op_stay);
        Arc::new(Vault {
            bw: Mutex::new(bw),
            op: Mutex::new(op),
            bp: BotPass::new(data_dir),
            store: Mutex::new(None),
            profiles: Mutex::new(HashMap::new()),
            front: StdMutex::new(None),
            snap: StdMutex::new(Snapshot::default()),
            look,
        })
    }

    /// The page in front is in `profile` now: what isn't bound to a tab
    /// ([`in_profile`]) — Settings, an import — is its.
    pub fn set_front_profile(&self, profile: Option<String>) {
        if let Ok(mut f) = self.front.lock() {
            *f = profile;
        }
    }

    /// The profile in play: the bound tab's, else the front's.
    pub fn profile(&self) -> Option<String> {
        BOUND
            .try_with(Clone::clone)
            .unwrap_or_else(|_| self.front.lock().ok().and_then(|f| f.clone()))
    }

    /// The keyring's drawers the profile in play sees, its own first, each
    /// opened as `want` allows (one that can't be is left out).
    async fn drawer_stores(&self, want: Want) -> Result<Vec<Arc<SecretStore>>, StoreError> {
        let shared = self.store_for(want).await?;
        let Some(profile) = self.profile() else {
            return Ok(vec![shared]);
        };
        let mut open = self.profiles.lock().await;
        if let Some(s) = open.get(&profile) {
            return Ok(vec![s.clone(), shared]);
        }
        match SecretStore::open_tagged(&drawer_tag(shared.tag(), Some(&profile))).await {
            Ok(s) => {
                let s = Arc::new(s);
                open.insert(profile, s.clone());
                Ok(vec![s, shared])
            }
            // A save never falls through to Shared: the profile's
            // passwords stay its own.
            Err(e) if want == Want::Write => Err(e),
            Err(e) => {
                tracing::debug!(error = %e, "a profile's passwords are not there yet");
                Ok(vec![shared])
            }
        }
    }

    /// The drawer that keeps `host`/`user`, its own first; else the
    /// profile's own (where a new one goes).
    async fn drawer_with(
        &self,
        want: Want,
        host: &str,
        user: &str,
    ) -> Result<Arc<SecretStore>, StoreError> {
        let stores = self.drawer_stores(want).await?;
        for s in &stores {
            // Its list, not its secret: nothing is read that isn't needed.
            if let Ok(list) = s.logins_for(host).await
                && list.iter().any(|l| l.user == user)
            {
                return Ok(s.clone());
            }
        }
        Ok(stores[0].clone())
    }

    /// Every drawer's logins `list` gives, merged, its own first.
    async fn drawer_logins<F, Fut>(&self, want: Want, list: F) -> Result<Vec<Login>, StoreError>
    where
        F: Fn(Arc<SecretStore>) -> Fut,
        Fut: Future<Output = Result<Vec<Login>, StoreError>>,
    {
        let mut lists = Vec::new();
        for s in self.drawer_stores(want).await? {
            lists.push(list(s).await?);
        }
        Ok(merged(lists))
    }

    /// Look at the secret store without opening it ([`Look`]): no prompt.
    /// Awaited on the main loop; the look runs off it.
    pub async fn probe(&self, start: bool) -> Keyring {
        let look = self.look;
        super::rt::blocking(move || look(start))
            .await
            .unwrap_or_else(|| Keyring::Unavailable("the keyring check stopped".into()))
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set_keyring(&self, k: Keyring) {
        if let Ok(mut s) = self.snap.lock() {
            s.keyring = k;
        }
    }

    /// What [`Vault::probe`] saw, unless the store is already open.
    pub fn note_probe(&self, k: Keyring) {
        if let Ok(mut s) = self.snap.lock()
            && s.keyring != Keyring::Ready
        {
            s.keyring = k;
        }
    }

    /// Whether the store is open (nothing more will prompt to open it).
    pub fn keyring_open(&self) -> bool {
        self.snapshot().keyring == Keyring::Ready
    }

    /// The Secret Service for keeping something: connected once, creating
    /// the default keyring if there is none (the desktop asks for its
    /// password then). A failure is retried next time.
    pub async fn store(&self) -> Result<Arc<SecretStore>, StoreError> {
        self.store_for(Want::Write).await
    }

    async fn store_for(&self, want: Want) -> Result<Arc<SecretStore>, StoreError> {
        let mut slot = self.store.lock().await;
        if let Some(s) = slot.as_ref() {
            return Ok(s.clone());
        }
        let mut before = self.snapshot().keyring;
        // Not looked at closely yet (the service was not running at
        // launch): look now, starting it, before anything may prompt.
        if want != Want::Write
            && before
                == (Keyring::Closed {
                    has_default: None,
                    locked: false,
                })
            && !std::path::Path::new("/.flatpak-info").exists()
        {
            let look = self.look;
            before = tokio::task::spawn_blocking(move || look(true))
                .await
                .unwrap_or(before);
            self.set_keyring(before.clone());
        }
        if want != Want::Write {
            let not_now = |why: &str| Err(StoreError::Unavailable(why.to_string()));
            match &before {
                Keyring::Unknown => return not_now("the keyring has not been looked at yet"),
                Keyring::Unavailable(why) => return not_now(why),
                Keyring::Closed {
                    has_default: Some(false),
                    ..
                } => return not_now("there is no default keyring yet"),
                Keyring::Closed { locked: true, .. } | Keyring::Locked if want == Want::View => {
                    return Err(StoreError::Locked);
                }
                _ => {}
            }
        }
        match SecretStore::open().await {
            Ok(s) => {
                let s = Arc::new(s);
                *slot = Some(s.clone());
                self.set_keyring(Keyring::Ready);
                Ok(s)
            }
            Err(e) => {
                // A dismissed "create a keyring" prompt leaves things as
                // they were, not "no keyring".
                let missing = matches!(
                    before,
                    Keyring::Closed {
                        has_default: Some(false),
                        ..
                    }
                );
                self.set_keyring(match &e {
                    StoreError::Locked => Keyring::Locked,
                    _ if missing => before,
                    other => Keyring::Unavailable(other.to_string()),
                });
                Err(e)
            }
        }
    }

    /// First look: whatever last launch left of the vaults. The keyring is
    /// only looked at ([`Vault::probe`], on the main loop), never opened here.
    pub async fn start(&self, remembered: Remembered) {
        self.bw.lock().await.start().await;
        self.op.lock().await.start(remembered).await;
        self.bp.refresh().await;
        self.refresh().await;
    }

    /// Re-read the vaults' state into the snapshot.
    pub async fn refresh(&self) {
        let (bw_state, bw_counts, bw_stay, bw_server) = {
            let bw = self.bw.lock().await;
            let (l, i, c, _) = bw.counts();
            (
                bw.state().clone(),
                (l, i, c),
                bw.stay_unlocked(),
                bw.cli_server().map(str::to_string),
            )
        };
        let (op_state, op_mode, op_account, op_accounts, op_counts, op_problem, save, rem) = {
            let op = self.op.lock().await;
            let items = op.items();
            let logins = items.iter().filter(|i| i.is_login()).count();
            (
                op.state.clone(),
                op.mode(),
                op.account().map(|a| {
                    if a.email.is_empty() {
                        a.host()
                    } else {
                        format!("{} · {}", a.email, a.host())
                    }
                }),
                op.accounts()
                    .iter()
                    .map(|a| format!("{} · {}", a.email, a.host()))
                    .collect(),
                (logins, op.identities().len(), op.cards().len()),
                op.problem().map(|p| p.message.clone()),
                op.save_vault().map(|v| v.name.clone()),
                op.remembered(),
            )
        };
        if let Ok(mut s) = self.snap.lock() {
            s.bw_state = Some(bw_state);
            s.bw_counts = bw_counts;
            s.bw_stay = bw_stay;
            s.bw_server = bw_server;
            s.op_state = Some(op_state);
            s.op_mode = op_mode;
            s.op_account = op_account;
            s.op_accounts = op_accounts;
            s.op_counts = op_counts;
            s.op_problem = op_problem;
            s.op_save_vault = save;
            s.op_remembered = rem;
            s.bp = self.bp.snapshot();
        }
    }

    // MARK: reading

    /// Every source's accounts for `host`, merged (a vault's copy wins).
    /// `origin` is the page's `scheme://host[:port]`
    /// ([`copper_botpass::page_origin`]): BotPass answers per origin, so
    /// without one it offers nothing.
    pub async fn candidates(&self, host: &str, origin: Option<&str>) -> Vec<Credential> {
        let botpass = async {
            match origin {
                Some(o) => match self.bp.credentials_for(o).await {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::debug!(error = %e, "BotPass offered nothing");
                        Vec::new()
                    }
                },
                None => Vec::new(),
            }
        };
        let others = async {
            let keyring = self
                .drawer_logins(Want::Read, |s| async move { s.logins_matching(host).await })
                .await
                .map(|v| v.iter().map(Login::credential).collect())
                .unwrap_or_default();
            let bw = self.bw.lock().await.credentials_for(host);
            let op = self.op.lock().await.credentials_for(host);
            (keyring, bw, op)
        };
        let (bp, (keyring, bw, mut op)) = tokio::join!(botpass, others);
        self.note_bp();
        op.extend(bp);
        credential::combine(keyring, bw, op)
    }

    /// Keep BotPass's last state in the snapshot.
    fn note_bp(&self) {
        let bp = self.bp.snapshot();
        if let Ok(mut s) = self.snap.lock() {
            s.bp = bp;
        }
    }

    /// Every account in every source (agent access lists in Settings).
    pub async fn all_credentials(&self) -> Vec<Credential> {
        let keyring = self
            .drawer_logins(Want::View, |s| async move { s.all().await })
            .await
            .map(|v| v.iter().map(Login::credential).collect())
            .unwrap_or_default();
        let bw = self.bw.lock().await.credentials();
        let op = self.op.lock().await.credentials();
        // BotPass lists per origin only (its grants are per site), and
        // shares with agents by its own grants: nothing to list here.
        credential::combine(keyring, bw, op)
    }

    /// The Secret Service's own list (Settings): the profile in play's
    /// drawer and Shared's.
    pub async fn logins(&self) -> Result<Vec<Login>, String> {
        self.drawer_logins(Want::View, |s| async move { s.all().await })
            .await
            .map_err(|e| e.to_string())
    }

    /// One account's password.
    pub async fn secret(&self, id: &CredentialId) -> Result<String, String> {
        self.secret_at(id, None).await
    }

    /// One account's password, for the page at `origin` (BotPass fills only
    /// for the origin it is asked about, checked again by its grants).
    pub async fn secret_at(
        &self,
        id: &CredentialId,
        origin: Option<&str>,
    ) -> Result<String, String> {
        match id {
            CredentialId::BotPass(i) => {
                let origin = origin.ok_or(NO_ORIGIN)?;
                let r = self.bp.password(i, origin).await.map_err(|e| e.to_string());
                self.note_bp();
                r
            }
            CredentialId::Keychain { host, user } => {
                for s in self
                    .drawer_stores(Want::Read)
                    .await
                    .map_err(|e| e.to_string())?
                {
                    if let Some(secret) = s.secret(host, user).await.map_err(|e| e.to_string())? {
                        return Ok(secret);
                    }
                }
                Err("That password is no longer in the keyring".to_string())
            }
            CredentialId::Bitwarden(i) => self
                .bw
                .lock()
                .await
                .password(i)
                .await
                .map_err(|e| e.to_string()),
            CredentialId::OnePassword(i) => self
                .op
                .lock()
                .await
                .password(i)
                .await
                .map_err(|e| e.to_string()),
        }
    }

    /// One account's current one-time code.
    pub async fn totp(&self, id: &CredentialId) -> Result<String, String> {
        self.totp_at(id, None).await
    }

    /// One account's current one-time code, for the page at `origin`.
    pub async fn totp_at(&self, id: &CredentialId, origin: Option<&str>) -> Result<String, String> {
        match id {
            CredentialId::Keychain { .. } => Err("no one-time code for this account".into()),
            CredentialId::BotPass(i) => {
                let origin = origin.ok_or(NO_ORIGIN)?;
                let r = self.bp.totp(i, origin).await.map_err(|e| e.to_string());
                self.note_bp();
                r
            }
            CredentialId::Bitwarden(i) => self
                .bw
                .lock()
                .await
                .totp(i)
                .await
                .map_err(|e| e.to_string()),
            CredentialId::OnePassword(i) => self
                .op
                .lock()
                .await
                .totp(i)
                .await
                .map_err(|e| e.to_string()),
        }
    }

    /// It was just used: lists put it first.
    pub async fn touch(&self, c: &Credential) {
        if let CredentialId::Keychain { host, user } = &c.id
            && let Ok(s) = self.drawer_with(Want::Read, host, user).await
        {
            let _ = s.touch(host, user, now()).await;
        }
    }

    /// A card's, identity's or login's agent hint (its Agents folder or
    /// vault, `copper-agent` tag or deny field) by its autofill id (`op:<id>`
    /// or a bare Bitwarden id); none when no open vault has it.
    pub async fn agent_hint(&self, id: &str) -> AgentHint {
        match id.strip_prefix("op:") {
            Some(raw) => self.op.lock().await.agent_hint(raw),
            None => self.bw.lock().await.agent_hint(id),
        }
        .unwrap_or_default()
    }

    pub async fn cards(&self) -> Vec<AutofillCard> {
        let mut v = self.bw.lock().await.cards().to_vec();
        let op = self.op.lock().await;
        if op.is_unlocked() {
            v.extend(op.cards());
        }
        v
    }

    pub async fn identities(&self) -> Vec<AutofillIdentity> {
        let mut v = self.bw.lock().await.identities().to_vec();
        let op = self.op.lock().await;
        if op.is_unlocked() {
            v.extend(op.identities());
        }
        v
    }

    /// Custom fields of the vault items for `host` whose name matches
    /// `label`, each saying whether its login is saved for `origin` exactly.
    pub async fn fields(&self, host: &str, label: &str, origin: &str) -> Vec<FieldHit> {
        let norm = |s: &str| -> String {
            s.to_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | ':' | '*'))
                .collect()
        };
        let wanted = norm(label);
        if wanted.chars().count() < 3 {
            return Vec::new();
        }
        let fits = |name: &str| {
            let c = norm(name);
            c.chars().count() >= 3 && (c == wanted || c.contains(&wanted) || wanted.contains(&c))
        };
        let mut out = Vec::new();
        {
            let bw = self.bw.lock().await;
            for item in bw.items_matching(host) {
                for f in &item.fields {
                    if !f.name.is_empty() && fits(&f.name) {
                        let value = bw.field_value(&item.id, &f.name).unwrap_or_default();
                        out.push(FieldHit {
                            id: format!("bw:{}", item.id),
                            item: item.name.clone(),
                            name: f.name.clone(),
                            value,
                            // Bitwarden's "never" on an address holds here too.
                            owned: item.uris.iter().any(|u| {
                                u.match_ != Some(5) && copper_creds::origin::saved(&u.uri, origin)
                            }),
                            hint: bw.agent_hint(&item.id).unwrap_or_default(),
                        });
                    }
                }
            }
        }
        {
            let op = self.op.lock().await;
            for item in op.items_matching(host) {
                for f in &item.fields {
                    if !f.name.is_empty() && fits(&f.name) {
                        let value = op
                            .field_value(&item.id, &f.name)
                            .unwrap_or_else(|| f.value.clone());
                        out.push(FieldHit {
                            id: format!("op:{}", item.id),
                            item: item.title.clone(),
                            name: f.name.clone(),
                            value,
                            owned: item
                                .urls
                                .iter()
                                .any(|u| copper_creds::origin::saved(u, origin)),
                            hint: op.agent_hint(&item.id).unwrap_or_default(),
                        });
                    }
                }
            }
        }
        out
    }

    // MARK: saving

    /// The users already kept for `host` where a save would go.
    pub async fn known_users(&self, target: Source, host: &str) -> Vec<String> {
        match target {
            Source::Keychain => self
                .drawer_logins(Want::Read, |s| async move { s.logins_for(host).await })
                .await
                .map(|v| v.into_iter().map(|l| l.user).collect())
                .unwrap_or_default(),
            Source::Bitwarden => self
                .bw
                .lock()
                .await
                .items_matching(host)
                .iter()
                .map(|i| i.username.clone())
                .collect(),
            Source::OnePassword => self
                .op
                .lock()
                .await
                .items_matching(host)
                .iter()
                .map(|i| i.username.clone())
                .collect(),
            // Copper never saves into BotPass.
            Source::BotPass => Vec::new(),
        }
    }

    /// The kept password for one account in `target` (`Err` = unreadable,
    /// the shape [`copper_creds::offer::after_compare`] takes).
    #[allow(clippy::result_unit_err)]
    pub async fn kept(&self, target: Source, host: &str, user: &str) -> Result<Option<String>, ()> {
        match target {
            Source::Keychain => {
                for s in self.drawer_stores(Want::Read).await.map_err(|_| ())? {
                    if let Some(kept) = s.secret(host, user).await.map_err(|_| ())? {
                        return Ok(Some(kept));
                    }
                }
                Ok(None)
            }
            Source::Bitwarden => {
                let id = self
                    .bw
                    .lock()
                    .await
                    .items_matching(host)
                    .iter()
                    .find(|i| i.username == user)
                    .map(|i| i.id.clone());
                match id {
                    Some(id) => self
                        .bw
                        .lock()
                        .await
                        .password(&id)
                        .await
                        .map(Some)
                        .map_err(|_| ()),
                    None => Ok(None),
                }
            }
            Source::OnePassword => {
                let id = self
                    .op
                    .lock()
                    .await
                    .items_matching(host)
                    .iter()
                    .find(|i| i.username == user)
                    .map(|i| i.id.clone());
                match id {
                    Some(id) => self
                        .op
                        .lock()
                        .await
                        .password(&id)
                        .await
                        .map(Some)
                        .map_err(|_| ()),
                    None => Ok(None),
                }
            }
            Source::BotPass => Ok(None),
        }
    }

    /// Keep a sign-in where `target` says; the same account is updated.
    /// `origin`: the page's (`location.origin`) it was saved from, so an
    /// agent fills it there and nowhere else ([`copper_creds::origin`]).
    pub async fn save(
        &self,
        target: Source,
        host: &str,
        user: &str,
        password: &str,
        origin: Option<&str>,
    ) -> Result<(), String> {
        match target {
            Source::Keychain => {
                // Into the drawer that has it, else the profile's own.
                let s = self
                    .drawer_with(Want::Write, host, user)
                    .await
                    .map_err(|e| e.to_string())?;
                s.save_from(host, user, password, Some(now()), origin)
                    .await
                    .map_err(|e| e.to_string())
            }
            Source::Bitwarden => {
                let mut bw = self.bw.lock().await;
                let id = bw
                    .items_matching(host)
                    .iter()
                    .find(|i| i.username == user)
                    .map(|i| i.id.clone());
                let r = match id {
                    Some(id) => bw.update(&id, password).await,
                    None => bw.create(host, user, password, origin).await.map(|_| ()),
                };
                drop(bw);
                self.refresh().await;
                r.map_err(|e| e.to_string())
            }
            Source::OnePassword => {
                let mut op = self.op.lock().await;
                let id = op
                    .items_matching(host)
                    .iter()
                    .find(|i| i.username == user)
                    .map(|i| i.id.clone());
                let r = match id {
                    Some(id) => op.update(&id, password).await,
                    None => op.create(host, user, password, origin).await.map(|_| ()),
                };
                drop(op);
                self.refresh().await;
                r.map_err(|e| e.to_string())
            }
            Source::BotPass => Err(
                "BotPass doesn't take passwords from Copper — add them in BotPass (bp item create)"
                    .into(),
            ),
        }
    }

    /// Imported passwords, kept as they were last used.
    pub async fn save_imported(&self, logins: Vec<ImportedLogin>) -> Result<usize, String> {
        let s = self
            .drawer_stores(Want::Write)
            .await
            .map_err(|e| e.to_string())?
            .remove(0);
        let mut n = 0;
        for l in logins {
            let saved = s.save_from(&l.host, &l.user, &l.password, l.used, l.origin.as_deref());
            if saved.await.is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    pub async fn forget(&self, host: &str, user: &str) -> Result<(), String> {
        let s = self
            .drawer_with(Want::Write, host, user)
            .await
            .map_err(|e| e.to_string())?;
        s.forget(host, user).await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(host: &str, user: &str, used: f64) -> Login {
        Login {
            host: host.into(),
            user: user.into(),
            used: Some(used),
            origin: None,
        }
    }

    /// Mac `ProfilesTests.drawers`: a profile reads its own drawer then
    /// Shared's; Shared only its own; its copy of an account wins.
    #[test]
    fn a_profile_sees_its_drawer_then_shared() {
        assert_eq!(drawers(None), vec![None]);
        assert_eq!(drawers(Some("Work")), vec![Some("Work".to_string()), None]);
        assert_eq!(drawer_tag("Copper", None), "Copper");
        assert_eq!(drawer_tag("Copper", Some("Work")), "Copper · Work");
        assert_eq!(
            drawer_tag("Copper (test)", Some("Work")),
            "Copper (test) · Work"
        );
        let own = vec![login("a.test", "me", 2.0)];
        let shared = vec![login("a.test", "me", 1.0), login("b.test", "you", 3.0)];
        let both = merged(vec![own, shared]);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].used, Some(2.0), "the profile's own copy");
        assert_eq!(both[1].host, "b.test");
    }

    #[test]
    fn the_bound_profile_wins_over_the_front() {
        let dir = std::env::temp_dir().join(format!("copper-vault-{}", std::process::id()));
        let v = Vault::new(&dir, false, false, always_there);
        assert_eq!(v.profile(), None);
        v.set_front_profile(Some("Home".into()));
        assert_eq!(v.profile().as_deref(), Some("Home"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let bound = rt.block_on(in_profile(Some("Work".into()), async { v.profile() }));
        assert_eq!(bound.as_deref(), Some("Work"));
        let shared = rt.block_on(in_profile(None, async { v.profile() }));
        assert_eq!(shared, None, "a tab in Shared is bound to Shared");
    }
}
