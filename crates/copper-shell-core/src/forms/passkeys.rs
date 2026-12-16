//! Bitwarden passkeys on Linux and Windows (Mac `Fork/Passkeys/Passkeys.swift`
//! and `BitwardenPasskeys.swift`): with Settings › Passwords › Bitwarden ›
//! *Bitwarden passkeys* on (`bitwarden.passkeys`, off by default), every
//! page's main frame gets Copper's page authenticator
//! (`copper_pagejs::forms::passkeys`): `PublicKeyCredential` and
//! `navigator.credentials.create/get`, posting to `copperPasskeys`. Copper
//! answers with the passkeys in the Bitwarden vault
//! ([`copper_creds::bitwarden::passkeys`]) and saves new ones there.
//!
//! * **Sign-in** (`get`): passkeys for the exact relying party, then the
//!   site's `allowCredentials`, or only discoverable ones when it left the
//!   list empty. The person picks one (a chooser when several) and confirms
//!   it ([`FormsUi::ask_passkey`]: a sheet naming site and account on Linux,
//!   Windows Hello on Windows) before the key is read and the assertion
//!   signed (UP|UV|BE|BS).
//! * **New passkeys** (`create`): saved to Bitwarden in its own shape when
//!   it is unlocked, after the person confirmed. There is no other store
//!   here: on Linux a create with Bitwarden locked is refused.
//! * **Linux**: WebKitGTK has no WebAuthn, so with the switch on Copper is
//!   the only authenticator; conditional (autofill) requests wait, unanswered.
//!   **Windows** ([`FormsUi::PASSKEY_FALLBACK`]): WebView2 has its own
//!   WebAuthn and Windows Hello; what Copper doesn't answer (no vault match,
//!   Bitwarden locked, a conditional request, "Use Another Passkey") goes to
//!   the engine's own `navigator.credentials`, kept by the page script
//!   before it replaced them.
//! * **Agents**: a request from a tab that isn't the one in front, on
//!   screen, is refused: nobody is there to confirm it. Agent passkey
//!   sign-ins (the Mac's `browser_sign_in what=passkey`) are not here yet.
//! * **What the page learns**: an error's name only, NotAllowedError;
//!   why (no passkey, locked, refused, bw's error) stays in Copper's log,
//!   which never carries a key.
//!
//! Requests reach Copper one-way (`PageEvent::ScriptMessage`) with the
//! page's per-load token, so a frame that isn't the page's own (which has
//! no copy of the script) cannot ask; the answer goes back with a curated
//! call pinned to the request's origin (`copper_pagejs::forms::passkeys_answer`),
//! so a page that navigated meanwhile gets nothing.

use super::view::FormsUi;
use super::{Forms, keys, rt};
use crate::Platform;
use crate::main_loop::MainLoop;
use crate::shell::Shell;
use copper_core::TabId;
use copper_creds::bitwarden::{BwPasskey, NewPasskey};
use copper_creds::passkey::{self, b64url, from_b64url};
use copper_engine::{PageView, ScriptId, World};
use copper_pagejs::messages::PASSKEYS;
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

type Loop<U> = <<U as FormsUi>::Platform as Platform>::Loop;

/// What the person is asked before a vault passkey is used or a new one
/// saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyAsk {
    /// The relying party (`example.com`).
    pub site: String,
    /// A sign-in: one row per vault passkey that may answer, as the person
    /// knows it (its account). A save: the one account the new passkey is
    /// for.
    pub accounts: Vec<String>,
    /// A new passkey to save, not a sign-in.
    pub create: bool,
    /// Another authenticator (the engine's own) can take it instead:
    /// offer "Use Another Passkey" ([`PasskeyAnswer::Elsewhere`]).
    pub elsewhere: bool,
}

impl PasskeyAsk {
    /// The sentence that names site and account (a sheet's title, Windows
    /// Hello's message).
    pub fn sentence(&self, row: usize) -> String {
        let account = self.accounts.get(row).map(String::as_str).unwrap_or("");
        let account = if account.is_empty() {
            String::new()
        } else {
            format!(" ({account})")
        };
        if self.create {
            format!("Save a passkey for {} in Bitwarden{account}", self.site)
        } else {
            format!(
                "Sign in to {} with your Bitwarden passkey{account}",
                self.site
            )
        }
    }

    /// The accepting button.
    pub fn allow(&self) -> &'static str {
        if self.create {
            "Save Passkey"
        } else {
            "Sign In"
        }
    }

    /// The chooser's rows, each one different (equal accounts get a number).
    pub fn rows(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (i, a) in self.accounts.iter().enumerate() {
            let base = if a.trim().is_empty() {
                "Passkey".to_string()
            } else {
                a.clone()
            };
            let same = self.accounts[..i].iter().filter(|b| *b == a).count();
            out.push(if same == 0 {
                base
            } else {
                format!("{base} #{}", same + 1)
            });
        }
        out
    }
}

/// The person's answer to a [`PasskeyAsk`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasskeyAnswer {
    /// This row (chosen and confirmed).
    Use(usize),
    /// Let the engine's own authenticator take it (Windows).
    Elsewhere,
    /// No.
    Cancel,
}

/// A page's authenticator, while the switch is on: the user script and
/// the token its requests carry.
pub(crate) struct PageKeys {
    script: ScriptId,
    token: String,
    /// A request is being answered: another waits its turn by being refused.
    busy: bool,
}

/// What a request asked for, read from the page's message.
struct Request {
    id: String,
    origin: String,
    rp_id: String,
    challenge: Vec<u8>,
    body: Value,
}

/// An answer for the page: an assertion or attestation, or an error name.
enum Reply {
    Result(Value),
    Refused,
    /// Windows: the engine's own `navigator.credentials` takes it.
    Fallthrough,
}

fn token() -> Option<String> {
    passkey::new_credential_id().ok().map(|b| b64url(&b))
}

fn ids(list: Option<&Value>) -> Vec<Vec<u8>> {
    list.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| c.get("id").and_then(Value::as_str).and_then(from_b64url))
                .collect()
        })
        .unwrap_or_default()
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

impl<U: FormsUi> Forms<U> {
    /// Bring a page's authenticator in line with the switch: installed for
    /// the next document while on, taken away while off (a document already
    /// loaded keeps what it had; its requests are refused once the handler
    /// is gone).
    pub(crate) fn sync_passkeys(page: &impl PageView, keys: &mut Option<PageKeys>, on: bool) {
        match (on, keys.is_some()) {
            (true, false) => {
                let Some(token) = token() else { return };
                page.add_message_handler(PASSKEYS, &World::Page);
                let script = copper_pagejs::forms::passkeys(U::PASSKEY_FALLBACK, &token);
                let script = page.add_user_script(&super::watch::engine_script(&script));
                *keys = Some(PageKeys {
                    script,
                    token,
                    busy: false,
                });
            }
            (false, true) => {
                if let Some(k) = keys.take() {
                    page.remove_user_script(k.script);
                }
                page.remove_message_handler(PASSKEYS, &World::Page);
            }
            _ => {}
        }
    }

    /// The switch, now.
    pub(crate) fn passkeys_on(shell: &Shell<U::Platform>) -> bool {
        shell.settings().bool_or(keys::BW_PASSKEYS, false)
    }

    /// A `copperPasskeys` message from `tab`'s page.
    pub(crate) fn on_passkey(self: &Rc<Self>, tab: &TabId, body: Value) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let given = text(&body, "token");
        let Some(page) = self.with_tab(tab, |t| t.page) else {
            return;
        };
        let known = self
            .with_tab(tab, |t| {
                t.passkeys
                    .as_ref()
                    .is_some_and(|k| !given.is_empty() && k.token == given)
            })
            .unwrap_or(false);
        // Not the page's own script (a frame posting to the handler): no
        // one is waiting for an answer there.
        if !known {
            return;
        }
        let id = text(&body, "requestId");
        let Some(slot) = shell.slot(tab).filter(|s| s.page.page_id() == page) else {
            return;
        };
        let url = slot.page.url().unwrap_or_default();
        let Some((origin, host)) = passkey::page_origin(&url) else {
            self.answer(tab, &id, None, Reply::Refused);
            return;
        };
        if id.is_empty() || text(&body, "origin") != origin || !Self::passkeys_on(&shell) {
            self.answer(tab, &id, Some(&origin), Reply::Refused);
            return;
        }
        let rp_id = {
            let rp = text(&body, "rpId").trim().to_lowercase();
            if rp.is_empty() { host.clone() } else { rp }
        };
        let challenge = body
            .get("challenge")
            .and_then(Value::as_str)
            .and_then(from_b64url);
        let (Some(challenge), true) = (challenge, passkey::allowed_rp(&rp_id, &host)) else {
            tracing::info!(origin = %origin, "passkey request refused: no challenge, or a relying party outside the site");
            self.answer(tab, &id, Some(&origin), Reply::Refused);
            return;
        };
        let busy = self
            .with_tab(tab, |t| {
                t.passkeys
                    .as_mut()
                    .is_some_and(|k| std::mem::replace(&mut k.busy, true))
            })
            .unwrap_or(true);
        if busy {
            self.answer(tab, &id, Some(&origin), Reply::Refused);
            return;
        }
        let request = Request {
            id,
            origin,
            rp_id,
            challenge,
            body,
        };
        let me = self.clone();
        let tab = tab.clone();
        Loop::<U>::spawn_local(async move {
            let kind = text(&request.body, "kind");
            let reply = match kind.as_str() {
                "get" => me.sign_in(&tab, &request).await,
                "create" => me.make(&tab, &request).await,
                _ => Reply::Refused,
            };
            me.with_tab(&tab, |t| {
                if let Some(k) = t.passkeys.as_mut() {
                    k.busy = false;
                }
            });
            me.answer(&tab, &request.id, Some(&request.origin), reply);
        });
    }

    /// Whether the person is there to be asked: `tab` is the one in front
    /// and its page is on screen. Anything else (an agent's backstage tab,
    /// a tab behind) has nobody to confirm a passkey.
    fn person_at(&self, tab: &TabId) -> bool {
        let Some(shell) = self.shell.upgrade() else {
            return false;
        };
        shell.active_id().as_ref() == Some(tab)
            && shell.slot(tab).is_some_and(|s| s.page.is_mapped())
    }

    /// Ask the person; `Cancel` when nobody can be asked.
    async fn ask_person(&self, tab: &TabId, ask: PasskeyAsk) -> PasskeyAnswer {
        let Some(shell) = self.shell.upgrade() else {
            return PasskeyAnswer::Cancel;
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        U::ask_passkey(
            &shell,
            tab,
            ask,
            Box::new(move |a| {
                let _ = tx.send(a);
            }),
        );
        rx.await.unwrap_or(PasskeyAnswer::Cancel)
    }

    /// Nothing for Copper to answer: Windows hands it to the engine's own
    /// WebAuthn; Linux refuses, a moment later, the way an authenticator
    /// with nothing to offer does.
    async fn nothing(&self) -> Reply {
        if U::PASSKEY_FALLBACK {
            return Reply::Fallthrough;
        }
        Loop::<U>::sleep(Duration::from_millis(250)).await;
        Reply::Refused
    }

    async fn sign_in(&self, tab: &TabId, r: &Request) -> Reply {
        let allow = ids(r.body.get("allowCredentials"));
        let vault = self.vault.clone();
        let rp = r.rp_id.clone();
        let matches: Vec<BwPasskey> =
            rt::run(async move { vault.bw.lock().await.passkeys_matching(&rp, &allow) })
                .await
                .unwrap_or_default();
        if matches.is_empty() {
            tracing::info!(rp = %r.rp_id, "passkey sign-in: no Bitwarden passkey for it (or Bitwarden is locked)");
            return self.nothing().await;
        }
        if !self.person_at(tab) {
            tracing::info!(rp = %r.rp_id, "passkey sign-in refused: the tab is not in front (agent passkey sign-ins are not supported here)");
            return Reply::Refused;
        }
        let ask = PasskeyAsk {
            site: r.rp_id.clone(),
            accounts: matches.iter().map(BwPasskey::label).collect(),
            create: false,
            elsewhere: U::PASSKEY_FALLBACK,
        };
        let pk = match self.ask_person(tab, ask).await {
            PasskeyAnswer::Use(i) => match matches.get(i) {
                Some(pk) => pk.clone(),
                None => return Reply::Refused,
            },
            PasskeyAnswer::Elsewhere if U::PASSKEY_FALLBACK => return Reply::Fallthrough,
            _ => return Reply::Refused,
        };
        let client = passkey::client_data("webauthn.get", &r.challenge, &r.origin, false);
        let hash = passkey::sha256(&client);
        let vault = self.vault.clone();
        let rp = r.rp_id.clone();
        let who = pk.clone();
        let signed = rt::run(async move {
            vault
                .bw
                .lock()
                .await
                .sign_passkey(&who, &rp, &hash, passkey::FLAGS_SIGN_IN)
                .await
        })
        .await;
        match signed {
            Some(Ok(a)) => Reply::Result(json!({
                "id": b64url(&pk.raw_id),
                "clientDataJSON": b64url(&client),
                "authenticatorData": b64url(&a.authenticator_data),
                "signature": b64url(&a.signature),
                "userHandle": b64url(&pk.user_handle_bytes()),
            })),
            Some(Err(e)) => {
                tracing::warn!(rp = %r.rp_id, "passkey sign-in failed: Bitwarden: {e}");
                Reply::Refused
            }
            None => Reply::Refused,
        }
    }

    async fn make(&self, tab: &TabId, r: &Request) -> Reply {
        let b = &r.body;
        let user = b.get("user").cloned().unwrap_or(Value::Null);
        let handle = user.get("id").and_then(Value::as_str).and_then(from_b64url);
        let es256 = b
            .get("pubKeyCredParams")
            .and_then(Value::as_array)
            .is_some_and(|a| {
                a.iter()
                    .any(|p| p.get("alg").and_then(Value::as_i64) == Some(passkey::ES256))
            });
        let Some(handle) = handle.filter(|h| !h.is_empty() && h.len() <= 64) else {
            return Reply::Refused;
        };
        if !es256 {
            tracing::info!(rp = %r.rp_id, "passkey save: the site takes no ES256 key");
            return self.nothing().await;
        }
        let excluded = ids(b.get("excludeCredentials"));
        let vault = self.vault.clone();
        let rp = r.rp_id.clone();
        let (unlocked, held) = rt::run(async move {
            let bw = vault.bw.lock().await;
            (bw.is_unlocked(), bw.holds_any_passkey(&rp, &excluded))
        })
        .await
        .unwrap_or((false, false));
        if !unlocked {
            tracing::info!(rp = %r.rp_id, "passkey save: Bitwarden is locked");
            return self.nothing().await;
        }
        if held {
            tracing::info!(rp = %r.rp_id, "passkey save refused: Bitwarden already holds one the site listed");
            return Reply::Refused;
        }
        if !self.person_at(tab) {
            tracing::info!(rp = %r.rp_id, "passkey save refused: the tab is not in front");
            return Reply::Refused;
        }
        let user_name = text(&user, "name");
        let display_name = text(&user, "displayName");
        let shown = if user_name.is_empty() {
            display_name.clone()
        } else {
            user_name.clone()
        };
        let ask = PasskeyAsk {
            site: r.rp_id.clone(),
            accounts: vec![shown],
            create: true,
            elsewhere: U::PASSKEY_FALLBACK,
        };
        match self.ask_person(tab, ask).await {
            PasskeyAnswer::Use(_) => {}
            PasskeyAnswer::Elsewhere if U::PASSKEY_FALLBACK => return Reply::Fallthrough,
            _ => return Reply::Refused,
        }
        let made = passkey::NewKey::generate().and_then(|key| {
            let id = passkey::new_credential_id()?;
            let pkcs8 = key.pkcs8()?;
            Ok((key, id, pkcs8))
        });
        let (key, id, pkcs8) = match made {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("passkey save: {e}");
                return Reply::Refused;
            }
        };
        let new = NewPasskey {
            rp_id: r.rp_id.clone(),
            rp_name: b.get("rp").map(|rp| text(rp, "name")).unwrap_or_default(),
            user_handle: handle,
            user_name,
            display_name,
            credential_id: id.to_vec(),
            pkcs8,
        };
        let vault = self.vault.clone();
        let saved = rt::run(async move { vault.bw.lock().await.save_passkey(&new).await }).await;
        match saved {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                tracing::warn!(rp = %r.rp_id, "passkey save failed: Bitwarden: {e}");
                return Reply::Refused;
            }
            None => return Reply::Refused,
        }
        let client = passkey::client_data("webauthn.create", &r.challenge, &r.origin, false);
        let auth = passkey::auth_data_attested(&r.rp_id, passkey::FLAGS_CREATE, 0, &id, &key);
        Reply::Result(json!({
            "id": b64url(&id),
            "clientDataJSON": b64url(&client),
            "authenticatorData": b64url(&auth),
            "attestationObject": b64url(&passkey::attestation_none(&auth)),
            "publicKey": b64url(&key.public_spki()),
        }))
    }

    /// Hand `reply` to the waiting request `id` on `tab`'s page, only while
    /// that page is still at `origin`.
    fn answer(&self, tab: &TabId, id: &str, origin: Option<&str>, reply: Reply) {
        let (Some(origin), false) = (origin, id.is_empty()) else {
            return;
        };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let Some(slot) = shell.slot(tab) else { return };
        let result = match reply {
            Reply::Result(v) => v,
            Reply::Refused => json!({ "error": "NotAllowedError" }),
            Reply::Fallthrough => json!({ "error": "Fallthrough" }),
        };
        let call = copper_pagejs::forms::passkeys_answer(id, &result).at(origin);
        let page = slot.page.clone();
        Loop::<U>::spawn_local(async move {
            let _ = super::watch::call(&page, &call).await;
        });
    }
}
