//! Forms and passwords (Forms.swift `FormRelay`, Tab.swift): the relay user
//! script that installs `window.__officeForms` and posts to `officeForms`,
//! and the calls into it. Filling goes through the native value setter and
//! fires input/change/keyup/blur. Copper never fills on its own: these run
//! only when the user (or an agent with access) asks.

use std::collections::BTreeMap;

use serde_json::json;

use crate::call::{Call, UserScript};
use crate::script::Script;

/// The relay: document end, main frame.
pub fn relay() -> UserScript {
    UserScript::new(Script::FormsRelay, json!({}))
}

/// Takes `PublicKeyCredential` away so sites go straight to the password:
/// document start, all frames. Install only while passkeys are not offered.
pub fn without_passkeys() -> UserScript {
    UserScript::new(Script::WithoutPasskeys, json!({}))
}

/// Copper's page authenticator for Bitwarden passkeys: document start, main
/// frame. `fallback` (Windows): requests Copper doesn't answer go to the
/// engine's own `navigator.credentials`. Install only while the switch is on.
/// `token` (fresh per page) goes with every request, so Copper hears only
/// this script and not a frame posting to the handler.
pub fn passkeys(fallback: bool, token: &str) -> UserScript {
    UserScript::new(
        Script::Passkeys,
        json!({ "fallback": fallback, "token": token }),
    )
}

/// Hand `result` to passkey request `id`; `true` when it was still
/// waiting. Pin it to the request's origin with [`Call::at`].
pub fn passkeys_answer(id: &str, result: &serde_json::Value) -> Call<bool> {
    Call::new(
        Script::PasskeysAnswer,
        json!({ "id": id, "result": result }),
    )
}

/// Field groups `hasFields` understands.
pub const GROUPS: [&str; 4] = ["login", "card", "identity", "other"];

/// Fill the sign-in pair (the name only when its box is empty). `None` when
/// the relay is not on the page.
pub fn fill_login(user: &str, password: &str) -> Call<Option<bool>> {
    Call::new(
        Script::FormsFillLogin,
        json!({ "user": user, "password": password }),
    )
}

/// An agent's sign-in: the password only into a real, shown password box,
/// beside the account it belongs to, and only while it stays there. Answers
/// `"ok"` or why nothing was left on the page: `"no-fields"`,
/// `"not-password"`, `"hidden-password"`, `"other-account"`, `"echoed"`.
/// `None` when the relay is not on the page.
pub fn sign_in(user: &str, password: &str) -> Call<Option<String>> {
    Call::new(
        Script::FormsSignIn,
        json!({ "user": user, "password": password }),
    )
}

/// The name step of a sign-in that asks for the name first: no password box
/// on the page, so `user` goes into its name box alone. `Some(false)` when
/// there is a password box (use [`fill_login`]) or no name box.
pub fn fill_name(user: &str) -> Call<Option<bool>> {
    Call::new(Script::FormsFillName, json!({ "user": user }))
}

/// Press Enter in the password box and submit its form (or click the nearest button).
pub fn submit() -> Call<Option<bool>> {
    Call::new(Script::FormsSubmit, json!({}))
}

/// Send the form the code box is in (a code page has no password box).
pub fn submit_otp() -> Call<bool> {
    Call::new(Script::FormsSubmitOtp, json!({}))
}

pub fn fill_otp(code: &str) -> Call<Option<bool>> {
    Call::new(Script::FormsFillOtp, json!({ "code": code }))
}

/// Fill by field kind (`firstName`, `email`, `cardNumber`, `cardExp`, …);
/// answers how many boxes were filled.
pub fn fill_values(values: &BTreeMap<String, String>) -> Call<Option<u32>> {
    Call::new(Script::FormsFillValues, json!({ "values": values }))
}

pub fn fill_focused(value: &str) -> Call<Option<bool>> {
    Call::new(
        Script::FormsFillFocused,
        json!({ "value": value, "secret": false }),
    )
}

/// [`fill_focused`] with a secret: the box is marked so agent reads print its
/// value as the placeholder.
pub fn fill_focused_secret(value: &str) -> Call<Option<bool>> {
    Call::new(
        Script::FormsFillFocused,
        json!({ "value": value, "secret": true }),
    )
}

/// Fill the box whose label matches `label` (custom vault fields).
pub fn fill_field(label: &str, value: &str) -> Call<Option<bool>> {
    Call::new(
        Script::FormsFillField,
        json!({ "label": label, "value": value, "secret": false }),
    )
}

/// [`fill_field`] with a secret: the box is marked so agent reads print its
/// value as the placeholder.
pub fn fill_field_secret(label: &str, value: &str) -> Call<Option<bool>> {
    Call::new(
        Script::FormsFillField,
        json!({ "label": label, "value": value, "secret": true }),
    )
}

pub fn has_fields(group: &str) -> Call<bool> {
    Call::new(Script::FormsHasFields, json!({ "group": group }))
}

/// Field kinds present, first occurrence order.
pub fn fields_present() -> Call<Vec<String>> {
    Call::new(Script::FormsFieldsPresent, json!({}))
}

pub fn has_otp() -> Call<bool> {
    Call::new(Script::FormsHasOtp, json!({}))
}

pub fn has_password() -> Call<bool> {
    Call::new(Script::FormsHasPassword, json!({}))
}

/// Whether typed, unsent text would be lost by putting the tab to sleep.
pub fn unsaved() -> Call<bool> {
    Call::new(Script::FormsUnsaved, json!({}))
}
