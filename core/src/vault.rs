//! Hosts, keys, passwords and panels, encrypted in one file.
//!
//! The file is sealed with a random key. That key lives in the key store of the system (Keychain, Credential
//! Manager, Secret Service) or, with a master password, wrapped by that password inside the file.

use crate::error::{Error, Result, err, fail};
use crate::util::{lock, random};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Host {
    pub id: String,
    pub name: String,
    pub group: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    /// Id of a key in the vault.
    pub key: Option<String>,
    /// Another host that the connection goes through.
    pub jump: Option<String>,
    /// Typed into the shell after connecting.
    pub startup: String,
    pub favorite: bool,
    pub used: u64,
    /// Set for virtual machines of a panel. Their address comes from there each time.
    pub link: Option<Link>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub panel: String,
    pub vm: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Key {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// OpenSSH format, encrypted if it was when it was added.
    pub private: String,
    pub public: String,
    pub fingerprint: String,
    pub passphrase: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub command: String,
}
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForwardKind {
    #[default]
    Local,
    Remote,
    Dynamic,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Forward {
    pub id: String,
    pub name: String,
    pub kind: ForwardKind,
    pub host: String,
    pub bind_address: String,
    pub bind_port: u16,
    pub address: String,
    pub port: u16,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub host: String,
    pub kind: String,
    pub key: String,
    pub fingerprint: String,
    pub added: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Panel {
    pub id: String,
    pub name: String,
    pub url: String,
    pub user: String,
    pub token: String,
    /// Id of the key in the panel, so it can be deleted there when the panel is removed here.
    pub key_id: Option<String>,
    /// PEM of the authority that signed the certificate of a panel without a public one.
    pub ca: Option<String>,
    /// SHA-256 of a certificate that the person accepted.
    pub pin: Option<String>,
}
/// A device of the same person. All of them hold the same data and tell each other about changes.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Device {
    /// Its public key. Only who holds the private one can speak as this device.
    pub id: String,
    pub name: String,
    pub os: String,
    /// Where it could be reached last
    pub addresses: Vec<String>,
    pub added: u64,
}
/// What only this device knows about itself. Never leaves it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Me {
    pub seed: String,
    pub name: String,
    pub port: u16,
    /// Do not ask the router to open a port.
    pub quiet: bool,
    pub minecraft: Option<crate::microsoft::Account>,
    /// What wraps the key of the vault, by its place in the file. With it, the key can change without asking for
    /// the password and every security key again.
    pub wraps: BTreeMap<String, String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Data {
    pub hosts: Vec<Host>,
    pub keys: Vec<Key>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<Forward>,
    pub known: Vec<Known>,
    pub panels: Vec<Panel>,
    pub devices: Vec<Device>,
    /// When and by whom each thing was changed last, also for deleted ones. See [`crate::sync`].
    pub stamps: BTreeMap<String, crate::sync::Stamp>,
    pub me: Me,
}

/// Where the key of the vault is kept outside of the file.
pub trait KeyStore: Send + Sync {
    fn get(&self) -> Result<Option<String>>;
    fn set(&self, v: &str) -> Result<()>;
    fn remove(&self) -> Result<()>;
}
/// The key store of the operating system. On Android the app brings its own, see `app/src/phone.rs`.
#[cfg(not(target_os = "android"))]
pub struct SystemStore(pub String);
#[cfg(not(target_os = "android"))]
impl SystemStore {
    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new("Airlink Desktop", &self.0).map_err(|e| fail("no_key_store", e))
    }
}
#[cfg(not(target_os = "android"))]
impl KeyStore for SystemStore {
    fn get(&self) -> Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(fail("no_key_store", e)),
        }
    }
    fn set(&self, v: &str) -> Result<()> {
        self.entry()?.set_password(v).map_err(|e| fail("no_key_store", e))
    }
    fn remove(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(fail("no_key_store", e)),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Lock {
    salt: String,
    memory: u32,
    rounds: u32,
    nonce: String,
    key: String,
}
/// A security key that opens the vault too, see [`crate::fido`].
#[derive(Serialize, Deserialize, Clone)]
struct Token {
    id: String,
    name: String,
    /// Which key inside of the security key it is
    credential: String,
    /// The security key turns this into the secret that wraps the key. The same for all, so that any can be asked.
    salt: String,
    nonce: String,
    key: String,
}
#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    /// Present with a master password.
    lock: Option<Lock>,
    /// Only together with a master password, for the day when the security key is lost
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tokens: Vec<Token>,
    nonce: String,
    data: String,
}
#[derive(Clone)]
struct Open {
    key: Zeroizing<[u8; 32]>,
    lock: Option<Lock>,
    tokens: Vec<Token>,
    data: Data,
}
/// The name of the master password in [`Me::wraps`]
const PASSWORD: &str = "password";
impl Open {
    /// Gives the data a new key. Whoever could open it before and is not in the file any more, cannot from now on.
    fn renew(&mut self) -> Result<()> {
        let key = Zeroizing::new(random::<32>());
        let wraps = &self.data.me.wraps;
        let again = |name: &str| {
            let k = wraps.get(name).and_then(|w| B64.decode(w).ok()).and_then(|w| w.try_into().ok());
            seal(&Zeroizing::new(k.ok_or_else(|| err("vault_damaged"))?), WRAP, &*key)
        };
        if let Some(l) = &mut self.lock {
            (l.nonce, l.key) = again(PASSWORD)?;
        }
        for t in &mut self.tokens {
            (t.nonce, t.key) = again(&t.id)?;
        }
        self.key = key;
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// There is no vault and no key store, so a master password is needed.
    New,
    Locked,
    Open,
    /// The key store no longer has the key of this file.
    Lost,
    /// The key store does not answer at the moment, for example because the person closed its window.
    Closed,
}
pub struct Vault {
    path: PathBuf,
    store: Box<dyn KeyStore>,
    open: Mutex<Option<Open>>,
    /// Counts up with every change that other devices should hear about.
    pub changes: tokio::sync::watch::Sender<u64>,
}

pub(crate) fn seal(key: &[u8; 32], about: &[u8], data: &[u8]) -> Result<(String, String)> {
    let nonce = random::<24>();
    let c = XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: data, aad: about })
        .map_err(|_| err("vault_damaged"))?;
    Ok((B64.encode(nonce), B64.encode(c)))
}
fn unseal(key: &[u8; 32], about: &[u8], nonce: &str, data: &str) -> Result<Zeroizing<Vec<u8>>> {
    let bad = || err("vault_damaged");
    let nonce: [u8; 24] = B64.decode(nonce).ok().and_then(|n| n.try_into().ok()).ok_or_else(bad)?;
    let data = B64.decode(data).map_err(|_| bad())?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(&XNonce::from(nonce), Payload { msg: &data, aad: about })
        .map(Zeroizing::new)
        .map_err(|_| bad())
}
const DATA: &[u8] = b"airlink vault data 1";
const WRAP: &[u8] = b"airlink vault key 1";
fn derive(password: &str, l: &Lock) -> Result<Zeroizing<[u8; 32]>> {
    // Values from the file are limited, so a changed file cannot take all memory.
    if !(8_192..=1_048_576).contains(&l.memory) || !(1..=20).contains(&l.rounds) {
        return Err(err("vault_damaged"));
    }
    let p = argon2::Params::new(l.memory, l.rounds, 1, Some(32)).map_err(|e| fail("vault_damaged", e))?;
    let salt = B64.decode(&l.salt).map_err(|_| err("vault_damaged"))?;
    let mut out = Zeroizing::new([0; 32]);
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, p)
        .hash_password_into(password.as_bytes(), &salt, &mut out[..])
        .map_err(|e| fail("vault_damaged", e))?;
    Ok(out)
}
/// Also returns what the password became.
fn wrap(password: &str, key: &[u8; 32]) -> Result<(Lock, String)> {
    if password.chars().count() < 8 {
        return Err(err("password_too_short"));
    }
    let mut l = Lock {
        salt: B64.encode(random::<16>()),
        memory: 65_536,
        rounds: 3,
        nonce: String::new(),
        key: String::new(),
    };
    let own = derive(password, &l)?;
    (l.nonce, l.key) = seal(&own, WRAP, key)?;
    Ok((l, B64.encode(&own[..])))
}

impl Vault {
    pub fn new(path: PathBuf, store: Box<dyn KeyStore>) -> Self {
        Self { path, store, open: Mutex::new(None), changes: Default::default() }
    }
    fn file(&self) -> Result<Option<File>> {
        match std::fs::read(&self.path) {
            Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| fail("vault_damaged", e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub fn has_password(&self) -> bool {
        lock(&self.open).as_ref().is_some_and(|o| o.lock.is_some())
    }
    /// Opens the vault without a question where that is possible.
    pub fn start(&self) -> Result<Status> {
        let mut open = lock(&self.open);
        if open.is_some() {
            return Ok(Status::Open);
        }
        let Some(f) = self.file()? else {
            let key = Zeroizing::new(random::<32>());
            // Read back, because some key stores accept everything and keep nothing.
            let kept = self.store.set(&B64.encode(&key[..])).is_ok()
                && matches!(self.store.get(), Ok(Some(v)) if v == B64.encode(&key[..]));
            if !kept {
                return Ok(Status::New);
            }
            let o = Open { key, lock: None, tokens: vec![], data: Data::default() };
            self.save(&o)?;
            *open = Some(o);
            return Ok(Status::Open);
        };
        if f.lock.is_some() {
            return Ok(Status::Locked);
        }
        let key = match self.store.get() {
            Ok(Some(k)) => k,
            Ok(None) => return Ok(Status::Lost),
            Err(_) => return Ok(Status::Closed),
        };
        let Some(key) = B64.decode(key).ok().and_then(|k| <[u8; 32]>::try_from(k).ok()) else {
            return Ok(Status::Lost);
        };
        *open = Some(Self::decode(&f, Zeroizing::new(key))?);
        Ok(Status::Open)
    }
    fn decode(f: &File, key: Zeroizing<[u8; 32]>) -> Result<Open> {
        if f.version != 1 {
            return Err(err("vault_newer"));
        }
        let data = serde_json::from_slice(&unseal(&key, DATA, &f.nonce, &f.data)?)?;
        Ok(Open { key, lock: f.lock.clone(), tokens: f.tokens.clone(), data })
    }
    /// The first start on a computer without a key store.
    pub fn create(&self, password: &str) -> Result<()> {
        let mut open = lock(&self.open);
        if self.file()?.is_some() {
            return Err(err("vault_exists"));
        }
        let key = Zeroizing::new(random::<32>());
        let (l, own) = wrap(password, &key)?;
        let mut o = Open { lock: Some(l), key, tokens: vec![], data: Data::default() };
        o.data.me.wraps.insert(PASSWORD.into(), own);
        self.save(&o)?;
        *open = Some(o);
        Ok(())
    }
    pub fn unlock(&self, password: &str) -> Result<()> {
        let f = self.file()?.ok_or_else(|| err("vault_missing"))?;
        let l = f.lock.as_ref().ok_or_else(|| err("vault_missing"))?;
        let own = derive(password, l)?;
        let key = unseal(&own, WRAP, &l.nonce, &l.key).map_err(|_| err("wrong_password"))?;
        let mut o = Self::unwrapped(&f, &key)?;
        // Vaults from before there were security keys do not have it yet.
        o.data.me.wraps.insert(PASSWORD.into(), B64.encode(&own[..]));
        *lock(&self.open) = Some(o);
        Ok(())
    }
    fn unwrapped(f: &File, key: &[u8]) -> Result<Open> {
        Self::decode(f, Zeroizing::new(key.try_into().map_err(|_| err("vault_damaged"))?))
    }

    // ── Security keys ─────────────────────────────────────────────────────────
    /// Whether the locked file can be opened with one.
    pub fn has_tokens(&self) -> bool {
        self.file().ok().flatten().is_some_and(|f| !f.tokens.is_empty())
    }
    /// Id and name of each, of the open vault
    pub fn tokens(&self) -> Vec<serde_json::Value> {
        let open = lock(&self.open);
        let all = open.iter().flat_map(|o| &o.tokens);
        all.map(|t| serde_json::json!({ "id": t.id, "name": t.name })).collect()
    }
    fn known(tokens: &[Token]) -> Result<([u8; 32], Vec<Vec<u8>>)> {
        let bad = || err("vault_damaged");
        let salt = match tokens.first() {
            None => random::<32>(),
            Some(t) => B64.decode(&t.salt).ok().and_then(|s| s.try_into().ok()).ok_or_else(bad)?,
        };
        let ids =
            tokens.iter().map(|t| B64.decode(&t.credential).map_err(|_| bad())).collect::<Result<_>>()?;
        Ok((salt, ids))
    }
    /// What a new security key is asked for, and those that are already there
    pub fn token_salt(&self) -> Result<([u8; 32], Vec<Vec<u8>>)> {
        let open = lock(&self.open);
        let o = open.as_ref().ok_or_else(|| err("vault_locked"))?;
        if o.lock.is_none() {
            return Err(err("no_master_password"));
        }
        Self::known(&o.tokens)
    }
    /// The same for a vault that is still locked
    pub fn tokens_there(&self) -> Result<([u8; 32], Vec<Vec<u8>>)> {
        let f = self.file()?.filter(|f| !f.tokens.is_empty()).ok_or_else(|| err("vault_missing"))?;
        Self::known(&f.tokens)
    }
    pub fn add_token(
        &self,
        name: &str,
        credential: Vec<u8>,
        salt: [u8; 32],
        secret: Zeroizing<[u8; 32]>,
    ) -> Result<()> {
        self.alter(|o| {
            // Both may have changed while the person looked for the security key.
            if o.lock.is_none() {
                return Err(err("no_master_password"));
            }
            if o.tokens.first().is_some_and(|t| t.salt != B64.encode(salt)) {
                return Err(err("token"));
            }
            let (nonce, key) = seal(&secret, WRAP, &*o.key)?;
            let id = crate::util::id();
            o.data.me.wraps.insert(id.clone(), B64.encode(&secret[..]));
            let (credential, salt) = (B64.encode(credential), B64.encode(salt));
            o.tokens.push(Token { id, name: name.into(), credential, salt, nonce, key });
            Ok(())
        })
    }
    pub fn remove_token(&self, id: &str) -> Result<()> {
        self.alter(|o| {
            o.tokens.retain(|t| t.id != id);
            o.data.me.wraps.remove(id);
            o.renew()
        })
    }
    pub fn unlock_with_token(&self, credential: &[u8], secret: &[u8; 32]) -> Result<()> {
        let f = self.file()?.ok_or_else(|| err("vault_missing"))?;
        let credential = B64.encode(credential);
        let t = f.tokens.iter().find(|t| t.credential == credential).ok_or_else(|| err("token_other"))?;
        let key = unseal(secret, WRAP, &t.nonce, &t.key).map_err(|_| err("token_other"))?;
        *lock(&self.open) = Some(Self::unwrapped(&f, &key)?);
        Ok(())
    }
    /// Changes how the vault opens. Like [`Self::change`], nothing counts before it is on the disk.
    fn alter(&self, f: impl FnOnce(&mut Open) -> Result<()>) -> Result<()> {
        let mut open = lock(&self.open);
        let o = open.as_mut().ok_or_else(|| err("vault_locked"))?;
        let mut next = o.clone();
        f(&mut next)?;
        self.save(&next)?;
        *o = next;
        Ok(())
    }

    /// Sets, changes or removes the master password. The data gets a new key each time.
    pub fn set_password(&self, password: Option<&str>) -> Result<()> {
        let mut open = lock(&self.open);
        let o = open.as_mut().ok_or_else(|| err("vault_locked"))?;
        let mut next = o.clone();
        match password {
            Some(p) => {
                let (l, own) = wrap(p, &o.key)?;
                next.lock = Some(l);
                next.data.me.wraps.insert(PASSWORD.into(), own);
                next.renew()?;
            }
            None => {
                // Then everybody at this computer can open it, so a security key would only pretend to protect it.
                (next.lock, next.tokens, next.data.me.wraps) = Default::default();
                next.renew()?;
                let text = B64.encode(&next.key[..]);
                self.store.set(&text)?;
                if self.store.get()?.as_deref() != Some(text.as_str()) {
                    return Err(err("no_key_store"));
                }
            }
        }
        if let Err(e) = self.save(&next) {
            if o.lock.is_none() {
                self.store.set(&B64.encode(&o.key[..]))?;
            }
            return Err(e);
        }
        *o = next;
        if password.is_some() {
            let _ = self.store.remove();
        }
        Ok(())
    }
    /// Forgets the open data. Only useful with a master password.
    pub fn close(&self) -> Result<()> {
        let mut open = lock(&self.open);
        if open.as_ref().is_some_and(|o| o.lock.is_none()) {
            return Err(err("no_master_password"));
        }
        *open = None;
        Ok(())
    }
    /// Puts a file that cannot be opened aside and begins again.
    pub fn reset(&self) -> Result<Status> {
        *lock(&self.open) = None;
        if self.path.exists() {
            std::fs::rename(&self.path, self.path.with_extension(format!("old-{}", crate::util::now())))?;
        }
        self.start()
    }
    fn save(&self, o: &Open) -> Result<()> {
        let text = Zeroizing::new(serde_json::to_vec(&o.data)?);
        let (nonce, data) = seal(&o.key, DATA, &text)?;
        let f = serde_json::to_vec(&File {
            version: 1,
            lock: o.lock.clone(),
            tokens: o.tokens.clone(),
            nonce,
            data,
        })?;
        write_private(&self.path, &f)
    }
    pub fn read<T>(&self, f: impl FnOnce(&Data) -> T) -> Result<T> {
        lock(&self.open).as_ref().map(|o| f(&o.data)).ok_or_else(|| err("vault_locked"))
    }
    /// Changes are only kept in memory once they are on the disk.
    pub fn change<T>(&self, f: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let mut open = lock(&self.open);
        let o = open.as_mut().ok_or_else(|| err("vault_locked"))?;
        let old = o.data.clone();
        let r = f(&mut o.data).and_then(|r| {
            let shared = crate::sync::stamp(&old, &mut o.data);
            self.save(o).map(|()| (r, shared))
        });
        if r.is_err() {
            o.data = old;
        }
        let (r, shared) = r?;
        drop(open);
        if shared {
            self.changes.send_modify(|n| *n += 1);
        }
        Ok(r)
    }
    /// Takes over what another device knows better. Returns what changed here.
    pub fn merge(&self, theirs: crate::sync::Items) -> Result<Vec<String>> {
        let mut open = lock(&self.open);
        let o = open.as_mut().ok_or_else(|| err("vault_locked"))?;
        let old = o.data.clone();
        let changed = crate::sync::merge(&mut o.data, theirs);
        if changed.is_empty() {
            return Ok(changed);
        }
        if let Err(e) = self.save(o) {
            o.data = old;
            return Err(e);
        }
        drop(open);
        self.changes.send_modify(|n| *n += 1);
        Ok(changed)
    }
    pub fn host(&self, id: &str) -> Result<Host> {
        self.read(|d| d.hosts.iter().find(|h| h.id == id).cloned())?.ok_or_else(|| err("host_missing"))
    }
    pub fn panel(&self, id: &str) -> Result<Panel> {
        self.read(|d| d.panels.iter().find(|p| p.id == id).cloned())?.ok_or_else(|| err("panel_missing"))
    }
}
/// Replaces a file in one step. Only this user can read it.
pub fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| err("io"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("tmp-{}", hex::encode(random::<4>())));
    let write = || -> Result<(), Error> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        Ok(std::fs::rename(&tmp, path)?)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::Arc;
    #[derive(Default, Clone)]
    pub struct Memory(pub Arc<Mutex<Option<String>>>, pub bool);
    impl KeyStore for Memory {
        fn get(&self) -> Result<Option<String>> {
            if self.1 { Err(err("no_key_store")) } else { Ok(lock(&self.0).clone()) }
        }
        fn set(&self, v: &str) -> Result<()> {
            if self.1 {
                return Err(err("no_key_store"));
            }
            *lock(&self.0) = Some(v.into());
            Ok(())
        }
        fn remove(&self) -> Result<()> {
            *lock(&self.0) = None;
            Ok(())
        }
    }
    fn add(v: &Vault, name: &str) {
        let h = Host { id: name.into(), password: Some("hunter2-secret".into()), ..Default::default() };
        v.change(|d| {
            d.hosts.push(h);
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn key_store() {
        let dir = tempfile::tempdir().unwrap();
        let (path, store) = (dir.path().join("vault.json"), Memory::default());
        let v = Vault::new(path.clone(), Box::new(store.clone()));
        assert_eq!(v.start().unwrap(), Status::Open);
        add(&v, "one");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("hunter2") && !text.contains("one"));
        let again = Vault::new(path.clone(), Box::new(store.clone()));
        assert_eq!(again.start().unwrap(), Status::Open);
        assert_eq!(again.host("one").unwrap().password.as_deref(), Some("hunter2-secret"));
        // The key is gone: nothing is overwritten.
        store.remove().unwrap();
        let lost = Vault::new(path.clone(), Box::new(store.clone()));
        assert_eq!(lost.start().unwrap(), Status::Lost);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert_eq!(lost.reset().unwrap(), Status::Open);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    #[test]
    fn master_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.json");
        let v = Vault::new(path.clone(), Box::new(Memory(Default::default(), true)));
        assert_eq!(v.start().unwrap(), Status::New);
        assert!(v.create("short").unwrap_err().is("password_too_short"));
        v.create("correct horse").unwrap();
        add(&v, "one");
        v.close().unwrap();
        assert!(v.host("one").is_err_and(|e| e.is("vault_locked")));
        assert!(v.unlock("wrong horse").unwrap_err().is("wrong_password"));
        v.unlock("correct horse").unwrap();
        v.set_password(Some("another horse")).unwrap();
        let again = Vault::new(path, Box::new(Memory(Default::default(), true)));
        assert_eq!(again.start().unwrap(), Status::Locked);
        assert!(again.unlock("correct horse").is_err());
        again.unlock("another horse").unwrap();
        assert!(again.host("one").is_ok());
        assert!(again.set_password(None).unwrap_err().is("no_key_store"));
    }
    #[test]
    fn password_moves_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let v = Vault::new(dir.path().join("v.json"), Box::new(store.clone()));
        v.start().unwrap();
        v.set_password(Some("correct horse")).unwrap();
        assert!(lock(&store.0).is_none());
        v.set_password(None).unwrap();
        assert!(lock(&store.0).is_some());
        assert!(v.close().unwrap_err().is("no_master_password"));
    }
    #[test]
    fn damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let (path, store) = (dir.path().join("v.json"), Memory::default());
        Vault::new(path.clone(), Box::new(store.clone())).start().unwrap();
        let mut f: File = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        f.data = B64.encode(b"something else");
        std::fs::write(&path, serde_json::to_vec(&f).unwrap()).unwrap();
        assert!(Vault::new(path, Box::new(store)).start().unwrap_err().is("vault_damaged"));
    }
}
