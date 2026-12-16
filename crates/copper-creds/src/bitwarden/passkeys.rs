//! Passkeys kept in the Bitwarden vault (`login.fido2Credentials`), signed
//! by Copper's own page authenticator on Linux and Windows (Mac
//! `Fork/Passkeys/BitwardenPasskeys.swift`).
//!
//! The unlocked cache keeps their metadata only ([`BwPasskey`]: site,
//! account, credential id, counter, discoverable); `keyValue` is never
//! copied into it. The private key is read with `bw get item` at the moment
//! a sign-in was chosen and confirmed, used in memory, and every buffer
//! Copper holds of it — `bw`'s answer, the parsed JSON string, the decoded
//! PKCS#8 — is overwritten before the answer goes to the site. Keys also
//! pass through memory on each cache refresh (`bw list items` returns them;
//! that buffer and the parsed strings are overwritten once read) and in
//! `bw edit`/`bw create` answers (overwritten too). Nothing here writes a
//! key to a log, a reply or disk.
//!
//! Bitwarden keeps one shape for every passkey: ES256 (`keyAlgorithm`
//! ECDSA, `keyCurve` P-256), the key as base64url PKCS#8, the credential id
//! as a GUID (or `b64.` + base64url), the user handle as base64url,
//! `counter` and `discoverable` as strings. Others are left out.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{Map, Value, json};
use zeroize::{Zeroize, Zeroizing};

use super::{Bitwarden, Result, fail};
use crate::passkey;
use crate::site::scheme_for;

/// One vault passkey's metadata (never its key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BwPasskey {
    /// The login it is on.
    pub item_id: String,
    pub item_name: String,
    /// The login's own user name.
    pub item_user: String,
    /// The credential id as the vault spells it.
    pub credential_id: String,
    /// The credential id as the site knows it.
    pub raw_id: Vec<u8>,
    /// Lowercased.
    pub rp_id: String,
    pub rp_name: String,
    pub user_name: String,
    pub user_display_name: String,
    /// base64url, as the vault keeps it.
    pub user_handle: Option<String>,
    pub counter: u32,
    pub discoverable: bool,
}

impl BwPasskey {
    /// What a person recognises: the passkey's account, else the login's.
    pub fn label(&self) -> String {
        for s in [&self.user_name, &self.user_display_name, &self.item_user] {
            if !s.trim().is_empty() {
                return s.clone();
            }
        }
        self.item_name.clone()
    }

    /// The user handle's bytes (empty when the vault has none).
    pub fn user_handle_bytes(&self) -> Vec<u8> {
        self.user_handle
            .as_deref()
            .and_then(passkey::from_b64url)
            .unwrap_or_default()
    }
}

/// A signed sign-in: the authenticator data (with the counter used) and
/// the DER signature over it and the client data's hash.
#[derive(Debug, Clone)]
pub struct Assertion {
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// A passkey a site just made, for the vault. The key is cleared when
/// this is dropped.
pub struct NewPasskey {
    pub rp_id: String,
    pub rp_name: String,
    pub user_handle: Vec<u8>,
    pub user_name: String,
    pub display_name: String,
    pub credential_id: Vec<u8>,
    pub pkcs8: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for NewPasskey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewPasskey")
            .field("rp_id", &self.rp_id)
            .field("user_name", &self.user_name)
            .finish_non_exhaustive()
    }
}

/// The vault's passkeys on one `bw list items` row: ES256 / P-256 only,
/// with a readable credential id.
pub(super) fn parse_row(row: &Value) -> Vec<BwPasskey> {
    if row.get("type").and_then(Value::as_i64) != Some(1) {
        return Vec::new();
    }
    let Some(item_id) = row
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };
    let login = row.get("login");
    let text = |v: Option<&Value>, key: &str| {
        v.and_then(|o| o.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let item_name = text(Some(row), "name");
    let item_user = text(login, "username");
    let Some(entries) = login
        .and_then(|l| l.get("fido2Credentials"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|e| {
            let algorithm = text(Some(e), "keyAlgorithm");
            let curve = text(Some(e), "keyCurve");
            if !algorithm.eq_ignore_ascii_case("ECDSA") || !curve.eq_ignore_ascii_case("P-256") {
                return None;
            }
            let credential_id = text(Some(e), "credentialId");
            let raw_id = passkey::raw_id(&credential_id)?;
            let rp_id = text(Some(e), "rpId").trim().to_lowercase();
            if rp_id.is_empty() {
                return None;
            }
            Some(BwPasskey {
                item_id: item_id.to_string(),
                item_name: item_name.clone(),
                item_user: item_user.clone(),
                credential_id,
                raw_id,
                rp_id,
                rp_name: text(Some(e), "rpName"),
                user_name: text(Some(e), "userName"),
                user_display_name: text(Some(e), "userDisplayName"),
                user_handle: Some(text(Some(e), "userHandle")).filter(|s| !s.is_empty()),
                counter: counter(e.get("counter")),
                discoverable: flag(e.get("discoverable")),
            })
        })
        .collect()
}

/// Overwrite every passkey key string in a vault item (or a list row)
/// before it is dropped.
pub(super) fn scrub(value: &mut Value) {
    let Some(entries) = value
        .get_mut("login")
        .and_then(|l| l.get_mut("fido2Credentials"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for e in entries {
        if let Some(Value::String(key)) = e.get_mut("keyValue") {
            key.zeroize();
        }
    }
}

fn scrub_map(object: &mut Map<String, Value>) {
    let mut whole = Value::Object(std::mem::take(object));
    scrub(&mut whole);
    if let Value::Object(back) = whole {
        *object = back;
    }
}

fn counter(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) => n.as_u64().map_or(0, |n| n.min(u32::MAX as u64) as u32),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn flag(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A counter's next value: zero stays zero (Bitwarden's own choice), any
/// other advances by one and stops at the top rather than wrap to zero,
/// which a relying party reads as "counters not supported".
pub fn advanced(stored: u32) -> u32 {
    if stored == 0 || stored == u32::MAX {
        stored
    } else {
        stored + 1
    }
}

/// Whether an organization owns this item: a passkey added to it would be
/// shared with everyone in its collections.
fn organization_owned(object: &Map<String, Value>) -> bool {
    match object.get("organizationId") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// A login with no passkey at all, as the vault has it now.
fn passkey_free(object: &Map<String, Value>) -> bool {
    match object.get("login").and_then(|l| l.get("fido2Credentials")) {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.is_empty(),
        Some(_) => false,
    }
}

/// Now, as Bitwarden writes `creationDate` (`2026-12-16T15:04:05.123Z`).
fn iso_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        now.subsec_millis()
    )
}

impl Bitwarden {
    /// Every vault passkey Copper can sign with. Empty while locked.
    pub fn passkeys(&self) -> Vec<BwPasskey> {
        if !self.is_unlocked() {
            return Vec::new();
        }
        self.passkeys.clone()
    }

    /// The vault passkeys a sign-in may use: this relying party exactly,
    /// then the site's list when it gave one, or only discoverable passkeys
    /// when it left the choice to the authenticator (an empty list).
    pub fn passkeys_matching(&self, rp_id: &str, allow: &[Vec<u8>]) -> Vec<BwPasskey> {
        self.passkeys()
            .into_iter()
            .filter(|p| {
                p.rp_id.eq_ignore_ascii_case(rp_id)
                    && if allow.is_empty() {
                        p.discoverable
                    } else {
                        allow.contains(&p.raw_id)
                    }
            })
            .collect()
    }

    /// Whether the vault holds one of `ids` for `rp_id` (a create's
    /// `excludeCredentials`).
    pub fn holds_any_passkey(&self, rp_id: &str, ids: &[Vec<u8>]) -> bool {
        self.passkeys()
            .iter()
            .any(|p| p.rp_id.eq_ignore_ascii_case(rp_id) && ids.contains(&p.raw_id))
    }

    /// `bw get item`, parsed; the raw answer is overwritten. Scrub the
    /// result ([`scrub_map`]) when done with it.
    async fn fresh_item(&mut self, id: &str) -> Result<Map<String, Value>> {
        self.require_unlocked()?;
        let mut raw = self
            .run(&["get", "item", id], &[], None, Duration::from_secs(15))
            .await?;
        let parsed = serde_json::from_slice::<Map<String, Value>>(&raw);
        raw.zeroize();
        parsed.map_err(|_| fail("Bitwarden returned an invalid item"))
    }

    /// Whether the vault item still carries this credential, read fresh.
    async fn holds(&mut self, id: &str, credential: &str) -> Result<bool> {
        let mut object = self.fresh_item(id).await?;
        let found = object
            .get("login")
            .and_then(|l| l.get("fido2Credentials"))
            .and_then(Value::as_array)
            .is_some_and(|a| {
                a.iter()
                    .any(|e| e.get("credentialId").and_then(Value::as_str) == Some(credential))
            });
        scrub_map(&mut object);
        Ok(found)
    }

    /// `bw edit item ID` / `bw create item` with the encoded item on stdin,
    /// never argv. The CLI answers with the whole item, keys included:
    /// every buffer is overwritten once the item's id is read from it.
    async fn write_secret(
        &mut self,
        args: &[&str],
        object: &Map<String, Value>,
    ) -> Result<Option<String>> {
        self.require_unlocked()?;
        let mut json = serde_json::to_vec(object).map_err(|e| fail(e.to_string()))?;
        let mut encoded = base64::engine::general_purpose::STANDARD
            .encode(&json)
            .into_bytes();
        json.zeroize();
        let answer = self
            .run(args, &[], Some(&encoded), Duration::from_secs(30))
            .await;
        encoded.zeroize();
        let mut answer = answer?;
        let mut parsed = serde_json::from_slice::<Value>(&answer).ok();
        answer.zeroize();
        let id = parsed
            .as_ref()
            .and_then(|v| v.get("id")?.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(v) = parsed.as_mut() {
            scrub(v);
        }
        Ok(id)
    }

    /// Sign one sign-in with a vault passkey, after the person chose and
    /// confirmed it. The key and the counter come from the item as
    /// `bw get item` returns it now, not the cache. A non-zero counter is
    /// advanced (stopping at the top) and written back before the answer
    /// goes to the site; zero is signed as zero and the item left alone.
    /// The vault's lock is held throughout, so sign-ins run one at a time.
    pub async fn sign_passkey(
        &mut self,
        pk: &BwPasskey,
        rp_id: &str,
        client_data_hash: &[u8],
        flags: u8,
    ) -> Result<Assertion> {
        let mut object = self.fresh_item(&pk.item_id).await?;
        let signed = self
            .sign_with(&mut object, pk, rp_id, client_data_hash, flags)
            .await;
        scrub_map(&mut object);
        signed
    }

    async fn sign_with(
        &mut self,
        object: &mut Map<String, Value>,
        pk: &BwPasskey,
        rp_id: &str,
        client_data_hash: &[u8],
        flags: u8,
    ) -> Result<Assertion> {
        let gone = || fail("Bitwarden no longer has that passkey");
        let entry = object
            .get_mut("login")
            .and_then(|l| l.get_mut("fido2Credentials"))
            .and_then(Value::as_array_mut)
            .and_then(|a| {
                a.iter_mut().find(|e| {
                    e.get("credentialId").and_then(Value::as_str) == Some(pk.credential_id.as_str())
                })
            })
            .and_then(Value::as_object_mut)
            .ok_or_else(gone)?;
        let stored = counter(entry.get("counter"));
        let next = advanced(stored);
        let authenticator_data = passkey::auth_data(rp_id, flags, next);
        let der = entry
            .get("keyValue")
            .and_then(Value::as_str)
            .and_then(passkey::from_b64url)
            .map(Zeroizing::new)
            .ok_or_else(|| fail("Bitwarden's passkey key could not be read"))?;
        let mut message = authenticator_data.clone();
        message.extend_from_slice(client_data_hash);
        let signature = passkey::sign(&der, &message).map_err(fail)?;
        drop(der);

        let id = pk.item_id.clone();
        if next != stored && !self.counterless.contains(&id) {
            // Keep the vault's spelling: the CLI writes a string.
            let spelled = if entry.get("counter").is_some_and(Value::is_number) {
                Value::from(next)
            } else {
                Value::String(next.to_string())
            };
            entry.insert("counter".into(), spelled);
            match self.write_secret(&["edit", "item", &id], object).await {
                Ok(_) => {
                    // `bw edit item` replaces the whole item. A CLI that drops
                    // fido2Credentials, or a client writing in between, can
                    // leave it without the passkey: put the copy held here
                    // back once and stop rewriting counters on that item.
                    // No `bw sync` before the read, so a change made on
                    // another device since the last sync is overwritten.
                    if !self.holds(&id, &pk.credential_id).await.unwrap_or(false) {
                        self.counterless.insert(id.clone());
                        let _ = self.write_secret(&["edit", "item", &id], object).await;
                        let back = self.holds(&id, &pk.credential_id).await.unwrap_or(false);
                        tracing::warn!(
                            "bitwarden: a passkey was missing after its counter write-back; {}; no more counter writes to that item",
                            if back {
                                "put it back"
                            } else {
                                "still missing after putting it back: the vault has lost that key"
                            }
                        );
                    }
                }
                // The sign-in still stands; the next one repeats this count,
                // which a site that checks may refuse. Said, not hidden.
                Err(e) => tracing::warn!("bitwarden: could not advance a passkey counter: {e}"),
            }
            if let Some(kept) = self
                .passkeys
                .iter_mut()
                .find(|p| p.item_id == id && p.credential_id == pk.credential_id)
            {
                kept.counter = next;
            }
        }
        Ok(Assertion {
            authenticator_data,
            signature,
        })
    }

    /// Save a passkey a site made to the vault. It joins the site's
    /// personal login for the same account when, read fresh, that login has
    /// no passkey of any kind (Bitwarden keeps one per login); otherwise it
    /// is a new personal login named after the site. An organization's
    /// login is never joined. Written in Bitwarden's own shape (v4 GUID
    /// id, base64url PKCS#8, `counter` "0", `discoverable` "true") on
    /// stdin, and read back: it stands only once the vault holds it.
    pub async fn save_passkey(&mut self, new: &NewPasskey) -> Result<()> {
        self.require_unlocked()?;
        let credential_id = passkey::vault_id(&new.credential_id);
        let rp_name = if new.rp_name.trim().is_empty() {
            new.rp_id.clone()
        } else {
            new.rp_name.clone()
        };
        let mut entry = json!({
            "credentialId": credential_id,
            "keyType": "public-key",
            "keyAlgorithm": "ECDSA",
            "keyCurve": "P-256",
            "keyValue": passkey::b64url(&new.pkcs8),
            "rpId": new.rp_id,
            "rpName": rp_name,
            "userHandle": passkey::b64url(&new.user_handle),
            "userName": new.user_name,
            "userDisplayName": new.display_name,
            "counter": "0",
            "discoverable": "true",
            "creationDate": iso_now(),
        });
        let saved = self.save_entry(new, &entry, &credential_id, &rp_name).await;
        if let Some(Value::String(key)) = entry.get_mut("keyValue") {
            key.zeroize();
        }
        match saved {
            Ok(()) => Ok(()),
            Err(e) => {
                // A write that timed out may still have landed: look before
                // telling the site it failed.
                if self.items().await.is_ok()
                    && self
                        .passkeys
                        .iter()
                        .any(|p| p.credential_id == credential_id)
                {
                    tracing::warn!("bitwarden: reported {e} but holds the new passkey");
                    return Ok(());
                }
                Err(e)
            }
        }
    }

    async fn save_entry(
        &mut self,
        new: &NewPasskey,
        entry: &Value,
        credential_id: &str,
        rp_name: &str,
    ) -> Result<()> {
        let candidates: Vec<String> = if new.user_name.is_empty() {
            Vec::new()
        } else {
            self.items_matching(&new.rp_id)
                .into_iter()
                .filter(|i| i.username.eq_ignore_ascii_case(&new.user_name))
                .map(|i| i.id.clone())
                .take(3)
                .collect()
        };
        let meta = |item_id: &str, item_name: &str| BwPasskey {
            item_id: item_id.to_string(),
            item_name: item_name.to_string(),
            item_user: new.user_name.clone(),
            credential_id: credential_id.to_string(),
            raw_id: new.credential_id.clone(),
            rp_id: new.rp_id.to_lowercase(),
            rp_name: rp_name.to_string(),
            user_name: new.user_name.clone(),
            user_display_name: new.display_name.clone(),
            user_handle: Some(passkey::b64url(&new.user_handle)).filter(|s| !s.is_empty()),
            counter: 0,
            discoverable: true,
        };
        for id in candidates {
            let mut object = self.fresh_item(&id).await?;
            if organization_owned(&object) || !passkey_free(&object) {
                scrub_map(&mut object);
                continue;
            }
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let login = object
                .entry("login")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(login) = login {
                login.insert("fido2Credentials".into(), Value::Array(vec![entry.clone()]));
            }
            let wrote = self.write_secret(&["edit", "item", &id], &object).await;
            scrub_map(&mut object);
            wrote?;
            if !self.holds(&id, credential_id).await? {
                return Err(fail("Bitwarden did not keep the new passkey"));
            }
            self.passkeys.push(meta(&id, &name));
            return Ok(());
        }
        let rp = new.rp_id.to_lowercase();
        let username = if new.user_name.is_empty() {
            Value::Null
        } else {
            Value::from(new.user_name.as_str())
        };
        let uri = format!("{}://{}", scheme_for(&rp), rp);
        let Value::Object(mut object) = json!({
            "organizationId": null,
            "collectionIds": null,
            "folderId": null,
            "type": 1,
            "name": rp,
            "notes": null,
            "favorite": false,
            "fields": [],
            "reprompt": 0,
            "login": {
                "username": username,
                "password": null,
                "totp": null,
                "uris": [{ "uri": uri, "match": null }],
                "fido2Credentials": [entry.clone()],
            },
        }) else {
            return Err(fail("Copper could not write the new login"));
        };
        let made = self.write_secret(&["create", "item"], &object).await;
        scrub_map(&mut object);
        let made = made?.ok_or_else(|| fail("Bitwarden did not say which item it made"))?;
        if !self.holds(&made, credential_id).await.unwrap_or(false) {
            // A login with no password and no passkey would only mislead
            // (the next save for the account would join it): to the trash.
            if let Err(e) = self
                .run(
                    &["delete", "item", &made],
                    &[],
                    None,
                    Duration::from_secs(15),
                )
                .await
            {
                tracing::warn!(
                    "bitwarden: could not remove the empty login a dropped passkey left: {e}"
                );
            }
            return Err(fail("Bitwarden did not keep the new passkey"));
        }
        self.passkeys.push(meta(&made, &rp));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_stay_at_zero_and_stop_at_the_top() {
        assert_eq!(advanced(0), 0);
        assert_eq!(advanced(7), 8);
        assert_eq!(advanced(u32::MAX), u32::MAX);
    }

    use crate::bitwarden::{BwConfig, BwState};

    fn kept(item: &str, rp: &str, raw: u8, discoverable: bool) -> BwPasskey {
        BwPasskey {
            item_id: item.into(),
            item_name: item.into(),
            item_user: "ada".into(),
            credential_id: format!("b64.{}", passkey::b64url(&[raw])),
            raw_id: vec![raw],
            rp_id: rp.into(),
            rp_name: String::new(),
            user_name: format!("user-{raw}"),
            user_display_name: String::new(),
            user_handle: None,
            counter: 0,
            discoverable,
        }
    }

    #[test]
    fn sign_ins_match_the_exact_rp_then_the_list_or_discoverable_ones() {
        let mut bw = Bitwarden::new(
            BwConfig {
                path: None,
                app_data: std::env::temp_dir().join("copper-bw-passkeys-match"),
                env: Vec::new(),
            },
            false,
        );
        bw.passkeys = vec![
            kept("a", "example.com", 1, true),
            kept("b", "example.com", 2, false),
            kept("c", "login.example.com", 3, true),
        ];
        // Locked: nothing.
        assert!(bw.passkeys_matching("example.com", &[]).is_empty());
        bw.state = BwState::Unlocked {
            email: None,
            last_sync: None,
        };
        let ids = |list: Vec<BwPasskey>| list.iter().map(|p| p.raw_id[0]).collect::<Vec<_>>();
        // No list: discoverable ones only, for exactly this relying party.
        assert_eq!(ids(bw.passkeys_matching("example.com", &[])), vec![1]);
        assert_eq!(ids(bw.passkeys_matching("EXAMPLE.com", &[])), vec![1]);
        // The site's list: those, discoverable or not.
        assert_eq!(
            ids(bw.passkeys_matching("example.com", &[vec![2]])),
            vec![2]
        );
        assert_eq!(
            ids(bw.passkeys_matching("example.com", &[vec![1], vec![2], vec![3]])),
            vec![1, 2]
        );
        // A parent's or a subdomain's passkey is not another's.
        assert_eq!(ids(bw.passkeys_matching("login.example.com", &[])), vec![3]);
        assert!(bw.passkeys_matching("other.example.com", &[]).is_empty());
        assert!(bw.holds_any_passkey("example.com", &[vec![2]]));
        assert!(!bw.holds_any_passkey("example.com", &[vec![3]]));
        assert_eq!(bw.passkeys()[0].label(), "user-1");
    }

    #[test]
    fn counters_and_flags_read_both_spellings() {
        assert_eq!(counter(Some(&json!("12"))), 12);
        assert_eq!(counter(Some(&json!(12))), 12);
        assert_eq!(counter(Some(&json!("x"))), 0);
        assert_eq!(counter(None), 0);
        assert!(flag(Some(&json!("true"))) && flag(Some(&json!(true))));
        assert!(!flag(Some(&json!("false"))) && !flag(None));
        assert!(iso_now().ends_with('Z') && iso_now().len() == 24);
    }

    #[test]
    fn scrubbing_overwrites_every_key() {
        let mut item = json!({"login": {"fido2Credentials": [
            {"keyValue": "SECRET-ONE"}, {"keyValue": "SECRET-TWO"}
        ]}});
        scrub(&mut item);
        assert!(!item.to_string().contains("SECRET"));
    }

    #[test]
    fn rows_list_es256_passkeys_without_their_keys() {
        let row = json!({
            "id": "item-1", "type": 1, "name": "Example",
            "login": { "username": "ada", "fido2Credentials": [
                { "credentialId": "0c2d7b2a-1f3e-4a5b-8c9d-0e1f2a3b4c5d", "keyAlgorithm": "ECDSA",
                  "keyCurve": "P-256", "keyValue": "SECRET", "rpId": "Example.com",
                  "counter": "3", "discoverable": "true" },
                { "credentialId": "b64.AQID", "keyAlgorithm": "EdDSA", "keyCurve": "Ed25519",
                  "keyValue": "SECRET", "rpId": "example.com" }
            ]}
        });
        let list = parse_row(&row);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].rp_id, "example.com");
        assert_eq!(list[0].counter, 3);
        assert!(list[0].discoverable);
        assert!(!format!("{list:?}").contains("SECRET"));
    }
}
