//! WebAuthn's own shapes for Copper's page authenticator on Linux and
//! Windows (Mac `Fork/Passkeys/Passkeys.swift`): client data, authenticator
//! data, the `none` attestation in CBOR with its COSE key, credential ids
//! as Bitwarden writes them, and ES256 (P-256) signing and key making.
//! Pure, no I/O.
//!
//! Key bytes pass through here only as the caller's buffers and the
//! `p256` key, which zeroes itself when dropped; nothing here logs,
//! prints or returns a private key except [`NewKey::pkcs8`], which the
//! vault save hands straight to `bw` and clears.

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _, EncodePublicKey as _};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::site::registrable;

/// User present, user verified, backup eligible, backed up: a person's
/// sign-in with a passkey kept in a synced vault.
pub const FLAGS_SIGN_IN: u8 = 0x1D;
/// [`FLAGS_SIGN_IN`] plus attested credential data: a new passkey.
pub const FLAGS_CREATE: u8 = 0x5D;
/// COSE's number for ES256, the one algorithm Copper signs with.
pub const ES256: i64 = -7;

/// Copper's authenticator id (`Copper Passkeys` + 1), as the Mac's.
const AAGUID: [u8; 16] = [
    0x43, 0x6f, 0x70, 0x70, 0x65, 0x72, 0x20, 0x50, 0x61, 0x73, 0x73, 0x6b, 0x65, 0x79, 0x73, 0x01,
];

const B64URL: GeneralPurpose = GeneralPurpose::new(
    &alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Bytes as base64url without padding.
pub fn b64url(bytes: &[u8]) -> String {
    B64URL.encode(bytes)
}

/// base64url (or plain base64; padded or not) as bytes.
pub fn from_b64url(text: &str) -> Option<Vec<u8>> {
    let mapped: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            other => other,
        })
        .collect();
    let decoded = B64URL.decode(mapped.as_bytes()).ok();
    let mut mapped = mapped;
    zeroize::Zeroize::zeroize(&mut mapped);
    decoded
}

/// A vault credential id as the bytes a site knows: a GUID is its 16
/// bytes, `b64.` marks base64url, anything else is tried as base64url
/// (Mac `BitwardenPasskeys.rawID`).
pub fn raw_id(text: &str) -> Option<Vec<u8>> {
    let value = text.trim();
    if let Some(guid) = guid_bytes(value) {
        return Some(guid.to_vec());
    }
    if let Some(rest) = value.strip_prefix("b64.") {
        return from_b64url(rest);
    }
    from_b64url(value).filter(|b| !b.is_empty())
}

/// How a credential id made here is written to the vault: Bitwarden's own
/// GUID form for 16 bytes, `b64.` + base64url otherwise.
pub fn vault_id(raw: &[u8]) -> String {
    if raw.len() != 16 {
        return format!("b64.{}", b64url(raw));
    }
    let h: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` (any case) as its 16 bytes.
fn guid_bytes(text: &str) -> Option<[u8; 16]> {
    let groups: Vec<&str> = text.split('-').collect();
    if groups.len() != 5 || groups.iter().map(|g| g.len()).collect::<Vec<_>>() != [8, 4, 4, 4, 12] {
        return None;
    }
    let hex: String = groups.concat();
    let mut out = [0u8; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// A random version-4 GUID's 16 bytes: a new passkey's credential id, in
/// the shape Bitwarden gives its own.
pub fn new_credential_id() -> Result<[u8; 16], String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(b)
}

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// `clientDataJSON`: type, challenge, origin, crossOrigin, in WebAuthn's
/// order.
pub fn client_data(kind: &str, challenge: &[u8], origin: &str, cross_origin: bool) -> Vec<u8> {
    let text = format!(
        "{{\"type\":{},\"challenge\":{},\"origin\":{},\"crossOrigin\":{}}}",
        serde_json::Value::from(kind),
        serde_json::Value::from(b64url(challenge)),
        serde_json::Value::from(origin),
        cross_origin
    );
    text.into_bytes()
}

/// `authenticatorData` for a sign-in: SHA-256(rpId) ‖ flags ‖ counter
/// (big-endian).
pub fn auth_data(rp_id: &str, flags: u8, counter: u32) -> Vec<u8> {
    let mut data = sha256(rp_id.as_bytes()).to_vec();
    data.push(flags);
    data.extend_from_slice(&counter.to_be_bytes());
    data
}

/// `authenticatorData` for a new passkey: [`auth_data`] ‖ AAGUID ‖ id
/// length ‖ id ‖ COSE public key.
pub fn auth_data_attested(
    rp_id: &str,
    flags: u8,
    counter: u32,
    credential_id: &[u8],
    key: &NewKey,
) -> Vec<u8> {
    let mut data = auth_data(rp_id, flags, counter);
    data.extend_from_slice(&AAGUID);
    data.extend_from_slice(&(credential_id.len() as u16).to_be_bytes());
    data.extend_from_slice(credential_id);
    data.extend_from_slice(&key.cose());
    data
}

/// The `none` attestation object: `{"fmt": "none", "attStmt": {},
/// "authData": …}` in canonical CBOR (keys by length, then bytes).
pub fn attestation_none(auth_data: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa3];
    cbor_text(&mut out, "fmt");
    cbor_text(&mut out, "none");
    cbor_text(&mut out, "attStmt");
    out.push(0xa0);
    cbor_text(&mut out, "authData");
    cbor_head(&mut out, 2, auth_data.len() as u64);
    out.extend_from_slice(auth_data);
    out
}

fn cbor_head(out: &mut Vec<u8>, major: u8, value: u64) {
    let m = major << 5;
    match value {
        0..=23 => out.push(m | value as u8),
        24..=0xff => out.extend_from_slice(&[m | 24, value as u8]),
        0x100..=0xffff => {
            out.push(m | 25);
            out.extend_from_slice(&(value as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(m | 26);
            out.extend_from_slice(&(value as u32).to_be_bytes());
        }
        _ => {
            out.push(m | 27);
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
}

fn cbor_text(out: &mut Vec<u8>, text: &str) {
    cbor_head(out, 3, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

/// A P-256 key made for a new passkey. Zeroed when dropped.
pub struct NewKey {
    key: SigningKey,
}

impl std::fmt::Debug for NewKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NewKey(..)")
    }
}

impl NewKey {
    /// A fresh key from the system's randomness.
    pub fn generate() -> Result<NewKey, String> {
        for _ in 0..8 {
            let mut seed = Zeroizing::new([0u8; 32]);
            getrandom::fill(seed.as_mut()).map_err(|e| format!("no randomness: {e}"))?;
            if let Ok(key) = SigningKey::from_slice(seed.as_ref()) {
                return Ok(NewKey { key });
            }
        }
        Err("could not make a key".into())
    }

    /// The uncompressed public point's x and y.
    fn xy(&self) -> ([u8; 32], [u8; 32]) {
        let point = self.key.verifying_key().to_encoded_point(false);
        let bytes = point.as_bytes();
        let mut x = [0u8; 32];
        let mut y = [0u8; 32];
        if bytes.len() == 65 {
            x.copy_from_slice(&bytes[1..33]);
            y.copy_from_slice(&bytes[33..65]);
        }
        (x, y)
    }

    /// The COSE_Key of the public half (EC2, ES256, P-256).
    pub fn cose(&self) -> Vec<u8> {
        let (x, y) = self.xy();
        // {1: 2, 3: -7, -1: 1, -2: x, -3: y}, canonical order.
        let mut out = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
        out.extend_from_slice(&x);
        out.extend_from_slice(&[0x22, 0x58, 0x20]);
        out.extend_from_slice(&y);
        out
    }

    /// The public half as SubjectPublicKeyInfo DER (`getPublicKey()`).
    pub fn public_spki(&self) -> Vec<u8> {
        self.key
            .verifying_key()
            .to_public_key_der()
            .map(|d| d.as_bytes().to_vec())
            .unwrap_or_default()
    }

    /// The private key as PKCS#8 DER, the way Bitwarden keeps it. Clear
    /// it once written.
    pub fn pkcs8(&self) -> Result<Zeroizing<Vec<u8>>, String> {
        self.key
            .to_pkcs8_der()
            .map(|d| Zeroizing::new(d.as_bytes().to_vec()))
            .map_err(|_| "could not write the new key".to_string())
    }
}

/// Sign `message` with the PKCS#8 (DER) P-256 key `pkcs8`: ES256, the
/// signature in DER. The key lives only for the call.
pub fn sign(pkcs8: &[u8], message: &[u8]) -> Result<Vec<u8>, String> {
    let key =
        SigningKey::from_pkcs8_der(pkcs8).map_err(|_| "the passkey's key could not be read")?;
    let signature: DerSignature = key
        .try_sign(message)
        .map_err(|_| "the passkey's key could not sign")?;
    Ok(signature.as_bytes().to_vec())
}

/// Whether relying party `rp` may be asked for from a page on `host`: the
/// host itself, or a parent domain within its registrable domain (Mac
/// `Passkeys.allowedRP`).
pub fn allowed_rp(rp: &str, host: &str) -> bool {
    let rp = rp.trim_matches('.').to_lowercase();
    let host = host.trim_matches('.').to_lowercase();
    if rp.is_empty() || host.is_empty() {
        return false;
    }
    rp == host || (host.ends_with(&format!(".{rp}")) && registrable(&host) == registrable(&rp))
}

/// A page address's origin and host, when passkeys may be used there:
/// https, or http on this computer (Mac `Passkeys.allowedOrigin`).
pub fn page_origin(url: &str) -> Option<(String, String)> {
    let u = url::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.to_lowercase();
    if host.is_empty() {
        return None;
    }
    let ok = match u.scheme() {
        "https" => true,
        "http" => crate::origin::loopback(&host),
        _ => false,
    };
    if !ok {
        return None;
    }
    let origin = crate::origin::origin(u.scheme(), &host, u.port())?;
    let host = host.trim_matches(['[', ']']).to_string();
    Some((origin, host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_as_bitwarden_writes_them() {
        let raw = raw_id("0C2D7B2A-1F3E-4A5B-8C9D-0E1F2A3B4C5D").unwrap();
        assert_eq!(raw.len(), 16);
        assert_eq!(vault_id(&raw), "0c2d7b2a-1f3e-4a5b-8c9d-0e1f2a3b4c5d");
        assert_eq!(raw_id("b64.AQID").unwrap(), vec![1, 2, 3]);
        assert_eq!(vault_id(&[1, 2, 3]), "b64.AQID");
    }

    use p256::ecdsa::signature::Verifier as _;
    use p256::ecdsa::{Signature, VerifyingKey};
    use p256::pkcs8::DecodePublicKey as _;

    #[test]
    fn an_assertion_verifies_against_the_public_key() {
        let key = NewKey::generate().unwrap();
        let pkcs8 = key.pkcs8().unwrap();
        let client = client_data(
            "webauthn.get",
            b"challenge-bytes",
            "https://example.com",
            false,
        );
        let auth = auth_data("example.com", FLAGS_SIGN_IN, 7);
        let mut message = auth.clone();
        message.extend_from_slice(&sha256(&client));
        let der = sign(&pkcs8, &message).unwrap();
        let public = VerifyingKey::from_public_key_der(&key.public_spki()).unwrap();
        let signature = Signature::from_der(&der).unwrap();
        assert!(public.verify(&message, &signature).is_ok());
        // Another message (another counter) does not verify.
        let mut other = auth_data("example.com", FLAGS_SIGN_IN, 8);
        other.extend_from_slice(&sha256(&client));
        assert!(public.verify(&other, &signature).is_err());
    }

    #[test]
    fn authenticator_data_is_rp_hash_flags_and_counter() {
        let auth = auth_data("example.com", FLAGS_SIGN_IN, 0x0102_0304);
        assert_eq!(auth.len(), 37);
        assert_eq!(&auth[..32], &sha256(b"example.com"));
        assert_eq!(auth[32], 0x1D, "UP|UV|BE|BS");
        assert_eq!(auth[32] & 0x40, 0, "no attested data on a sign-in");
        assert_eq!(&auth[33..], &[1, 2, 3, 4]);
        let key = NewKey::generate().unwrap();
        let id = new_credential_id().unwrap();
        assert_eq!(id[6] >> 4, 4, "a version-4 GUID");
        let made = auth_data_attested("example.com", FLAGS_CREATE, 0, &id, &key);
        assert_eq!(made[32], 0x5D);
        assert_eq!(&made[37..53], &AAGUID);
        assert_eq!(&made[53..55], &[0, 16]);
        assert_eq!(&made[55..71], &id);
        let cose = key.cose();
        assert_eq!(&made[71..], &cose[..]);
        assert_eq!(cose.len(), 77);
        assert_eq!(
            &cose[..10],
            &[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]
        );
    }

    #[test]
    fn attestation_and_client_data_are_webauthns_shapes() {
        let att = attestation_none(&[9; 300]);
        assert_eq!(att[0], 0xa3);
        assert_eq!(&att[1..5], b"\x63fmt");
        assert!(att.windows(4).any(|w| w == b"none"));
        // authData as a 300-byte string: major 2, two-byte length.
        let at = att.len() - 300 - 3;
        assert_eq!(&att[at..at + 3], &[0x59, 0x01, 0x2c]);
        let client = client_data(
            "webauthn.create",
            &[0xfb, 0xff],
            "http://localhost:8080",
            false,
        );
        let v: serde_json::Value = serde_json::from_slice(&client).unwrap();
        assert_eq!(v["type"], "webauthn.create");
        assert_eq!(v["challenge"], "-_8");
        assert_eq!(v["origin"], "http://localhost:8080");
        assert_eq!(v["crossOrigin"], false);
        assert!(String::from_utf8(client).unwrap().starts_with("{\"type\""));
    }

    #[test]
    fn keys_that_are_not_pkcs8_p256_do_not_sign() {
        assert!(sign(b"not a key", b"m").is_err());
        assert!(sign(&[], b"m").is_err());
    }

    #[test]
    fn passkeys_only_on_https_or_this_computer() {
        assert_eq!(
            page_origin("https://Accounts.Example.com/login"),
            Some((
                "https://accounts.example.com".into(),
                "accounts.example.com".into()
            ))
        );
        assert_eq!(
            page_origin("http://localhost:8080/x"),
            Some(("http://localhost:8080".into(), "localhost".into()))
        );
        assert_eq!(page_origin("http://example.com/"), None);
        assert_eq!(page_origin("file:///tmp/x.html"), None);
    }

    #[test]
    fn relying_parties_stay_within_the_site() {
        assert!(allowed_rp("example.com", "accounts.example.com"));
        assert!(allowed_rp("example.com", "example.com"));
        assert!(!allowed_rp("com", "example.com"));
        assert!(!allowed_rp("other.com", "example.com"));
        assert!(!allowed_rp("co.uk", "bbc.co.uk"));
    }
}
