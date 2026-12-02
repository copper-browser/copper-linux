//! Keys, names and the sealed file format (Mac: `FolderSync/FolderSyncCrypto.swift`,
//! docs/icloud-sync.md), byte for byte.
//!
//! From the key's 256 bits, HKDF-SHA256 (salt `copper-sync/v1`) derives:
//! `file-key` (ChaCha20-Poly1305, seals every file) and `name-key`
//! (HMAC-SHA256, names the folders: the chain is HMAC("chain"), a scope
//! HMAC("scope/<id>"), each cut to 128 bits, base32).
//!
//! A file is `CPS1 | nonce (12) | ciphertext | tag (16)`, its associated
//! data `CPS1<chain>/<scope>/<file>`, so it can't be renamed, moved or cut
//! short without failing to open. Inside: length (u32 BE) | UTF-8 JSON |
//! zeros up to the next 1 KiB.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Every sealed file's first four bytes.
pub const MAGIC: &[u8; 4] = b"CPS1";
/// A sealed file's extension.
pub const SUFFIX: &str = "cps";
/// Inside, padded to a multiple of this.
pub const PAD: usize = 1024;

/// Why a file wouldn't open (`SyncKeys.Failure`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("not a Copper sealed file")]
    NotOurs,
    #[error("the file was changed, moved or sealed with another key")]
    Tampered,
    #[error("the file is cut short")]
    Short,
}

/// The two keys one 256-bit key derives (`SyncKeys`).
#[derive(Clone)]
pub struct SyncKeys {
    file: [u8; 32],
    name: [u8; 32],
}

impl std::fmt::Debug for SyncKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncKeys(..)")
    }
}

impl SyncKeys {
    pub fn new(entropy: &[u8; 32]) -> SyncKeys {
        let hk = Hkdf::<Sha256>::new(Some(b"copper-sync/v1"), entropy);
        let mut file = [0u8; 32];
        let mut name = [0u8; 32];
        hk.expand(b"file-key", &mut file)
            .expect("32 bytes is a valid length");
        hk.expand(b"name-key", &mut name)
            .expect("32 bytes is a valid length");
        SyncKeys { file, name }
    }

    /// The folder this key's files live in.
    pub fn chain(&self) -> String {
        self.tag("chain")
    }

    /// A scope's folder under the chain.
    pub fn scope(&self, id: &str) -> String {
        self.tag(&format!("scope/{id}"))
    }

    fn tag(&self, text: &str) -> String {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.name).expect("any key length");
        mac.update(text.as_bytes());
        base32(&mac.finalize().into_bytes()[..16])
    }

    /// Sealed with a fresh random nonce.
    pub fn seal(&self, json: &[u8], chain: &str, scope: &str, file: &str) -> Vec<u8> {
        self.seal_with(json, chain, scope, file, &random::<12>())
    }

    /// [`Self::seal`] with a given nonce (golden tests).
    pub fn seal_with(
        &self,
        json: &[u8],
        chain: &str,
        scope: &str,
        file: &str,
        nonce: &[u8; 12],
    ) -> Vec<u8> {
        let mut plain = Vec::with_capacity(json.len() + 4 + PAD);
        plain.extend_from_slice(&(json.len() as u32).to_be_bytes());
        plain.extend_from_slice(json);
        plain.resize(plain.len().div_ceil(PAD) * PAD, 0);
        let aad = aad(chain, scope, file);
        let sealed = ChaCha20Poly1305::new((&self.file).into())
            .encrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: &plain,
                    aad: &aad,
                },
            )
            .expect("ChaCha20-Poly1305 seals any length we write");
        let mut out = Vec::with_capacity(4 + 12 + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&sealed);
        out
    }

    /// The JSON inside, or why not.
    pub fn open(
        &self,
        sealed: &[u8],
        chain: &str,
        scope: &str,
        file: &str,
    ) -> Result<Vec<u8>, Failure> {
        if sealed.len() < 4 + 12 + 16 + 4 {
            return Err(Failure::Short);
        }
        if &sealed[..4] != MAGIC {
            return Err(Failure::NotOurs);
        }
        let aad = aad(chain, scope, file);
        let plain = ChaCha20Poly1305::new((&self.file).into())
            .decrypt(
                Nonce::from_slice(&sealed[4..16]),
                Payload {
                    msg: &sealed[16..],
                    aad: &aad,
                },
            )
            .map_err(|_| Failure::Tampered)?;
        if plain.len() < 4 {
            return Err(Failure::Tampered);
        }
        let length = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
        if length > plain.len() - 4 {
            return Err(Failure::Tampered);
        }
        Ok(plain[4..4 + length].to_vec())
    }
}

fn aad(chain: &str, scope: &str, file: &str) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(format!("{chain}/{scope}/{file}").as_bytes());
    out
}

/// `N` random bytes from the OS.
pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("the OS gives randomness");
    out
}

/// A fresh file name: 128 random bits, base32, and the extension.
pub fn fresh_name() -> String {
    format!("{}.{SUFFIX}", base32(&random::<16>()))
}

/// A device's sync id: 12 base32 letters (`FolderSync.freshDevice`).
pub fn fresh_device() -> String {
    base32(&random::<8>())[..12].to_string()
}

/// RFC 4648 base32, lower case, no padding.
pub fn base32(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(data.len() * 8 / 5 + 1);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buffer >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// A chain or scope folder's name: 26 base32 letters.
pub fn is_tag(name: &str) -> bool {
    name.len() == 26
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn key(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    /// Golden vectors for `SyncKeys(entropy: Data(repeating: 1, count: 32))`.
    /// Computed with Python's `cryptography` (HKDF-SHA256, HMAC-SHA256,
    /// ChaCha20-Poly1305), an implementation independent of this one; the
    /// Mac's `SyncKeys.init`, `chain`, `scope(_:)` and `seal` (with
    /// `ChaChaPoly.Nonce(data: 0x00…0b)`) must give the same bytes.
    #[test]
    fn golden_keys_names_and_sealed_file() {
        let keys = SyncKeys::new(&key(1));
        assert_eq!(hex(GOLDEN_FILE_KEY), keys.file.to_vec());
        assert_eq!(hex(GOLDEN_NAME_KEY), keys.name.to_vec());
        assert_eq!(keys.chain(), GOLDEN_CHAIN);
        assert_eq!(keys.scope("folder"), GOLDEN_SCOPE);
        let nonce: [u8; 12] = std::array::from_fn(|i| i as u8);
        let sealed = keys.seal_with(br#"{"hello":"world"}"#, "c", "s", "a.cps", &nonce);
        assert_eq!(sealed.len(), 4 + 12 + 1024 + 16);
        assert_eq!(&sealed[..16], &hex("43505331000102030405060708090a0b")[..]);
        let tail = &sealed[sealed.len() - 32..];
        assert_eq!(tail, &hex(GOLDEN_SEALED_TAIL)[..]);
        assert_eq!(&sealed[16..48], &hex(GOLDEN_SEALED_HEAD)[..]);
    }

    const GOLDEN_FILE_KEY: &str =
        "5c2a3c26646e93b2343c0dc422e9d35071ce0d77b64d81b2bfbdf2d18d17f228";
    const GOLDEN_NAME_KEY: &str =
        "ab90e982bc706f473317f6c35a6db8b4fadd920cc37f4a367670de06d28fe432";
    const GOLDEN_CHAIN: &str = "5atam7wtp7joszdcytikt5be4i";
    const GOLDEN_SCOPE: &str = "d2sci3e7dxqesr7qrr34rcllfa";
    const GOLDEN_SEALED_HEAD: &str =
        "77c31520fd695de3813af049fd08d3713d966ee6f2efacf7706f8e1813ed0659";
    const GOLDEN_SEALED_TAIL: &str =
        "74d21aecb5de1fb125d97c19b819dc53ba0cdd737fdf4ef4e313d31d1b22a63a";

    /// `sealedFilesOpenOnlyWhereTheyWereWritten`.
    #[test]
    fn sealed_files_open_only_where_they_were_written() {
        let keys = SyncKeys::new(&random::<32>());
        let chain = keys.chain();
        let json = br#"{"hello":"world"}"#;
        let sealed = keys.seal(json, &chain, "s", "a.cps");
        assert_eq!(&sealed[..4], MAGIC);
        assert_eq!((sealed.len() - 4 - 12 - 16) % PAD, 0);
        assert_eq!(keys.open(&sealed, &chain, "s", "a.cps").unwrap(), json);
        let tampered = Err(Failure::Tampered);
        assert_eq!(keys.open(&sealed, &chain, "s", "b.cps"), tampered);
        assert_eq!(keys.open(&sealed, &chain, "t", "a.cps"), tampered);
        let other = SyncKeys::new(&random::<32>());
        assert_eq!(other.open(&sealed, &chain, "s", "a.cps"), tampered);
        let mut flipped = sealed.clone();
        flipped[40] ^= 1;
        assert_eq!(keys.open(&flipped, &chain, "s", "a.cps"), tampered);
        assert_eq!(
            keys.open(&sealed[..sealed.len() - 1], &chain, "s", "a.cps"),
            tampered
        );
        assert_eq!(
            keys.open(&sealed[..10], &chain, "s", "a.cps"),
            Err(Failure::Short)
        );
        assert_eq!(
            keys.open(&[7; 100], &chain, "s", "a.cps"),
            Err(Failure::NotOurs)
        );
    }

    /// `namesComeFromThePhraseAndSayNothing`.
    #[test]
    fn names_come_from_the_key_and_say_nothing() {
        let entropy = random::<32>();
        let (a, b, c) = (
            SyncKeys::new(&entropy),
            SyncKeys::new(&entropy),
            SyncKeys::new(&random::<32>()),
        );
        assert!(a.chain() == b.chain() && a.scope("main") == b.scope("main"));
        assert!(a.chain() != c.chain() && a.chain() != a.scope("main"));
        assert!(is_tag(&a.chain()) && is_tag(&a.scope("main")));
        assert!(fresh_name().ends_with(".cps") && fresh_name() != fresh_name());
        assert_eq!(base32(b"foobar"), "mzxw6ytboi"); // RFC 4648 §10
        assert_eq!(fresh_device().len(), 12);
    }
}
