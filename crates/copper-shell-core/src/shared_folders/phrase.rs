//! The 24 words (Mac: `FolderSync/FolderSyncPhrase.swift`): BIP-39 English
//! for 256 bits and an 8-bit checksum (the first byte of the entropy's
//! SHA-256). Reading is lenient: case, punctuation, the kit's numbering
//! ("1. abandon") and a word's first four letters are all taken.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Words in a phrase.
pub const COUNT: usize = 24;

/// The BIP-39 English list (`SyncWordlist.english`), 2048 words.
pub fn words() -> &'static [&'static str] {
    static WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| include_str!("english.txt").split_whitespace().collect())
}

/// Word → its place in the list.
type Index = HashMap<&'static str, usize>;

/// Every word, and every word's first four letters.
fn index() -> &'static (Index, Index) {
    static INDEX: OnceLock<(Index, Index)> = OnceLock::new();
    INDEX.get_or_init(|| {
        let all = words();
        let exact = all.iter().enumerate().map(|(i, w)| (*w, i)).collect();
        let mut prefixes = HashMap::new();
        for (i, w) in all.iter().enumerate() {
            prefixes.entry(&w[..w.len().min(4)]).or_insert(i);
        }
        (exact, prefixes)
    })
}

/// What is wrong with a phrase (`SyncPhrase.Problem`), in the Mac's words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("Recovery phrase must be exactly 24 words.")]
    Count(usize),
    #[error("“{0}” is not a valid recovery phrase word.")]
    Word(String),
    #[error("This recovery phrase is not valid. Please check for typos.")]
    Checksum,
}

fn checksum(entropy: &[u8; 32]) -> u8 {
    Sha256::digest(entropy)[0]
}

/// 32 bytes as their 24 words.
pub fn words_for(entropy: &[u8; 32]) -> Vec<String> {
    let mut bytes = entropy.to_vec();
    bytes.push(checksum(entropy));
    let bit = |i: usize| (bytes[i / 8] >> (7 - i % 8)) & 1;
    (0..COUNT)
        .map(|n| {
            let value = (0..11).fold(0usize, |v, b| (v << 1) | usize::from(bit(n * 11 + b)));
            words()[value].to_string()
        })
        .collect()
}

/// The words typed, as they will be read: lower case, anything but ASCII
/// letters dropped.
pub fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// The list word a typed one stands for: itself, or the one word that
/// begins with its first four letters.
pub fn word(token: &str) -> Option<usize> {
    let (exact, prefixes) = index();
    if let Some(at) = exact.get(token) {
        return Some(*at);
    }
    let at = *prefixes.get(token.get(..4)?)?;
    words()[at].starts_with(token).then_some(at)
}

/// The entropy a phrase stands for, or what is wrong with it.
pub fn entropy(text: &str) -> Result<[u8; 32], Problem> {
    let typed = tokens(text);
    if typed.len() != COUNT {
        return Err(Problem::Count(typed.len()));
    }
    let mut bytes = [0u8; 33];
    for (n, token) in typed.iter().enumerate() {
        let value = word(token).ok_or_else(|| Problem::Word(token.clone()))?;
        for b in 0..11 {
            if (value >> (10 - b)) & 1 == 1 {
                let i = n * 11 + b;
                bytes[i / 8] |= 0x80 >> (i % 8);
            }
        }
    }
    let entropy: [u8; 32] = bytes[..32].try_into().expect("32 bytes");
    if checksum(&entropy) != bytes[32] {
        return Err(Problem::Checksum);
    }
    Ok(entropy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_folders::crypto::random;

    fn hex32(text: &str) -> [u8; 32] {
        std::array::from_fn(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
    }

    /// `wordlistIsBIP39English`.
    #[test]
    fn wordlist_is_bip39_english() {
        assert_eq!(words().len(), 2048);
        let set: std::collections::HashSet<_> = words().iter().collect();
        assert_eq!(set.len(), 2048);
        let digest = Sha256::digest(format!("{}\n", words().join("\n")).as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
        );
    }

    /// `phraseMatchesReferenceVectors`: Trezor's 256-bit BIP-39 vectors.
    #[test]
    fn phrase_matches_reference_vectors() {
        let vectors = [
            (
                "0000000000000000000000000000000000000000000000000000000000000000",
                "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art",
            ),
            (
                "7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f",
                "legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth title",
            ),
            (
                "8080808080808080808080808080808080808080808080808080808080808080",
                "letter advice cage absurd amount doctor acoustic avoid letter advice cage absurd amount doctor acoustic avoid letter advice cage absurd amount doctor acoustic bless",
            ),
            (
                "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
                "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote",
            ),
        ];
        for (e, phrase) in vectors {
            assert_eq!(words_for(&hex32(e)).join(" "), phrase);
            assert_eq!(entropy(phrase), Ok(hex32(e)));
        }
    }

    /// `phraseReadsLeniently`.
    #[test]
    fn phrase_reads_leniently() {
        let e = random::<32>();
        let w = words_for(&e);
        let numbered: Vec<String> = w
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{}. {}", i + 1, w.to_uppercase()))
            .collect();
        assert_eq!(entropy(&numbered.join("\n")), Ok(e));
        let short: Vec<&str> = w.iter().map(|w| &w[..w.len().min(4)]).collect();
        assert_eq!(entropy(&short.join(", ")), Ok(e));
    }

    /// `phraseRefusesWhatIsWrong`.
    #[test]
    fn phrase_refuses_what_is_wrong() {
        let w = words_for(&random::<32>());
        assert_eq!(entropy(&w[..23].join(" ")), Err(Problem::Count(23)));
        let mut bad = w[..23].to_vec();
        bad.push("qwerty".into());
        assert_eq!(entropy(&bad.join(" ")), Err(Problem::Word("qwerty".into())));
        let mut caught = 0;
        for i in 0..8 {
            let mut swapped = w.clone();
            swapped.swap(i, 23 - i);
            if swapped == w {
                continue;
            }
            if entropy(&swapped.join(" ")).is_err() {
                caught += 1;
            }
        }
        assert!(caught >= 5);
    }
}
