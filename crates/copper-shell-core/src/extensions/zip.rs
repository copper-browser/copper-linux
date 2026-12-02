//! Unpacking an extension's zip into a folder (the Mac shells out to
//! `ditto -x -k`). Stored and deflated entries, as Chrome's packer writes;
//! nothing may land outside the folder, and the whole stays under a size
//! limit so a hostile archive can't fill the disk.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// Most an extension may unpack to.
const LIMIT: u64 = 512 * 1024 * 1024;

/// Unpack `zip` into `into` (made if need be). `Err` with a word on why.
pub fn unpack(zip: &[u8], into: &Path) -> Result<(), String> {
    let eocd = find_eocd(zip).ok_or("no end of central directory")?;
    let count = u16_at(zip, eocd + 10)? as usize;
    let mut at = u32_at(zip, eocd + 16)? as usize;
    if u32_at(zip, eocd + 12)? == u32::MAX || at == u32::MAX as usize {
        return Err("zip64 isn't supported".into());
    }
    let mut total = 0u64;
    for _ in 0..count {
        if u32_at(zip, at)? != 0x0201_4b50 {
            return Err("bad central directory".into());
        }
        let method = u16_at(zip, at + 10)?;
        let packed = u32_at(zip, at + 20)? as usize;
        let size = u32_at(zip, at + 24)? as u64;
        let name_len = u16_at(zip, at + 28)? as usize;
        let extra_len = u16_at(zip, at + 30)? as usize;
        let comment_len = u16_at(zip, at + 32)? as usize;
        let local = u32_at(zip, at + 42)? as usize;
        let name = zip
            .get(at + 46..at + 46 + name_len)
            .ok_or("name past the end")?;
        at += 46 + name_len + extra_len + comment_len;

        let name = String::from_utf8_lossy(name).replace('\\', "/");
        let rel = safe(&name).ok_or_else(|| format!("unsafe name {name:?}"))?;
        let dest = into.join(&rel);
        if name.ends_with('/') {
            fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
            continue;
        }
        total += size;
        if total > LIMIT {
            return Err("too big".into());
        }
        if u32_at(zip, local)? != 0x0403_4b50 {
            return Err("bad local header".into());
        }
        let start =
            local + 30 + u16_at(zip, local + 26)? as usize + u16_at(zip, local + 28)? as usize;
        let data = zip
            .get(start..start.checked_add(packed).ok_or("too big")?)
            .ok_or("data past the end")?;
        let bytes = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size as usize)
                .map_err(|e| format!("{name}: {e:?}"))?,
            m => return Err(format!("{name}: compression {m} isn't supported")),
        };
        if bytes.len() as u64 != size {
            return Err(format!("{name}: wrong size"));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&dest, bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A relative path with only normal parts, or `None`.
fn safe(name: &str) -> Option<PathBuf> {
    let p = Path::new(name.trim_end_matches('/'));
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            // `C:` survives on Unix as a normal part; refuse it everywhere.
            Component::Normal(s) if !s.to_string_lossy().contains(':') => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn find_eocd(zip: &[u8]) -> Option<usize> {
    if zip.len() < 22 {
        return None;
    }
    let floor = zip.len().saturating_sub(22 + 0xffff);
    (floor..=zip.len() - 22)
        .rev()
        .find(|&i| zip[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| "short zip".into())
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "short zip".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_the_store_crx() {
        let v = super::super::crx::verified(
            super::super::crx::tests::CRX3,
            super::super::crx::tests::ID.trim(),
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        unpack(&v.zip, dir.path()).unwrap();
        let manifest = fs::read_to_string(dir.path().join("manifest.json")).unwrap();
        assert!(manifest.contains("\"version\":\"1.2.3\""));
        assert_eq!(
            fs::read_to_string(dir.path().join("lib/a.js")).unwrap(),
            "console.log(1)"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("plain.txt")).unwrap(),
            "stored"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("popup.html"))
                .unwrap()
                .len(),
            "<p>popup</p>".len() * 50
        );
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        assert_eq!(safe("a/b.js"), Some(PathBuf::from("a/b.js")));
        assert_eq!(safe("./a"), Some(PathBuf::from("a")));
        assert_eq!(safe("../evil"), None);
        assert_eq!(safe("a/../../evil"), None);
        assert_eq!(safe("/etc/passwd"), None);
        assert_eq!(safe("C:/Windows/x"), None);
        assert_eq!(safe(""), None);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        assert!(unpack(b"", dir.path()).is_err());
        assert!(unpack(b"PK\x05\x06garbagegarbagegarbage", dir.path()).is_err());
        let mut eocd = vec![0u8; 22];
        eocd[..4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        eocd[10] = 5; // five entries, none there
        assert!(unpack(&eocd, dir.path()).is_err());
    }
}
