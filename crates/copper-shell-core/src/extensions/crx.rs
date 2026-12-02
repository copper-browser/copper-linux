//! Chrome extensions straight from the Chrome Web Store (Mac `Crx.swift`).
//!
//! An extension there is a `.crx`: a zip with a signed header in front of
//! it, fetched from the public update address every Chromium browser asks.
//! A Chrome extension's id is the first sixteen bytes of the SHA-256 of its
//! public key, written as letters a to p — so the header must carry a key
//! that hashes to the id asked for, and that key's signature over the zip
//! that came with it. A file altered on the way, or an extension passed off
//! under another's id, fails one or the other.

use ring::signature;
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::Duration;

/// The version of Chrome the store is told it is talking to: some
/// extensions set a minimum, and the store refuses them to older browsers.
pub const CHROME_VERSION: &str = "140.0.0.0";

/// Why an install from the store failed, in the Mac's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    NotAnId,
    Download(u16),
    Network(String),
    Empty,
    NotCrx,
    UnsignedOrWrong,
    Unpack,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::NotAnId => f.write_str("That isn't a Chrome Web Store link or extension id"),
            Refused::Download(code) => write!(f, "The Chrome Web Store answered {code}"),
            Refused::Network(e) => write!(f, "The Chrome Web Store couldn't be reached: {e}"),
            Refused::Empty => f.write_str(
                "The Chrome Web Store has nothing for that id — it may have been taken down, or only exist for old versions of Chrome",
            ),
            Refused::NotCrx => f.write_str("What came back isn't a Chrome extension"),
            Refused::UnsignedOrWrong => f.write_str("The extension's signature doesn't hold up"),
            Refused::Unpack => f.write_str("The extension couldn't be unpacked"),
        }
    }
}

impl std::error::Error for Refused {}

/// Thirty-two letters from a to p, wherever they are — a bare id, a store
/// link, an old chrome.google.com/webstore link — lowercased.
pub fn id_in(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let b = lower.as_bytes();
    let letter = |c: u8| c.is_ascii_lowercase();
    let mut i = 0;
    while i < b.len() {
        if !letter(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && letter(b[i]) {
            i += 1;
        }
        // A run of letters exactly 32 long, all a–p (`(?<![a-z])[a-p]{32}(?![a-z])`).
        if i - start == 32 && b[start..i].iter().all(|c| (b'a'..=b'p').contains(c)) {
            return Some(lower[start..i].to_string());
        }
    }
    None
}

/// Where the store hands out `id`'s latest CRX3.
pub fn download_url(id: &str) -> String {
    let mut u = url::Url::parse("https://clients2.google.com/service/update2/crx").unwrap();
    u.query_pairs_mut()
        .append_pair("response", "redirect")
        .append_pair("prodversion", CHROME_VERSION)
        .append_pair("acceptformat", "crx3")
        .append_pair("x", &format!("id={id}&installsource=ondemand&uc"));
    u.into()
}

/// The CRX for `id`, from the store. Blocking: run on a thread of its own.
pub fn fetch(id: &str) -> Result<Vec<u8>, Refused> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Refused::Network(e.to_string()))?;
    let url = download_url(id);
    rt.block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Refused::Network(e.to_string()))?;
        let r = client
            .get(&url)
            .send()
            .await
            .map_err(|e| Refused::Network(e.without_url().to_string()))?;
        if !r.status().is_success() {
            return Err(Refused::Download(r.status().as_u16()));
        }
        let body = r
            .bytes()
            .await
            .map_err(|e| Refused::Network(e.without_url().to_string()))?;
        if body.is_empty() {
            return Err(Refused::Empty);
        }
        Ok(body.to_vec())
    })
}

/// What a checked CRX holds: its zip, and the public key (DER
/// SubjectPublicKeyInfo) its id is made from — what a manifest's `key`
/// carries so an unpacked copy keeps the store's id.
#[derive(Debug, PartialEq, Eq)]
pub struct Verified {
    pub zip: Vec<u8>,
    pub key: Vec<u8>,
}

/// The zip inside a CRX3 (or a legacy CRX2), once its signature has been
/// checked against `id`.
pub fn verified(crx: &[u8], id: &str) -> Result<Verified, Refused> {
    if crx.len() <= 12 || &crx[..4] != b"Cr24" {
        return Err(Refused::NotCrx);
    }
    match le32(crx, 4) {
        3 => verified3(crx, id),
        2 => verified2(crx, id),
        _ => Err(Refused::NotCrx),
    }
}

fn verified3(crx: &[u8], id: &str) -> Result<Verified, Refused> {
    let header_size = le32(crx, 8) as usize;
    let end = 12usize.checked_add(header_size).ok_or(Refused::NotCrx)?;
    if end > crx.len() {
        return Err(Refused::NotCrx);
    }
    let header = &crx[12..end];
    let zip = &crx[end..];

    // CrxFileHeader: 2 = sha256_with_rsa proofs, 3 = sha256_with_ecdsa,
    // 10000 = signed_header_data (SignedData: 1 = crx_id).
    let fields = protobuf(header);
    let signed = fields
        .iter()
        .find(|(n, _)| *n == 10000)
        .map(|(_, v)| *v)
        .ok_or(Refused::UnsignedOrWrong)?;
    let crx_id = protobuf(signed)
        .into_iter()
        .find(|(n, _)| *n == 1)
        .map(|(_, v)| v)
        .ok_or(Refused::UnsignedOrWrong)?;
    if letters(crx_id) != id {
        return Err(Refused::UnsignedOrWrong);
    }

    // What is signed: a fixed prefix, the signed header, and the zip.
    let mut message = b"CRX3 SignedData\0".to_vec();
    message.extend_from_slice(&(signed.len() as u32).to_le_bytes());
    message.extend_from_slice(signed);
    message.extend_from_slice(zip);

    // One RSA proof whose key is the one the id is made from, holding over
    // the message. The store adds a proof of its own; that one is fine to
    // hold too but is not the one that counts.
    for (_, proof) in fields.iter().filter(|(n, _)| *n == 2) {
        let parts = protobuf(proof);
        let key = parts.iter().find(|(n, _)| *n == 1).map(|(_, v)| *v);
        let sig = parts.iter().find(|(n, _)| *n == 2).map(|(_, v)| *v);
        let (Some(key), Some(sig)) = (key, sig) else {
            continue;
        };
        if id_of_key(key) == id
            && verify(&signature::RSA_PKCS1_2048_8192_SHA256, key, sig, &message)
        {
            return Ok(Verified {
                zip: zip.to_vec(),
                key: key.to_vec(),
            });
        }
    }
    Err(Refused::UnsignedOrWrong)
}

/// CRX2: `Cr24`, 2, key length, signature length, key, SHA-1 RSA signature
/// of the zip.
fn verified2(crx: &[u8], id: &str) -> Result<Verified, Refused> {
    if crx.len() < 16 {
        return Err(Refused::NotCrx);
    }
    let key_len = le32(crx, 8) as usize;
    let sig_len = le32(crx, 12) as usize;
    let key_end = 16usize.checked_add(key_len).ok_or(Refused::NotCrx)?;
    let sig_end = key_end.checked_add(sig_len).ok_or(Refused::NotCrx)?;
    if sig_end > crx.len() {
        return Err(Refused::NotCrx);
    }
    let (key, sig, zip) = (&crx[16..key_end], &crx[key_end..sig_end], &crx[sig_end..]);
    if id_of_key(key) != id
        || !verify(
            &signature::RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
            key,
            sig,
            zip,
        )
    {
        return Err(Refused::UnsignedOrWrong);
    }
    Ok(Verified {
        zip: zip.to_vec(),
        key: key.to_vec(),
    })
}

/// The extension id a public key makes: its SHA-256's first 16 bytes as letters.
pub fn id_of_key(key: &[u8]) -> String {
    letters(&Sha256::digest(key)[..16])
}

/// Each half-byte as a letter from a (0) to p (15).
pub fn letters(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0x0f])
        .map(|n| (b'a' + n) as char)
        .collect()
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Length-delimited fields only, which is all a CRX header holds; other
/// wire types are skipped.
fn protobuf(b: &[u8]) -> Vec<(u64, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let varint = |i: &mut usize| -> Option<u64> {
        let (mut value, mut shift) = (0u64, 0u32);
        while *i < b.len() {
            let byte = b[*i];
            *i += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
            if shift > 56 {
                return None;
            }
        }
        None
    };
    while i < b.len() {
        let Some(key) = varint(&mut i) else { break };
        match key & 7 {
            2 => {
                let Some(len) = varint(&mut i) else { break };
                let Some(end) = i.checked_add(len as usize).filter(|e| *e <= b.len()) else {
                    break;
                };
                out.push((key >> 3, &b[i..end]));
                i = end;
            }
            0 => {
                if varint(&mut i).is_none() {
                    break;
                }
            }
            1 => i += 8,
            5 => i += 4,
            _ => break,
        }
    }
    out
}

/// A Chrome public key (RSA SubjectPublicKeyInfo DER) checked against a
/// PKCS#1 v1.5 signature over `message`.
fn verify(alg: &'static signature::RsaParameters, spki: &[u8], sig: &[u8], message: &[u8]) -> bool {
    let Some(rsa) = rsa_key(spki) else {
        return false;
    };
    signature::UnparsedPublicKey::new(alg, rsa)
        .verify(message, sig)
        .is_ok()
}

/// The PKCS#1 RSAPublicKey inside an RSA SubjectPublicKeyInfo.
fn rsa_key(spki: &[u8]) -> Option<&[u8]> {
    const RSA_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
    let (tag, body, _) = der(spki)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, alg, rest) = der(body)?;
    let (oid_tag, oid, _) = der(alg)?;
    if tag != 0x30 || oid_tag != 0x06 || oid != RSA_OID {
        return None;
    }
    let (tag, bits, _) = der(rest)?;
    // A BIT STRING whose first byte (unused bits) is 0.
    (tag == 0x03 && bits.first() == Some(&0)).then(|| &bits[1..])
}

/// One DER element: tag, contents, what follows.
fn der(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *b.first()?;
    let first = *b.get(1)?;
    let (len, at) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for k in 0..n {
            len = (len << 8) | *b.get(2 + k)? as usize;
        }
        (len, 2 + n)
    };
    let end = at.checked_add(len)?;
    (end <= b.len()).then(|| (tag, &b[at..end], &b[end..]))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A CRX3 made with openssl (tests/fixtures/extensions/make-crx.sh):
    /// manifest "Copper test", version 1.2.3, one popup.
    pub(crate) const CRX3: &[u8] = include_bytes!("../../tests/fixtures/extensions/test.crx");
    /// The same zip in a CRX2.
    const CRX2: &[u8] = include_bytes!("../../tests/fixtures/extensions/test2.crx");
    pub(crate) const ID: &str = include_str!("../../tests/fixtures/extensions/test.id");

    #[test]
    fn finds_an_id_in_links_and_text() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert_eq!(id_in(id).as_deref(), Some(id));
        assert_eq!(id_in(&id.to_uppercase()).as_deref(), Some(id));
        assert_eq!(
            id_in(&format!(
                "https://chromewebstore.google.com/detail/ublock-origin/{id}?hl=en"
            ))
            .as_deref(),
            Some(id)
        );
        assert_eq!(
            id_in(&format!(
                "https://chrome.google.com/webstore/detail/ublock-origin/{id}"
            ))
            .as_deref(),
            Some(id)
        );
        // 33 letters, letters past p, too short: no id.
        assert_eq!(id_in(&format!("{id}a")), None);
        assert_eq!(id_in("cjpalhdlnbpafiamejdnhcphjbkeiagz"), None);
        assert_eq!(id_in("not an id"), None);
        assert_eq!(id_in(""), None);
    }

    #[test]
    fn download_url_is_the_update_address() {
        let u = download_url("abcdefghijklmnopabcdefghijklmnop");
        assert!(u.starts_with("https://clients2.google.com/service/update2/crx?"));
        assert!(u.contains("response=redirect"));
        assert!(u.contains("prodversion=140.0.0.0"));
        assert!(u.contains("acceptformat=crx3"));
        assert!(
            u.contains("x=id%3Dabcdefghijklmnopabcdefghijklmnop%26installsource%3Dondemand%26uc")
        );
    }

    #[test]
    fn letters_are_a_to_p() {
        assert_eq!(letters(&[0x00, 0x0f, 0xf0, 0xab]), "aaappakl");
    }

    #[test]
    fn a_signed_crx3_opens_under_its_id() {
        let v = verified(CRX3, ID.trim()).expect("verified");
        assert_eq!(&v.zip[..4], b"PK\x03\x04");
        assert_eq!(id_of_key(&v.key), ID.trim());
    }

    #[test]
    fn a_signed_crx2_opens_under_its_id() {
        let v = verified(CRX2, ID.trim()).expect("verified");
        assert_eq!(&v.zip[..4], b"PK\x03\x04");
    }

    #[test]
    fn another_id_or_a_changed_byte_is_refused() {
        let id = ID.trim();
        assert_eq!(
            verified(CRX3, "abcdefghijklmnopabcdefghijklmnop"),
            Err(Refused::UnsignedOrWrong)
        );
        let mut changed = CRX3.to_vec();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(verified(&changed, id), Err(Refused::UnsignedOrWrong));
        let mut changed2 = CRX2.to_vec();
        *changed2.last_mut().unwrap() ^= 1;
        assert_eq!(verified(&changed2, id), Err(Refused::UnsignedOrWrong));
    }

    #[test]
    fn what_isnt_a_crx_is_said_so() {
        assert_eq!(verified(b"PK\x03\x04 zip", ID), Err(Refused::NotCrx));
        assert_eq!(verified(b"", ID), Err(Refused::NotCrx));
        let mut v4 = CRX3.to_vec();
        v4[4] = 4;
        assert_eq!(verified(&v4, ID.trim()), Err(Refused::NotCrx));
        // A header longer than the file.
        let mut long = CRX3[..16].to_vec();
        long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(verified(&long, ID.trim()), Err(Refused::NotCrx));
    }

    #[test]
    fn refusals_say_the_macs_words() {
        assert_eq!(
            Refused::NotAnId.to_string(),
            "That isn't a Chrome Web Store link or extension id"
        );
        assert_eq!(
            Refused::Download(404).to_string(),
            "The Chrome Web Store answered 404"
        );
    }
}
