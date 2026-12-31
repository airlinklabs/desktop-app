//! YubiKeys and other security keys (FIDO2): keys for SSH that never leave them, and opening the vault.
//!
//! [`Reader`] is what a system can do with a security key. Linux and macOS talk to it over USB ([`hid`]) and a phone
//! over NFC or USB, both in the words of [`ctap`]. Windows keeps programs away from it and does the talking itself
//! (`windows.rs`).

pub mod ctap;
pub mod hid;
#[cfg(windows)]
mod windows;

use crate::ask::{Asker, Field, Kind};
use crate::error::{Error, Result, err, fail};
use crate::util::lock;
use crate::vault::Key;
use russh::keys::PrivateKey;
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::private::{KeypairData, SkEcdsaSha2NistP256, SkEd25519};
use russh::keys::ssh_key::public;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Bits of what a security key confirms, the same in its answers and in keys of OpenSSH
pub const TOUCHED: u8 = 1;
pub const VERIFIED: u8 = 4;
/// What the keys of OpenSSH are made for
const SSH: &str = "ssh:";
pub const VAULT: &str = "airlink:vault";

/// Set when nobody waits for the security key any more.
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);
impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
struct StopLater(Stop);
impl Drop for StopLater {
    fn drop(&mut self) {
        self.0.set();
    }
}

/// A new key inside of the security key
#[derive(Clone, Default)]
pub struct Make {
    /// What it is for. A key only answers for the same one.
    pub rp: String,
    pub name: String,
    /// Ask for the PIN, not only for a touch.
    pub verify: bool,
    /// It has to give out secrets, see [`Get::salt`].
    pub secret: bool,
    /// Refuse a security key that holds one of these.
    pub not: Vec<Vec<u8>>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Public {
    Ed25519([u8; 32]),
    /// A point without compression
    P256([u8; 65]),
}
#[derive(Debug)]
pub struct Made {
    pub id: Vec<u8>,
    pub public: Public,
}
/// A signature of a key that was made before
#[derive(Clone, Default)]
pub struct Get {
    pub rp: String,
    pub ids: Vec<Vec<u8>>,
    /// What to sign
    pub data: Vec<u8>,
    pub verify: bool,
    /// Also ask for the secret that belongs to this value. It is the same each time, and only this key knows it.
    pub salt: Option<[u8; 32]>,
}
pub struct Got {
    pub id: Vec<u8>,
    pub flags: u8,
    pub count: u32,
    /// 64 bytes for Ed25519, ASN.1 for P-256
    pub signature: Vec<u8>,
    pub secret: Option<Zeroizing<[u8; 32]>>,
}
/// All of it waits for the person, so it runs on a thread of its own.
pub trait Reader: Send + Sync {
    fn make(&self, m: &Make, pin: Option<&str>, stop: &Stop) -> Result<Made>;
    fn get(&self, g: &Get, pin: Option<&str>, stop: &Stop) -> Result<Got>;
    /// The system shows windows of its own, also for the PIN.
    fn own_window(&self) -> bool {
        false
    }
    /// It is held to the phone, so the PIN is asked for before.
    fn held(&self) -> bool {
        false
    }
}
struct Nothing;
impl Reader for Nothing {
    fn make(&self, _: &Make, _: Option<&str>, _: &Stop) -> Result<Made> {
        Err(err("unsupported"))
    }
    fn get(&self, _: &Get, _: Option<&str>, _: &Stop) -> Result<Got> {
        Err(err("unsupported"))
    }
}
/// What this system offers. On Android the app brings its own, see `app/src/phone.rs`.
fn system() -> Arc<dyn Reader> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    return Arc::new(ctap::Ctap(hid::Usb));
    #[cfg(windows)]
    return Arc::new(windows::Windows);
    #[allow(unreachable_code)]
    Arc::new(Nothing)
}

type Pin = Option<Zeroizing<String>>;
pub struct Fido {
    reader: Mutex<Arc<dyn Reader>>,
    asker: Arc<Asker>,
    /// A security key does one thing at a time, and the person too.
    one: tokio::sync::Mutex<()>,
}
impl Fido {
    pub fn new(asker: Arc<Asker>) -> Self {
        Self { reader: Mutex::new(system()), asker, one: Default::default() }
    }
    pub fn set_reader(&self, r: Arc<dyn Reader>) {
        *lock(&self.reader) = r;
    }
    /// Asks for the touch, and for the PIN where it is needed. Gives the PIN back for a second step.
    async fn run<T: Send + 'static>(
        &self,
        about: &str,
        verify: bool,
        mut pin: Pin,
        f: impl Fn(&dyn Reader, Option<&str>, &Stop) -> Result<T> + Send + Sync + 'static,
    ) -> Result<(T, Pin)> {
        let (f, reader) = (Arc::new(f), lock(&self.reader).clone());
        if verify && pin.is_none() && reader.held() {
            pin = Some(self.pin(about, None).await?);
        }
        loop {
            let stop = Stop::default();
            // Also when the connection that wanted the signature is gone
            let _later = StopLater(stop.clone());
            let (f, r, p) = (f.clone(), reader.clone(), pin.clone());
            let s = stop.clone();
            let mut work = tokio::task::spawn_blocking(move || f(&*r, p.as_ref().map(|p| p.as_str()), &s));
            let done = if reader.own_window() {
                work.await
            } else {
                let detail = json!({ "phone": reader.held() });
                tokio::select! {
                    r = &mut work => r,
                    // There is nothing to answer except "cancel".
                    _ = self.asker.ask(Kind::Token, about, detail, vec![], false) => {
                        stop.set();
                        let _ = work.await;
                        return Err(err("cancelled"));
                    }
                }
            };
            match done.map_err(|e| fail("token", e))? {
                Err(e) if e.is("token_pin_needed") && pin.is_none() => {
                    pin = Some(self.pin(about, None).await?);
                }
                Err(e) if e.is("token_pin_wrong") => pin = Some(self.pin(about, Some(&e)).await?),
                r => return r.map(|r| (r, pin)),
            }
        }
    }
    async fn pin(&self, about: &str, wrong: Option<&Error>) -> Result<Zeroizing<String>> {
        let field = Field { label: String::new(), echo: false };
        let detail = json!({ "again": wrong.is_some(), "left": wrong.map(|e| &e.params["left"]) });
        let a = self.asker.ask(Kind::TokenPin, about, detail, vec![field], false).await?;
        Ok(Zeroizing::new(a.values.into_iter().next().unwrap_or_default()))
    }

    /// A key for SSH like those of `ssh-keygen -t ed25519-sk`. What is kept is worth nothing without the security key.
    pub async fn ssh_key(&self, name: &str, verify: bool) -> Result<Key> {
        let _one = self.one.lock().await;
        let m = Make { rp: SSH.into(), name: name.into(), verify, ..Default::default() };
        let (made, _) = self.run(name, verify, None, move |r, p, s| r.make(&m, p, s)).await?;
        let flags = TOUCHED | if verify { VERIFIED } else { 0 };
        let bad = |e: russh::keys::ssh_key::Error| fail("token", e);
        let pair: KeypairData = match made.public {
            Public::Ed25519(k) => {
                let p = public::SkEd25519::new(public::Ed25519PublicKey(k), SSH);
                SkEd25519::new(p, flags, made.id).map_err(bad)?.into()
            }
            Public::P256(k) => {
                let k = public::EcdsaPublicKey::from_sec1_bytes(&k).map_err(bad)?;
                let public::EcdsaPublicKey::NistP256(k) = k else { return Err(err("token")) };
                let p = public::SkEcdsaSha2NistP256::new(k, SSH);
                SkEcdsaSha2NistP256::new(p, flags, made.id).map_err(bad)?.into()
            }
        };
        crate::keys::entry(name, &PrivateKey::new(pair, "").map_err(bad)?)
    }
    /// The secret for the vault from one of these keys, and which of them it was.
    pub async fn secret(&self, ids: Vec<Vec<u8>>, salt: [u8; 32]) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        let _one = self.one.lock().await;
        self.secret_with(ids, salt, None).await
    }
    async fn secret_with(
        &self,
        ids: Vec<Vec<u8>>,
        salt: [u8; 32],
        pin: Pin,
    ) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        // Who has the computer and the security key, for example in one bag, still needs the PIN.
        let g = Get {
            rp: VAULT.into(),
            ids,
            data: crate::util::random::<32>().into(),
            verify: true,
            salt: Some(salt),
        };
        let (got, _) = self.run("", true, pin, move |r, p, s| r.get(&g, p, s)).await?;
        Ok((got.id, got.secret.ok_or_else(|| err("token_old"))?))
    }
    /// Makes a key for the vault and asks for its secret, which takes two touches.
    pub async fn new_secret(
        &self,
        name: &str,
        not: Vec<Vec<u8>>,
        salt: [u8; 32],
    ) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)> {
        let _one = self.one.lock().await;
        let m = Make { rp: VAULT.into(), name: name.into(), verify: true, secret: true, not };
        let (made, pin) = self.run("", true, None, move |r, p, s| r.make(&m, p, s)).await?;
        self.secret_with(vec![made.id], salt, pin).await
    }
}

/// The part of a private key that only points to a key in a security key
struct Handle {
    rp: String,
    id: Vec<u8>,
    verify: bool,
}
fn handle(k: &PrivateKey) -> Option<Handle> {
    let (rp, flags, id) = match k.key_data() {
        KeypairData::SkEd25519(k) => (k.public().application(), k.flags(), k.key_handle()),
        KeypairData::SkEcdsaSha2NistP256(k) => (k.public().application(), k.flags(), k.key_handle()),
        _ => return None,
    };
    Some(Handle { rp: rp.into(), id: id.into(), verify: flags & VERIFIED != 0 })
}
pub fn is_token(k: &PrivateKey) -> bool {
    handle(k).is_some()
}
/// Signs in to a server with a security key. The server says first whether it takes the key, so nobody touches it for
/// nothing.
pub struct Signer<'a> {
    pub fido: &'a Fido,
    pub name: &'a str,
    pub key: &'a PrivateKey,
}
impl russh::Signer for Signer<'_> {
    type Error = Error;
    async fn auth_sign(
        &mut self,
        _: &AgentIdentity,
        _: Option<russh::keys::HashAlg>,
        mut data: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let h = handle(self.key).ok_or_else(|| err("invalid_key"))?;
        let g = Get { rp: h.rp, ids: vec![h.id], data: data.clone(), verify: h.verify, salt: None };
        let _one = self.fido.one.lock().await;
        let (got, _) = self.fido.run(self.name, h.verify, None, move |r, p, s| r.get(&g, p, s)).await?;
        let algorithm = self.key.algorithm();
        let sig = match self.key.key_data() {
            KeypairData::SkEd25519(_) => got.signature,
            _ => ecdsa(&got.signature).ok_or_else(|| err("token"))?,
        };
        let mut all = vec![];
        put(&mut all, algorithm.as_str().as_bytes());
        put(&mut all, &sig);
        all.push(got.flags);
        all.extend(got.count.to_be_bytes());
        put(&mut data, &all);
        Ok(data)
    }
}
fn put(to: &mut Vec<u8>, b: &[u8]) {
    to.extend((b.len() as u32).to_be_bytes());
    to.extend(b);
}
/// From two numbers in ASN.1 to two numbers of SSH. Both write them the same way, only with other lengths.
fn ecdsa(der: &[u8]) -> Option<Vec<u8>> {
    let int = |b: &[u8]| -> Option<(Vec<u8>, usize)> {
        let [2, n, rest @ ..] = b else { return None };
        let n = usize::from(*n);
        Some((rest.get(..n).filter(|v| (1..=33).contains(&v.len()))?.to_vec(), n + 2))
    };
    let [0x30, n, rest @ ..] = der else { return None };
    let (r, at) = int(rest)?;
    let (s, end) = int(&rest[at..])?;
    if at + end != rest.len() || rest.len() != usize::from(*n) {
        return None;
    }
    let mut out = vec![];
    put(&mut out, &r);
    put(&mut out, &s);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_of_p256() {
        let der = [&[0x30, 7, 2, 2, 0, 0x80, 2, 1][..], &[5]].concat();
        assert_eq!(ecdsa(&der).unwrap(), [0, 0, 0, 2, 0, 0x80, 0, 0, 0, 1, 5]);
        for n in 0..der.len() {
            assert!(ecdsa(&der[..n]).is_none());
        }
        assert!(ecdsa(&[&der[..], &[0]].concat()).is_none());
    }
}
