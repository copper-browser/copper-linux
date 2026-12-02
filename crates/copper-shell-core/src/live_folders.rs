//! Live folders (Mac: `Fork/LiveFolders.swift`, docs/live-folders.md): a
//! sidebar folder that fills itself. The one source so far is GitHub — your
//! open pull requests and the ones waiting for your review — read with a
//! token you give it (pasted, or GitHub CLI's), kept in the platform's
//! secret store and sent only to api.github.com. Every [`EVERY`], on
//! Refresh, and when the token changes. A pull request opens as a tab (or
//! goes to the tab it is already open in); one that is new or changed since
//! you last opened it is unread.
//!
//! The model and [`GitHubPulls`] are pure; the requests run on the cloud's
//! runtime and the secret store on the passwords', never on the UI thread.
//! `live-folders.json` is the Mac's, key for key.

use crate::main_loop::MainLoop;
use crate::shell::OpenTab;
use crate::view::{Refresh, ShellView};
use crate::{Platform, Shell};
use base64::Engine as _;
use copper_core::store::{DataFile, FileModel};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// How often the platform's timer calls [`Shell::refresh_live_folders`].
pub const EVERY: Duration = Duration::from_secs(300);
/// The secret store's service for the token (`LiveFolders.service`).
pub const SERVICE: &str = "Copper GitHub Token";
/// The secret store's account for the token.
pub const ACCOUNT: &str = "live-folders";
/// A folder's problem while there is no token (`LiveFolders.noToken`).
pub const NO_TOKEN: &str = "Add a GitHub token to fill this folder.";

/// One pull request in a folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveItem {
    pub url: String,
    pub title: String,
    /// `owner/name`.
    pub repo: String,
    pub number: i64,
    pub author: String,
    /// GitHub's `updated_at`: what "changed since you looked" is read against.
    pub updated: String,
    #[serde(default)]
    pub draft: bool,
    /// Your review is asked for.
    #[serde(default)]
    pub review: bool,
    /// You opened it.
    #[serde(default)]
    pub mine: bool,
}

/// What a folder lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    #[default]
    Both,
    Reviews,
    Mine,
}

impl Show {
    pub const ALL: [Show; 3] = [Show::Both, Show::Reviews, Show::Mine];

    /// The menu's words.
    pub fn title(self) -> &'static str {
        match self {
            Show::Both => "Review Requests and Yours",
            Show::Reviews => "Review Requests",
            Show::Mine => "Your Pull Requests",
        }
    }
}

/// One live folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveFolder {
    /// Uppercase UUID.
    #[serde(default = "copper_core::ids::new_uuid")]
    pub id: String,
    #[serde(default = "github")]
    pub name: String,
    /// The space whose column shows it.
    pub space: String,
    #[serde(default)]
    pub show: Show,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub items: Vec<LiveItem>,
    /// Per pull request, the `updated` it had when you last opened it.
    #[serde(default)]
    pub seen: BTreeMap<String, String>,
    /// When it last filled (Unix seconds), `None` before the first time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed: Option<f64>,
    /// Why the last refresh didn't fill it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn github() -> String {
    "GitHub".into()
}

impl LiveFolder {
    /// A fresh folder in `space`.
    pub fn new(space: &str, show: Show) -> Self {
        LiveFolder {
            id: copper_core::ids::new_uuid(),
            name: github(),
            space: space.to_string(),
            show,
            collapsed: false,
            items: Vec::new(),
            seen: BTreeMap::new(),
            refreshed: None,
            problem: None,
            extra: Map::new(),
        }
    }

    /// New or changed since you last opened it.
    pub fn unread(&self, item: &LiveItem) -> bool {
        self.seen.get(&item.url) != Some(&item.updated)
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|i| self.unread(i)).count()
    }
}

/// The whole of `live-folders.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LiveFoldersFile {
    #[serde(default)]
    pub folders: Vec<LiveFolder>,
    /// A test world's stand-in for api.github.com.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// Whose token it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FileModel for LiveFoldersFile {
    const FILE: DataFile = DataFile::LiveFolders;
}

/// Why GitHub didn't answer with a list (`GitHubPulls.Failure`).
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// 401: the token was refused.
    Token,
    /// The request limit, and when it lifts (Unix seconds) if GitHub said.
    Limited(Option<f64>),
    Refused(String),
    Offline(String),
}

impl Failure {
    /// The folder's note.
    pub fn text(&self) -> String {
        match self {
            Failure::Token => "GitHub didn't take the token. Add a new one.".into(),
            // shortcut: the Mac says "tries again at <time>"; the core has no
            // local clock here, add one when a platform passes a Calendar.
            Failure::Limited(_) => {
                "GitHub's request limit is reached. Copper tries again later.".into()
            }
            Failure::Refused(why) => format!("GitHub said: {why}"),
            Failure::Offline(why) => format!("Couldn't reach GitHub: {why}"),
        }
    }
}

fn unreadable() -> Failure {
    Failure::Refused("an answer Copper couldn't read".into())
}

#[derive(Deserialize)]
struct Answer {
    items: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    html_url: String,
    title: String,
    number: i64,
    updated_at: String,
    draft: Option<bool>,
    user: Option<User>,
    repository_url: Option<String>,
}

#[derive(Deserialize)]
struct User {
    login: String,
}

/// GitHub's REST search, and what it answers, read. Pure but for the
/// requests.
pub struct GitHubPulls;

impl GitHubPulls {
    pub const DEFAULT_API: &'static str = "https://api.github.com";
    pub const REVIEWS_QUERY: &'static str = "is:pr is:open archived:false review-requested:@me";
    pub const MINE_QUERY: &'static str = "is:pr is:open archived:false author:@me";
    /// A classic token with `repo` reads private repositories' pull requests too.
    pub const TOKEN_PAGE: &'static str =
        "https://github.com/settings/tokens/new?description=Copper%20live%20folder&scopes=repo";
    pub const PER_PAGE: u32 = 50;
    pub const SORT: &'static str = "updated";

    /// One page of search hits as items.
    pub fn parse(
        data: &[u8],
        review: bool,
        mine: bool,
    ) -> Result<Vec<LiveItem>, serde_json::Error> {
        let answer: Answer = serde_json::from_slice(data)?;
        Ok(answer
            .items
            .into_iter()
            .map(|hit| LiveItem {
                repo: Self::repo(hit.repository_url.as_deref(), &hit.html_url),
                url: hit.html_url,
                title: hit.title,
                number: hit.number,
                author: hit.user.map(|u| u.login).unwrap_or_default(),
                updated: hit.updated_at,
                draft: hit.draft.unwrap_or(false),
                review,
                mine,
            })
            .collect())
    }

    /// `…/repos/owner/name` → `owner/name`, else out of the page's own address.
    pub fn repo(api: Option<&str>, html: &str) -> String {
        let parts = |s: &str| -> Vec<String> {
            url::Url::parse(s)
                .ok()
                .and_then(|u| {
                    u.path_segments()
                        .map(|p| p.filter(|s| !s.is_empty()).map(str::to_owned).collect())
                })
                .unwrap_or_default()
        };
        if let Some(api) = api {
            let parts = parts(api);
            if let Some(at) = parts.iter().position(|p| p == "repos")
                && parts.len() >= at + 3
            {
                return format!("{}/{}", parts[at + 1], parts[at + 2]);
            }
        }
        let parts = parts(html);
        if parts.len() >= 2 {
            format!("{}/{}", parts[0], parts[1])
        } else {
            String::new()
        }
    }

    /// Both lists as one, a pull request once: review requests first, then
    /// yours, newest first in each.
    pub fn merge(reviews: &[LiveItem], mine: &[LiveItem]) -> Vec<LiveItem> {
        let mut by: BTreeMap<&str, LiveItem> = BTreeMap::new();
        for item in reviews.iter().chain(mine) {
            match by.get_mut(item.url.as_str()) {
                Some(have) => {
                    have.review |= item.review;
                    have.mine |= item.mine;
                }
                None => {
                    by.insert(&item.url, item.clone());
                }
            }
        }
        let mut out: Vec<LiveItem> = by.into_values().collect();
        out.sort_by(|a, b| {
            b.review
                .cmp(&a.review)
                .then_with(|| b.updated.cmp(&a.updated))
                .then_with(|| a.url.cmp(&b.url))
        });
        out
    }

    /// A tab at `address` is showing the pull request at `item`: the same
    /// page, or one of its own (its files, its commits).
    pub fn shows(address: &str, item: &str) -> bool {
        match address.strip_prefix(item) {
            None => false,
            Some(rest) => rest.chars().next().is_none_or(|c| "/?#".contains(c)),
        }
    }

    /// A folder with a fresh list. Its first fill is quiet — what is there
    /// already isn't news — and a pull request that left and came back is.
    pub fn fill(folder: &LiveFolder, items: Vec<LiveItem>, now: f64) -> LiveFolder {
        let mut out = folder.clone();
        out.seen
            .retain(|url, _| items.iter().any(|i| i.url == *url));
        if folder.refreshed.is_none() {
            for item in &items {
                out.seen.insert(item.url.clone(), item.updated.clone());
            }
        }
        out.items = items;
        out.refreshed = Some(now);
        out.problem = None;
        out
    }

    /// What an answer other than 200 means. `remaining`, `reset` and
    /// `retry_after` are the `x-ratelimit-remaining`, `x-ratelimit-reset`
    /// and `retry-after` headers.
    pub fn failure(
        code: u16,
        remaining: Option<&str>,
        reset: Option<&str>,
        retry_after: Option<&str>,
        message: &str,
        now: f64,
    ) -> Failure {
        if code == 401 {
            return Failure::Token;
        }
        if code == 429
            || (code == 403
                && (remaining == Some("0") || message.to_lowercase().contains("rate limit")))
        {
            let number = |s: Option<&str>| s.and_then(|s| s.trim().parse::<f64>().ok());
            let after = number(retry_after).map(|s| now + s);
            return Failure::Limited(after.or(number(reset)));
        }
        Failure::Refused(message.to_string())
    }

    fn client() -> Result<reqwest::Client, Failure> {
        // No cookie jar, no cache: a token's answers stay in memory.
        reqwest::Client::builder()
            .user_agent("Copper")
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| Failure::Offline(e.to_string()))
    }

    fn endpoint(api: &str, path: &str, query: &[(&str, &str)]) -> Result<url::Url, Failure> {
        let base = format!("{}/{path}", api.trim_end_matches('/'));
        url::Url::parse_with_params(&base, query)
            .map_err(|_| Failure::Offline(format!("{api} is not an address")))
    }

    async fn fetch(
        client: &reqwest::Client,
        url: url::Url,
        token: &str,
    ) -> Result<Vec<u8>, Failure> {
        let answer = client
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| Failure::Offline(e.to_string()))?;
        let code = answer.status().as_u16();
        let header = |name: &str| {
            answer
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let (remaining, reset, after) = (
            header("x-ratelimit-remaining"),
            header("x-ratelimit-reset"),
            header("retry-after"),
        );
        let body = answer
            .bytes()
            .await
            .map_err(|e| Failure::Offline(e.to_string()))?;
        if code == 200 {
            return Ok(body.to_vec());
        }
        let message = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v.get("message")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("status {code}"));
        Err(Self::failure(
            code,
            remaining.as_deref(),
            reset.as_deref(),
            after.as_deref(),
            &message,
            copper_core::date::now_unix(),
        ))
    }

    async fn search(
        client: &reqwest::Client,
        api: &str,
        token: &str,
        query: &str,
        review: bool,
        mine: bool,
    ) -> Result<Vec<LiveItem>, Failure> {
        let per_page = Self::PER_PAGE.to_string();
        let url = Self::endpoint(
            api,
            "search/issues",
            &[
                ("q", query),
                ("sort", Self::SORT),
                ("order", "desc"),
                ("per_page", &per_page),
            ],
        )?;
        let body = Self::fetch(client, url, token).await?;
        Self::parse(&body, review, mine).map_err(|_| unreadable())
    }

    /// Whose token it is: the login, or why not.
    async fn login(api: &str, token: &str) -> Result<String, Failure> {
        let client = Self::client()?;
        let body = Self::fetch(&client, Self::endpoint(api, "user", &[])?, token).await?;
        serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v.get("login")?.as_str().map(str::to_owned))
            .ok_or_else(unreadable)
    }
}

thread_local! {
    /// The token, once read: `None` before the first read.
    static TOKEN: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
    static REFRESHING: Cell<bool> = const { Cell::new(false) };
    /// After a rate-limit answer: no automatic refresh before then.
    static PAUSED: Cell<Option<f64>> = const { Cell::new(None) };
}

/// The secret store's item for the token.
const ATTRS: [(&str, &str); 2] = [("service", SERVICE), ("account", ACCOUNT)];

/// A test world (`COPPER_WORLD`): the token in a file, the API overridable.
fn testing() -> bool {
    copper_core::platform::world().is_some()
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl<P: Platform> Shell<P> {
    /// Every live folder, in every space.
    pub fn live_folders(&self) -> Vec<LiveFolder> {
        self.live_file().folders
    }

    /// The live folders `space`'s column shows.
    pub fn live_folders_in(&self, space: &str) -> Vec<LiveFolder> {
        let mut all = self.live_folders();
        all.retain(|f| same(&f.space, space));
        all
    }

    /// The account the token belongs to.
    pub fn github_login(&self) -> Option<String> {
        self.live_file().login
    }

    /// A refresh is under way (the header's spinner).
    pub fn live_refreshing(&self) -> bool {
        REFRESHING.with(Cell::get)
    }

    /// A token is kept. `false` until the first refresh or connect has read it.
    pub fn live_has_token(&self) -> bool {
        TOKEN.with(|t| matches!(*t.borrow(), Some(Some(_))))
    }

    /// New Live Folder: GitHub Pull Requests, filled right away.
    pub fn add_live_folder(&self, space: &str, show: Show) -> LiveFolder {
        let mut folder = LiveFolder::new(space, show);
        if !self.live_has_token() {
            folder.problem = Some(NO_TOKEN.into());
        }
        let added = folder.clone();
        self.live_change(|file| {
            file.folders.push(folder);
            Some(())
        });
        tracing::info!("live folders: added a GitHub folder");
        self.live_refresh_soon();
        added
    }

    pub fn remove_live_folder(&self, id: &str) {
        self.live_change(|file| {
            let before = file.folders.len();
            file.folders.retain(|f| !same(&f.id, id));
            (file.folders.len() != before).then_some(())
        });
    }

    /// Open it or shut it.
    pub fn toggle_live_folder(&self, id: &str) {
        self.live_change(|file| {
            let f = folder_mut(file, id)?;
            f.collapsed = !f.collapsed;
            Some(())
        });
    }

    /// A blank name is refused.
    pub fn rename_live_folder(&self, id: &str, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        self.live_change(|file| {
            folder_mut(file, id)?.name = clean.to_string();
            Some(())
        });
    }

    /// What it lists. The next fill is a first one again, so the pull
    /// requests it starts showing don't all light up.
    pub fn set_live_show(&self, id: &str, show: Show) {
        let changed = self.live_change(|file| {
            let f = folder_mut(file, id).filter(|f| f.show != show)?;
            f.show = show;
            f.refreshed = None;
            Some(())
        });
        if changed.is_some() {
            self.live_refresh_soon();
        }
    }

    /// Opened: no longer unread.
    pub fn mark_live_read(&self, id: &str, url: &str) {
        self.live_change(|file| {
            let f = folder_mut(file, id)?;
            let updated = f.items.iter().find(|i| i.url == url)?.updated.clone();
            (f.seen.get(url) != Some(&updated)).then_some(())?;
            f.seen.insert(url.to_string(), updated);
            Some(())
        });
    }

    pub fn mark_all_live_read(&self, id: &str) {
        self.live_change(|file| {
            let f = folder_mut(file, id)?;
            for item in &f.items {
                f.seen.insert(item.url.clone(), item.updated.clone());
            }
            Some(())
        });
    }

    /// The tab it is already open in, else a new one; marks it read.
    pub fn open_live_item(&self, id: &str, url: &str, background: bool) {
        self.mark_live_read(id, url);
        let open = self
            .browser()
            .all_tabs()
            .find(|t| GitHubPulls::shows(&t.url, url))
            .map(|t| t.id.clone());
        match open {
            Some(tab) => {
                if !background {
                    self.select(&tab);
                }
            }
            None => {
                self.open(
                    url,
                    OpenTab {
                        foreground: !background,
                        ..Default::default()
                    },
                );
            }
        }
    }

    /// Fill every folder: one request per list, whatever their number. Not
    /// automatic ones (`manual == false`) while GitHub has asked Copper to wait.
    pub async fn refresh_live_folders(&self, manual: bool) {
        let file = self.live_file();
        if file.folders.is_empty() || REFRESHING.with(Cell::get) {
            return;
        }
        let now = copper_core::date::now_unix();
        if !manual && PAUSED.with(Cell::get).is_some_and(|until| now < until) {
            return;
        }
        REFRESHING.with(|r| r.set(true));
        self.live_redraw();
        let got = self.live_fetch(&file).await;
        REFRESHING.with(|r| r.set(false));
        // Read again: edits made while GitHub answered stay.
        let mut file = self.live_file();
        match got {
            None => {
                for f in &mut file.folders {
                    f.problem = Some(NO_TOKEN.into());
                }
            }
            Some(Err(failure)) => {
                if let Failure::Limited(until) = failure {
                    let until = until.unwrap_or(now + 600.0);
                    PAUSED.with(|p| p.set(Some(until)));
                }
                let text = failure.text();
                tracing::info!("live folders: {text}");
                for f in &mut file.folders {
                    f.problem = Some(text.clone());
                }
            }
            Some(Ok((reviews, mine))) => {
                PAUSED.with(|p| p.set(None));
                let now = copper_core::date::now_unix();
                for f in &mut file.folders {
                    let r: &[LiveItem] = if f.show == Show::Mine { &[] } else { &reviews };
                    let m: &[LiveItem] = if f.show == Show::Reviews { &[] } else { &mine };
                    *f = GitHubPulls::fill(f, GitHubPulls::merge(r, m), now);
                }
                tracing::info!(
                    reviews = reviews.len(),
                    mine = mine.len(),
                    "live folders: refreshed"
                );
            }
        }
        self.live_save(&file);
    }

    /// Check `token` with GitHub (`GET /user`), keep it and its login, and
    /// refresh. The login, or why not.
    pub async fn connect_github(&self, token: &str) -> Result<String, Failure> {
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err(Failure::Token);
        }
        let api = self.live_api(&self.live_file());
        let asked = token.clone();
        let who = crate::cloud::spawn(async move { GitHubPulls::login(&api, &asked).await })
            .await
            .unwrap_or_else(|e| Err(Failure::Offline(e.to_string())))?;
        if !self.keep_token(&token).await {
            return Err(Failure::Refused(
                "Copper couldn't keep the token in the keychain".into(),
            ));
        }
        TOKEN.with(|t| *t.borrow_mut() = Some(Some(token)));
        PAUSED.with(|p| p.set(None));
        let mut file = self.live_file();
        file.login = Some(who.clone());
        self.live_save(&file);
        tracing::info!("live folders: connected as {who}");
        self.refresh_live_folders(true).await;
        Ok(who)
    }

    /// Forget the token; every folder says it needs one.
    pub fn disconnect_github(&self) {
        TOKEN.with(|t| *t.borrow_mut() = Some(None));
        let mut file = self.live_file();
        file.login = None;
        for f in &mut file.folders {
            f.problem = Some(NO_TOKEN.into());
        }
        self.live_save(&file);
        tracing::info!("live folders: token forgotten");
        let shell = self.clone();
        P::Loop::spawn_local(async move {
            shell.keep_token("").await;
        });
    }

    /// GitHub CLI's own sign-in (`gh auth token`), if it is installed and
    /// signed in. Runs off the UI thread.
    pub async fn github_cli_token(&self) -> Option<String> {
        crate::main_loop::spawn_blocking(|| {
            let mut gh = std::process::Command::new("gh");
            gh.args(["auth", "token", "--hostname", "github.com"])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                gh.creation_flags(CREATE_NO_WINDOW);
            }
            let out = gh.output().ok().filter(|o| o.status.success())?;
            let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
            (!token.is_empty()).then_some(token)
        })
        .await
        .flatten()
    }

    // MARK: inside

    fn live_file(&self) -> LiveFoldersFile {
        match self.store().load::<LiveFoldersFile>() {
            Ok(l) => l.value,
            Err(e) => {
                tracing::warn!(error = %e, "could not read live-folders.json");
                LiveFoldersFile::default()
            }
        }
    }

    fn live_save(&self, file: &LiveFoldersFile) {
        if let Err(e) = self.store().save(file) {
            tracing::warn!(error = %e, "could not write live-folders.json");
            return;
        }
        self.live_redraw();
    }

    fn live_redraw(&self) {
        self.view().refresh(
            self,
            &Refresh {
                tabs: true,
                ..Default::default()
            },
        );
    }

    /// Load, change, save and redraw; nothing is written when `f` says `None`.
    fn live_change<R>(&self, f: impl FnOnce(&mut LiveFoldersFile) -> Option<R>) -> Option<R> {
        let mut file = self.live_file();
        let out = f(&mut file)?;
        self.live_save(&file);
        Some(out)
    }

    fn live_refresh_soon(&self) {
        let shell = self.clone();
        P::Loop::spawn_local(async move { shell.refresh_live_folders(true).await });
    }

    /// api.github.com, or in a test world the file's `api` or
    /// `SEARCH_GITHUB_API`.
    fn live_api(&self, file: &LiveFoldersFile) -> String {
        if !testing() {
            return GitHubPulls::DEFAULT_API.into();
        }
        file.api
            .clone()
            .or_else(|| std::env::var("SEARCH_GITHUB_API").ok())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| GitHubPulls::DEFAULT_API.into())
    }

    /// Both lists, or `None` without a token.
    async fn live_fetch(
        &self,
        file: &LiveFoldersFile,
    ) -> Option<Result<(Vec<LiveItem>, Vec<LiveItem>), Failure>> {
        let token = self.live_token().await?;
        let api = self.live_api(file);
        let want_reviews = file.folders.iter().any(|f| f.show != Show::Mine);
        let want_mine = file.folders.iter().any(|f| f.show != Show::Reviews);
        let asked = crate::cloud::spawn(async move {
            let client = GitHubPulls::client()?;
            let mut reviews = Vec::new();
            let mut mine = Vec::new();
            if want_reviews {
                reviews = GitHubPulls::search(
                    &client,
                    &api,
                    &token,
                    GitHubPulls::REVIEWS_QUERY,
                    true,
                    false,
                )
                .await?;
            }
            if want_mine {
                mine = GitHubPulls::search(
                    &client,
                    &api,
                    &token,
                    GitHubPulls::MINE_QUERY,
                    false,
                    true,
                )
                .await?;
            }
            Ok((reviews, mine))
        })
        .await;
        Some(asked.unwrap_or_else(|e| Err(Failure::Offline(e.to_string()))))
    }

    async fn live_token(&self) -> Option<String> {
        if let Some(known) = TOKEN.with(|t| t.borrow().clone()) {
            return known;
        }
        let read = self.read_token().await;
        TOKEN.with(|t| *t.borrow_mut() = Some(read.clone()));
        read
    }

    /// The test worlds' token file (`FolderSecrets.testFile`), also used
    /// when there is no secret store: base64, 0600.
    fn token_file(&self) -> PathBuf {
        let safe: String = format!("{SERVICE}-{ACCOUNT}")
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.store()
            .paths()
            .data
            .join("secrets")
            .join(format!("{safe}.key"))
    }

    async fn read_token(&self) -> Option<String> {
        let from_file = || {
            let text = std::fs::read(self.token_file()).ok()?;
            base64::engine::general_purpose::STANDARD
                .decode(text.trim_ascii())
                .ok()
        };
        let bytes = if testing() {
            from_file()
        } else {
            match crate::forms::rt::run(copper_creds::store::lookup(&ATTRS)).await {
                Some(Ok(found)) => found,
                Some(Err(copper_creds::store::StoreError::Unavailable(_))) => from_file(),
                Some(Err(e)) => {
                    tracing::warn!(error = %e, "live folders: could not read the token");
                    None
                }
                None => None,
            }
        };
        String::from_utf8(bytes?).ok().filter(|t| !t.is_empty())
    }

    /// Keep `token` (blank: forget it). `false` when it couldn't be kept.
    async fn keep_token(&self, token: &str) -> bool {
        let to_file = || {
            let path = self.token_file();
            if token.is_empty() {
                return std::fs::remove_file(&path).is_ok() || !path.exists();
            }
            let text = base64::engine::general_purpose::STANDARD.encode(token);
            copper_core::store::write_atomic(&path, text.as_bytes(), true, false).is_ok()
        };
        if testing() {
            return to_file();
        }
        let secret = token.as_bytes().to_vec();
        // shortcut: copper-creds has no raw delete, so forgetting writes a
        // blank secret (read back as none); add `forget_raw` if it matters.
        let kept = crate::forms::rt::run(async move {
            copper_creds::store::store_raw(SERVICE, &ATTRS, &secret).await
        })
        .await;
        match kept {
            Some(Ok(())) => true,
            Some(Err(copper_creds::store::StoreError::Unavailable(_))) => to_file(),
            Some(Err(e)) => {
                tracing::warn!(error = %e, "live folders: could not keep the token");
                false
            }
            None => false,
        }
    }
}

fn folder_mut<'a>(file: &'a mut LiveFoldersFile, id: &str) -> Option<&'a mut LiveFolder> {
    file.folders.iter_mut().find(|f| same(&f.id, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH_ANSWER: &str = r#"
{"total_count":2,"incomplete_results":false,"items":[
 {"html_url":"https://github.com/copper-browser/Copper/pull/219","title":"Live folders","number":219,"updated_at":"2026-11-25T20:00:00Z",
  "draft":false,"user":{"login":"collinrijock"},"repository_url":"https://api.github.com/repos/copper-browser/Copper"},
 {"html_url":"https://github.com/acme/site/pull/7","title":"Fix the header","number":7,"updated_at":"2026-11-24T10:00:00Z",
  "draft":true,"user":{"login":"sam"},"repository_url":"https://api.github.com/repos/acme/site"}]}
"#;

    #[test]
    fn search_answer_reads() {
        let items = GitHubPulls::parse(SEARCH_ANSWER.as_bytes(), true, false).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].repo, "copper-browser/Copper");
        assert!(
            items[0].number == 219
                && items[0].author == "collinrijock"
                && items[0].review
                && !items[0].mine
        );
        assert!(items[1].draft && items[1].repo == "acme/site");
        assert!(GitHubPulls::parse(br#"{"message":"Bad credentials"}"#, false, false).is_err());
    }

    #[test]
    fn repo_from_page_when_no_api_address() {
        assert_eq!(
            GitHubPulls::repo(None, "https://github.com/a/b/pull/3"),
            "a/b"
        );
        assert_eq!(
            GitHubPulls::repo(Some("https://api.github.com/repos/x/y"), ""),
            "x/y"
        );
    }

    fn item(n: i64, updated: &str, review: bool, mine: bool) -> LiveItem {
        LiveItem {
            url: format!("https://github.com/a/b/pull/{n}"),
            title: format!("PR {n}"),
            repo: "a/b".into(),
            number: n,
            author: "me".into(),
            updated: updated.into(),
            draft: false,
            review,
            mine,
        }
    }

    #[test]
    fn reviews_first_and_once() {
        let merged = GitHubPulls::merge(
            &[
                item(1, "2026-11-20", true, false),
                item(2, "2026-11-22", true, false),
            ],
            &[
                item(2, "2026-11-22", false, true),
                item(3, "2026-11-25", false, true),
            ],
        );
        let numbers: Vec<i64> = merged.iter().map(|i| i.number).collect();
        assert_eq!(numbers, [2, 1, 3]);
        assert!(merged[0].review && merged[0].mine);
    }

    #[test]
    fn a_tab_shows_its_pull_request() {
        let pr = "https://github.com/a/b/pull/12";
        assert!(GitHubPulls::shows(pr, pr));
        assert!(GitHubPulls::shows(&format!("{pr}/files"), pr));
        assert!(GitHubPulls::shows(&format!("{pr}#discussion_r1"), pr));
        assert!(!GitHubPulls::shows("https://github.com/a/b/pull/123", pr));
    }

    #[test]
    fn first_fill_is_quiet_then_changes_light_up() {
        let mut folder = LiveFolder::new(&copper_core::ids::new_uuid(), Show::Both);
        folder = GitHubPulls::fill(
            &folder,
            vec![item(1, "t1", false, false), item(2, "t1", false, false)],
            1.0,
        );
        assert_eq!(folder.unread_count(), 0);
        // #2 changed, #3 is new, #1 left.
        folder = GitHubPulls::fill(
            &folder,
            vec![item(2, "t2", false, false), item(3, "t1", false, false)],
            2.0,
        );
        let numbers: Vec<i64> = folder.items.iter().map(|i| i.number).collect();
        assert_eq!(numbers, [2, 3]);
        assert!(folder.unread(&folder.items[0]) && folder.unread(&folder.items[1]));
        assert!(!folder.seen.contains_key("https://github.com/a/b/pull/1"));
        assert!(folder.problem.is_none() && folder.refreshed == Some(2.0));
    }

    #[test]
    fn rate_limits_pause_and_bad_tokens_say_so() {
        assert_eq!(
            GitHubPulls::failure(401, None, None, None, "Bad credentials", 0.0),
            Failure::Token
        );
        assert_eq!(
            GitHubPulls::failure(403, Some("0"), Some("1700"), None, "x", 0.0),
            Failure::Limited(Some(1700.0))
        );
        assert_eq!(
            GitHubPulls::failure(429, None, Some("1700"), Some("60"), "x", 1000.0),
            Failure::Limited(Some(1060.0))
        );
        assert_eq!(
            GitHubPulls::failure(403, Some("12"), None, None, "Resource not accessible", 0.0),
            Failure::Refused("Resource not accessible".into())
        );
        assert_eq!(
            Failure::Token.text(),
            "GitHub didn't take the token. Add a new one."
        );
    }

    /// A Mac-written `live-folders.json`: read, written back the same, and
    /// a folder missing its defaulted keys still reads.
    #[test]
    fn mac_file_round_trips() {
        let mac = r#"{"folders":[{"id":"5C1C2A4E-8F1B-4C55-9D3B-2A6C3E7F9A10","name":"GitHub","space":"0B8E7F7A-1D2C-4E3F-9A8B-7C6D5E4F3A2B","show":"reviews","collapsed":false,"items":[{"url":"https:\/\/github.com\/a\/b\/pull\/1","title":"PR 1","repo":"a\/b","number":1,"author":"me","updated":"2026-11-25T20:00:00Z","draft":false,"review":true,"mine":false}],"seen":{"https:\/\/github.com\/a\/b\/pull\/1":"2026-11-25T20:00:00Z"},"refreshed":1764100000.5,"problem":"GitHub said: nope"}],"login":"collinrijock"}"#;
        let file: LiveFoldersFile = serde_json::from_str(mac).unwrap();
        assert_eq!(file.folders[0].show, Show::Reviews);
        assert_eq!(file.folders[0].unread_count(), 0);
        let back = copper_core::json::encode(&file, DataFile::LiveFolders.style()).unwrap();
        let a: Value = serde_json::from_slice(&back).unwrap();
        let b: Value = serde_json::from_str(mac).unwrap();
        assert_eq!(a, b);

        let bare: LiveFoldersFile =
            serde_json::from_str(r#"{"folders":[{"space":"S","x":1}],"later":true}"#).unwrap();
        let f = &bare.folders[0];
        assert!(f.name == "GitHub" && f.show == Show::Both && copper_core::ids::is_uuid(&f.id));
        assert!(f.refreshed.is_none() && f.items.is_empty() && f.extra["x"] == 1);
        assert_eq!(bare.extra["later"], true);

        let dir = tempfile::tempdir().unwrap();
        let store = copper_core::Store::new(copper_core::Paths::new(dir.path(), dir.path()));
        store.save(&file).unwrap();
        assert!(dir.path().join("live-folders.json").exists());
        assert_eq!(store.load::<LiveFoldersFile>().unwrap().value, file);
    }
}
