//! A one-time import of the person's own hosts from a Termius installation on the same computer.
//!
//! Termius keeps its data in a Chromium IndexedDB (a LevelDB directory) and encrypts the sensitive fields with a
//! key that lives in the key store of the system. Everything here only ever reads, on a copy, and never changes
//! anything of Termius. Nothing of this leaves the computer.
//!
//! The on-disk format of Termius is not documented and changes between versions, so [`scan`] first reports what it
//! finds. The real mapping is built on top of that.

#![cfg(not(target_os = "android"))]

use crate::error::{Result, fail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::{Key, Nonce, XSalsa20Poly1305};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where Termius keeps its data, newest install kinds first.
fn app_dirs() -> Vec<PathBuf> {
    let mut out = vec![];
    if let Some(home) = dirs::home_dir() {
        // Snap on Linux keeps its own copy.
        out.push(home.join("snap/termius-app/current/.config/Termius"));
    }
    if let Some(config) = dirs::config_dir() {
        out.push(config.join("Termius"));
    }
    // macOS keeps application support apart from the config dir.
    if let Some(data) = dirs::data_dir() {
        out.push(data.join("Termius"));
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

/// Whether a Termius installation is on this computer, to suggest the import.
pub fn present() -> bool {
    !app_dirs().is_empty()
}

/// The LevelDB folder of the IndexedDB inside a Termius data folder, if there is one.
fn leveldb_dir(app: &Path) -> Option<PathBuf> {
    let idb = app.join("IndexedDB");
    std::fs::read_dir(&idb)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_dir() && p.extension().is_some_and(|x| x == "leveldb"))
}

/// The key that Termius uses, from the key store of the system. It is tried under the names that the different
/// installs use. A 32-byte key, base64 behind the entry.
#[cfg(not(target_os = "android"))]
fn local_key() -> Option<[u8; 32]> {
    // service, account
    const NAMES: [(&str, &str); 4] = [
        ("Termius", "localKey"),
        ("termius-app", "localKey"),
        ("Termius Key", "localKey"),
        ("Termius", "Termius"),
    ];
    for (service, account) in NAMES {
        let Ok(entry) = keyring::Entry::new(service, account) else { continue };
        let Ok(secret) = entry.get_password() else { continue };
        let raw = B64.decode(secret.trim()).unwrap_or_else(|_| secret.into_bytes());
        if let Ok(k) = <[u8; 32]>::try_from(raw.as_slice()) {
            return Some(k);
        }
    }
    None
}

/// Takes apart one encrypted value of Termius: a version header, a 24-byte nonce, then the sealed bytes, all in
/// base64. Nothing if it is not such a value or the key does not fit.
fn open_value(key: &[u8; 32], text: &str) -> Option<Vec<u8>> {
    let raw = B64.decode(text.trim()).ok()?;
    // Two bytes say which version made it. Only one has ever been seen.
    let body = raw.strip_prefix(&[0x04, 0x01]).or_else(|| raw.strip_prefix(&[0x04, 0x02]))?;
    let (nonce, sealed) = body.split_at_checked(24)?;
    let cipher = XSalsa20Poly1305::new(Key::from_slice(key));
    cipher.decrypt(Nonce::from_slice(nonce), sealed).ok()
}

/// Opens Termius' LevelDB without disturbing it: on a copy, so a running Termius is never in the way and its own
/// files are never touched. The copy is removed afterwards.
fn read_records(db: &Path) -> Result<Vec<Vec<u8>>> {
    let tmp = std::env::temp_dir().join(format!("airlink-termius-{}", crate::util::now()));
    copy_dir(db, &tmp).map_err(|e| fail("termius_unreadable", e))?;
    let out = scan_copy(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

/// A comparator with the name that Chromium's IndexedDB uses, so the database opens. The order itself does not
/// matter here, because every entry is read.
#[derive(Clone)]
struct IdbCmp;
impl rusty_leveldb::Cmp for IdbCmp {
    fn cmp(&self, a: &[u8], b: &[u8]) -> std::cmp::Ordering {
        a.cmp(b)
    }
    fn id(&self) -> &'static str {
        "idb_cmp1"
    }
    fn find_shortest_sep(&self, a: &[u8], _: &[u8]) -> Vec<u8> {
        a.to_vec()
    }
    fn find_short_succ(&self, a: &[u8]) -> Vec<u8> {
        let mut v = a.to_vec();
        v.push(0xff);
        v
    }
}

fn scan_copy(dir: &Path) -> Result<Vec<Vec<u8>>> {
    use rusty_leveldb::{LdbIterator, Options};
    let opt =
        Options { create_if_missing: false, cmp: std::rc::Rc::new(Box::new(IdbCmp)), ..Options::default() };
    let mut db = rusty_leveldb::DB::open(dir, opt).map_err(|e| fail("termius_unreadable", e))?;
    let mut values = vec![];
    let mut it = db.new_iter().map_err(|e| fail("termius_unreadable", e))?;
    let (mut k, mut v) = (vec![], vec![]);
    while it.advance() {
        it.current(&mut k, &mut v);
        if !v.is_empty() {
            values.push(std::mem::take(&mut v));
        }
    }
    Ok(values)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            // The lock file of a running Termius cannot be copied on some systems; it is not needed.
            let _ = std::fs::copy(&src, &dst);
        }
    }
    Ok(())
}

/// Printable pieces of a value, to learn which fields Termius stores without reading their secret contents.
fn tokens(value: &[u8]) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for &b in value {
        if (0x20..0x7f).contains(&b) {
            cur.push(b as char);
        } else {
            if cur.len() >= 3 {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 3 {
        out.push(cur);
    }
    out
}

/// Looks like the name of a field, not like something a person typed: short, lower case, letters and underscores.
fn field_like(s: &str) -> bool {
    (2..=28).contains(&s.len())
        && s.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    /// Whether a Termius data folder was found at all
    pub found: bool,
    pub has_key: bool,
    pub db_opened: bool,
    pub records: usize,
    /// How many values held something that the key could open
    pub decrypted: usize,
    /// Field-like names that appear across the records. The schema, never the secret contents.
    pub fields: Vec<String>,
    pub error: Option<String>,
}

/// Reports what can be read of a Termius installation, so the import can be built on the real shape of the data.
/// Never returns a person's secrets, only how many there are and which fields exist.
pub fn scan() -> Result<Scan> {
    let Some(app) = app_dirs().into_iter().next() else {
        return Ok(Scan {
            found: false,
            has_key: false,
            db_opened: false,
            records: 0,
            decrypted: 0,
            fields: vec![],
            error: None,
        });
    };
    let key = local_key();
    let mut scan = Scan {
        found: true,
        has_key: key.is_some(),
        db_opened: false,
        records: 0,
        decrypted: 0,
        fields: vec![],
        error: None,
    };
    let Some(db) = leveldb_dir(&app) else {
        scan.error = Some("no_indexeddb".into());
        return Ok(scan);
    };
    let values = match read_records(&db) {
        Ok(v) => v,
        Err(e) => {
            scan.error = Some(e.code);
            return Ok(scan);
        }
    };
    scan.db_opened = true;
    scan.records = values.len();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for v in &values {
        for t in tokens(v) {
            if field_like(&t) {
                *counts.entry(t).or_default() += 1;
            } else if let Some(k) = key.as_ref()
                && open_value(k, &t).is_some()
            {
                scan.decrypted += 1;
            }
        }
    }
    // Fields that turn up again and again are part of the schema, not something a single person typed once.
    let threshold = (values.len() / 20).max(2);
    scan.fields = counts.into_iter().filter(|(_, n)| *n >= threshold).map(|(k, _)| k).take(60).collect();
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opens_a_value_it_knows() {
        let key = [7u8; 32];
        let nonce = [9u8; 24];
        let cipher = XSalsa20Poly1305::new(Key::from_slice(&key));
        let sealed = cipher.encrypt(Nonce::from_slice(&nonce), b"root@server".as_ref()).unwrap();
        let mut blob = vec![0x04, 0x01];
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&sealed);
        let text = B64.encode(&blob);
        assert_eq!(open_value(&key, &text).as_deref(), Some(b"root@server".as_ref()));
        // The wrong key opens nothing, and so does something that is not a value of Termius.
        assert_eq!(open_value(&[1u8; 32], &text), None);
        assert_eq!(open_value(&key, "not base64 at all !!!"), None);
    }
    #[test]
    fn keeps_only_field_like_tokens() {
        assert!(field_like("host_label"));
        assert!(field_like("address"));
        assert!(!field_like("Root Server 2024"));
        assert!(!field_like("a"));
    }
}
