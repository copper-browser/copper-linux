//! Bitwarden passkeys against the `bw` mock (tests/fixtures/bw-mock): read
//! from `bw list items`, matched, signed with the key read fresh (the
//! signature verifies against the passkey's public key), the counter rule
//! (0 stays 0 and the item is left alone; non-zero advanced and written
//! back on stdin), and a new passkey saved in Bitwarden's shape. Synthetic
//! keys only. Unix: the mock runs through its shebang.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use copper_creds::bitwarden::{Bitwarden, BwConfig, NewPasskey};
use copper_creds::passkey::{self, NewKey};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey as _;
use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("copper-creds-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("mock")).unwrap();
    d
}

fn state(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("mock/state.json")).unwrap()).unwrap()
}

fn entry(credential: &str, key: &NewKey, rp: &str, counter: &str, discoverable: &str) -> Value {
    json!({
        "credentialId": credential, "keyType": "public-key", "keyAlgorithm": "ECDSA",
        "keyCurve": "P-256", "keyValue": passkey::b64url(&key.pkcs8().unwrap()),
        "rpId": rp, "rpName": rp, "userHandle": passkey::b64url(b"user-handle-1"),
        "userName": "ann@example.com", "userDisplayName": "Ann", "counter": counter,
        "discoverable": discoverable, "creationDate": "2026-12-01T00:00:00.000Z"
    })
}

fn verify(key: &NewKey, auth: &[u8], client_hash: &[u8], der: &[u8]) -> bool {
    let public = VerifyingKey::from_public_key_der(&key.public_spki()).unwrap();
    let mut message = auth.to_vec();
    message.extend_from_slice(client_hash);
    public
        .verify(&message, &Signature::from_der(der).unwrap())
        .is_ok()
}

#[tokio::test]
async fn vault_passkeys_sign_count_and_save() {
    let dir = scratch("bw-passkeys");
    let zero = NewKey::generate().unwrap();
    let counted = NewKey::generate().unwrap();
    let guid = "0c2d7b2a-1f3e-4a5b-8c9d-0e1f2a3b4c5d";
    let seed = json!({
        "server": "https://vault.bitwarden.com", "logged_in": false, "sessions": [],
        "folders": [],
        "items": [
            {"id": "i-zero", "type": 1, "name": "Example", "folderId": null, "notes": null,
             "login": {"username": "ann@example.com", "password": "pw", "totp": null,
                       "uris": [{"uri": "https://example.com/", "match": null}],
                       "fido2Credentials": [entry(guid, &zero, "example.com", "0", "true")]}},
            {"id": "i-counted", "type": 1, "name": "Example 2", "folderId": null, "notes": null,
             "login": {"username": "bob", "password": "pw", "totp": null,
                       "uris": [{"uri": "https://example.com/", "match": null}],
                       "fido2Credentials": [entry("b64.AQIDBA", &counted, "example.com", "5", "false")]}},
            {"id": "i-plain", "type": 1, "name": "new.example", "folderId": null, "notes": null,
             "login": {"username": "zoe", "password": "pw", "totp": null,
                       "uris": [{"uri": "https://new.example/", "match": null}]}}
        ]
    });
    std::fs::write(dir.join("mock/state.json"), seed.to_string()).unwrap();
    let mut b = Bitwarden::new(
        BwConfig {
            path: Some(fixture("bw-mock/bw")),
            app_data: dir.join("appdata"),
            env: vec![(
                "BW_MOCK_STATE".into(),
                dir.join("mock/state.json").to_string_lossy().into_owned(),
            )],
        },
        false,
    );
    b.start().await;
    b.login("ann@example.com", "correct horse", None, None)
        .await
        .unwrap();
    assert!(b.is_unlocked());
    assert_eq!(b.passkeys().len(), 2);
    assert!(!format!("{:?}", b.passkeys()).contains(&passkey::b64url(&zero.pkcs8().unwrap())));

    // Discoverable only without a list; the listed one with it.
    let open = b.passkeys_matching("example.com", &[]);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].raw_id.len(), 16);
    let listed = b.passkeys_matching("example.com", &[vec![1, 2, 3, 4]]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].counter, 5);

    // Counter 0: signed with 0, the item left alone.
    let client = passkey::client_data("webauthn.get", b"c1", "https://example.com", false);
    let hash = passkey::sha256(&client);
    let a = b
        .sign_passkey(&open[0], "example.com", &hash, passkey::FLAGS_SIGN_IN)
        .await
        .unwrap();
    assert_eq!(
        &a.authenticator_data[..32],
        &passkey::sha256(b"example.com")
    );
    assert_eq!(a.authenticator_data[32], 0x1D);
    assert_eq!(&a.authenticator_data[33..37], &[0, 0, 0, 0]);
    assert!(verify(&zero, &a.authenticator_data, &hash, &a.signature));
    let calls = std::fs::read_to_string(dir.join("mock/calls.log")).unwrap();
    assert!(!calls.contains("\"edit\""), "a zero counter is not written");

    // Counter 5: signed with 6, and 6 written back (on stdin: the mock
    // refuses an encoded item on argv).
    let a = b
        .sign_passkey(&listed[0], "example.com", &hash, passkey::FLAGS_SIGN_IN)
        .await
        .unwrap();
    assert_eq!(&a.authenticator_data[33..37], &[0, 0, 0, 6]);
    assert!(verify(&counted, &a.authenticator_data, &hash, &a.signature));
    assert!(!verify(&zero, &a.authenticator_data, &hash, &a.signature));
    let st = state(&dir);
    let item = st["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "i-counted")
        .unwrap();
    assert_eq!(item["login"]["fido2Credentials"][0]["counter"], "6");
    assert_eq!(
        b.passkeys_matching("example.com", &[vec![1, 2, 3, 4]])[0].counter,
        6
    );

    // A new passkey joins the account's passkey-free login, in Bitwarden's shape.
    let fresh = NewKey::generate().unwrap();
    let id = passkey::new_credential_id().unwrap();
    b.save_passkey(&NewPasskey {
        rp_id: "new.example".into(),
        rp_name: "New".into(),
        user_handle: b"zoe-handle".to_vec(),
        user_name: "zoe".into(),
        display_name: "Zoe".into(),
        credential_id: id.to_vec(),
        pkcs8: fresh.pkcs8().unwrap(),
    })
    .await
    .unwrap();
    let st = state(&dir);
    let plain = st["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "i-plain")
        .unwrap();
    let saved = &plain["login"]["fido2Credentials"][0];
    assert_eq!(saved["credentialId"], passkey::vault_id(&id));
    assert_eq!(saved["counter"], "0");
    assert_eq!(saved["discoverable"], "true");
    assert_eq!(saved["keyAlgorithm"], "ECDSA");
    assert_eq!(saved["keyCurve"], "P-256");
    assert_eq!(saved["rpId"], "new.example");
    assert_eq!(
        plain["login"]["password"], "pw",
        "the login keeps its password"
    );
    let new = b.passkeys_matching("new.example", &[]);
    assert_eq!(new.len(), 1);
    // And it signs.
    let a = b
        .sign_passkey(&new[0], "new.example", &hash, passkey::FLAGS_SIGN_IN)
        .await
        .unwrap();
    assert!(verify(&fresh, &a.authenticator_data, &hash, &a.signature));

    // Another account with no login yet: a new login named after the site.
    let other = NewKey::generate().unwrap();
    let id2 = passkey::new_credential_id().unwrap();
    b.save_passkey(&NewPasskey {
        rp_id: "new.example".into(),
        rp_name: String::new(),
        user_handle: b"yan".to_vec(),
        user_name: "yan".into(),
        display_name: "Yan".into(),
        credential_id: id2.to_vec(),
        pkcs8: other.pkcs8().unwrap(),
    })
    .await
    .unwrap();
    let st = state(&dir);
    let made = st["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["login"]["username"] == "yan")
        .expect("a new login");
    assert_eq!(made["name"], "new.example");
    assert_eq!(made["login"]["uris"][0]["uri"], "https://new.example");
    assert_eq!(b.passkeys_matching("new.example", &[]).len(), 2);
    let calls = std::fs::read_to_string(dir.join("mock/calls.log")).unwrap();
    assert!(!calls.contains(&passkey::b64url(&other.pkcs8().unwrap())));
}
