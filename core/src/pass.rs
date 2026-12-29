//! A saved host with its login as text that can be sent to somebody.
//!
//! The text is useless without a password that the app makes up and shows apart from it. Whoever has both has the
//! login, so there is no way to take it back except changing the login on the server.

use crate::error::{Result, err};
use crate::ssh::known_name;
use crate::util::{id, random};
use crate::vault::{Data, Host, Key, Known};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use zeroize::Zeroizing;

const START: &str = "airlink://add/";
const VERSION: u8 = 1;
/// Without letters that look alike
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Pack {
    /// The host itself, then the ones that the way to it goes through
    hosts: Vec<Host>,
    keys: Vec<Key>,
    known: Vec<Known>,
}
#[derive(Serialize)]
pub struct Made {
    pub code: String,
    pub password: String,
}
/// 60 random bits, and each guess costs as much as one of a master password.
fn password() -> String {
    let b = random::<12>();
    let l: Vec<u8> = b.iter().map(|b| LETTERS[usize::from(b % 32)]).collect();
    l.chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}
fn key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let plain: String = password
        .to_ascii_uppercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    let mut out = Zeroizing::new([0; 32]);
    let p = argon2::Params::new(65_536, 3, 1, Some(32)).map_err(|_| err("code_invalid"))?;
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, p)
        .hash_password_into(plain.as_bytes(), salt, &mut out[..])
        .map_err(|_| err("code_invalid"))?;
    Ok(out)
}
pub fn make(d: &Data, host: &str) -> Result<Made> {
    let mut p = Pack::default();
    let mut next = Some(host.to_owned());
    while let Some(h) = next.take() {
        let h = d.hosts.iter().find(|x| x.id == h).ok_or_else(|| err("host_missing"))?;
        if p.hosts.iter().any(|x| x.id == h.id) || p.hosts.len() >= 8 {
            return Err(err("jump_loop"));
        }
        if h.address.is_empty() {
            return Err(err("share_no_address"));
        }
        let name = known_name(h);
        // The panel is not shared, so from here on it is a host like any other.
        let mut h = Host { link: None, favorite: false, group: String::new(), used: 0, ..h.clone() };
        if let Some(k) = d.known.iter().find(|k| k.host == name) {
            p.known.push(Known { host: known_name(&h), ..k.clone() });
        }
        match h.key.as_ref().map(|k| d.keys.iter().find(|x| &x.id == k)) {
            Some(Some(k)) if !p.keys.iter().any(|x| x.id == k.id) => p.keys.push(k.clone()),
            Some(None) => h.key = None,
            _ => {}
        }
        next = h.jump.clone();
        p.hosts.push(h);
    }
    let (salt, nonce, password) = (random::<16>(), random::<24>(), password());
    let text = Zeroizing::new(serde_json::to_vec(&p)?);
    let c = XChaCha20Poly1305::new((&*key(&password, &salt)?).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &text, aad: &[VERSION] })
        .map_err(|_| err("code_invalid"))?;
    let all = [&[VERSION][..], &salt, &nonce, &c].concat();
    Ok(Made { code: format!("{START}{}", B64.encode(all)), password })
}
fn open(code: &str, password: &str) -> Result<Pack> {
    let bad = || err("code_invalid");
    let text: String = code.split_whitespace().collect();
    let b = B64.decode(text.strip_prefix(START).ok_or_else(bad)?).map_err(|_| bad())?;
    let (head, rest) = b.split_at_checked(1).ok_or_else(bad)?;
    if head != [VERSION] {
        return Err(err("code_newer"));
    }
    let (salt, rest) = rest.split_at_checked(16).ok_or_else(bad)?;
    let (nonce, c) = rest.split_at_checked(24).ok_or_else(bad)?;
    let nonce: [u8; 24] = nonce.try_into().map_err(|_| bad())?;
    let text = XChaCha20Poly1305::new((&*key(password, salt)?).into())
        .decrypt(&XNonce::from(nonce), Payload { msg: c, aad: head })
        .map(Zeroizing::new)
        .map_err(|_| err("code_password"))?;
    let p: Pack = serde_json::from_slice(&text).map_err(|_| bad())?;
    if p.hosts.is_empty() || p.hosts.len() > 8 || p.keys.len() > 8 {
        return Err(bad());
    }
    Ok(p)
}
/// What is in a code, without its secrets.
pub fn look(code: &str, password: &str) -> Result<Value> {
    let p = open(code, password)?;
    let h = &p.hosts[0];
    Ok(json!({
        "name": h.name, "address": h.address, "port": h.port, "user": h.user, "startup": h.startup,
        "hasPassword": h.password.is_some(), "key": h.key.is_some(), "through": p.hosts.len() - 1,
    }))
}
/// Saves what is in a code as something new. Returns the id of the host.
pub fn take(d: &mut Data, code: &str, password: &str) -> Result<String> {
    let p = open(code, password)?;
    let mut keys = HashMap::new();
    for mut k in p.keys {
        let old = std::mem::take(&mut k.id);
        // Computed again, so a wrong fingerprint in the code cannot stand for a key that is here already.
        let real = crate::keys::print_of(&k.public).ok_or_else(|| err("code_invalid"))?;
        k.fingerprint = real;
        let here = d.keys.iter().find(|x| x.fingerprint == k.fingerprint).map(|x| x.id.clone());
        let new = here.unwrap_or_else(|| {
            k.id = id();
            d.keys.push(k.clone());
            k.id.clone()
        });
        keys.insert(old, new);
    }
    let ids: HashMap<String, String> = p.hosts.iter().map(|h| (h.id.clone(), id())).collect();
    let first = p.hosts[0].id.clone();
    for h in p.hosts {
        d.hosts.push(Host {
            id: ids[&h.id].clone(),
            key: h.key.as_ref().and_then(|k| keys.get(k)).cloned(),
            jump: h.jump.as_ref().and_then(|j| ids.get(j)).cloned(),
            link: None,
            ..h
        });
    }
    for k in p.known {
        // What this app already knows about a server counts more than what somebody sends.
        if !d.known.iter().any(|x| x.host == k.host) {
            d.known.push(k);
        }
    }
    Ok(ids[&first].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn there_and_back() {
        let k = crate::keys::generate("mine").unwrap();
        let mut a = Data::default();
        let h = |id: &str, address: &str| Host {
            id: id.into(),
            address: address.into(),
            port: 22,
            ..Default::default()
        };
        a.hosts.push(Host {
            password: Some("hunter2".into()),
            jump: Some("j".into()),
            ..h("h", "10.0.0.5")
        });
        a.hosts.push(Host { key: Some(k.id.clone()), ..h("j", "gate.example") });
        a.hosts.push(h("other", "secret.example"));
        a.known.push(Known { host: "10.0.0.5:22".into(), key: "k".into(), ..Default::default() });
        a.keys.push(k.clone());
        let m = make(&a, "h").unwrap();
        assert!(m.code.starts_with(START) && !m.code.contains(&m.password));
        assert!(look(&m.code, "0000-0000-0000").unwrap_err().is("code_password"));
        assert!(look("airlink://add/AQ", "x").unwrap_err().is("code_invalid"));
        // Typed by hand and broken into lines by a mail program
        let (x, y) = m.code.split_at(60);
        let code = format!("{x}\n {y}");
        let by_hand = m.password.to_lowercase().replace('-', " ").replace('0', "o");
        let v = look(&code, &by_hand).unwrap();
        assert_eq!((v["address"].as_str(), v["through"].as_u64()), (Some("10.0.0.5"), Some(1)));
        assert!(!v.to_string().contains("hunter2"));
        let mut b = Data::default();
        b.known.push(Known { host: "10.0.0.5:22".into(), key: "mine".into(), ..Default::default() });
        let id = take(&mut b, &code, &by_hand).unwrap();
        let got = b.hosts.iter().find(|h| h.id == id).unwrap();
        assert_eq!((got.password.as_deref(), b.hosts.len(), b.keys.len()), (Some("hunter2"), 2, 1));
        let gate = b.hosts.iter().find(|h| Some(&h.id) == got.jump.as_ref()).unwrap();
        assert_eq!(gate.key.as_ref(), Some(&b.keys[0].id));
        assert_eq!((b.known.len(), b.known[0].key.as_str()), (1, "mine"));
        assert_ne!(make(&a, "h").unwrap().password, m.password);
    }
}
