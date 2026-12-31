//! SSH keys: create, add, and unlock.

use crate::error::{Result, err, fail};
use crate::vault::Key;
use russh::keys::ssh_key::{LineEnding, private::Ed25519Keypair};
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};

pub fn fingerprint(k: &PublicKey) -> String {
    k.fingerprint(HashAlg::Sha256).to_string()
}
/// The fingerprint of a public key in the format of OpenSSH.
pub fn print_of(public: &str) -> Option<String> {
    PublicKey::from_openssh(public).ok().map(|k| fingerprint(&k))
}
pub fn kind(a: &Algorithm) -> String {
    match a {
        Algorithm::Ed25519 => "Ed25519".into(),
        Algorithm::Rsa { .. } => "RSA".into(),
        Algorithm::Ecdsa { .. } => "ECDSA".into(),
        // As OpenSSH calls those of a security key
        Algorithm::SkEd25519 => "Ed25519-SK".into(),
        Algorithm::SkEcdsaSha2NistP256 => "ECDSA-SK".into(),
        a => a.to_string(),
    }
}
fn public(k: &PublicKey, name: &str) -> Result<String> {
    let line = k.to_openssh().map_err(|e| fail("invalid_key", e))?;
    // Two parts: the comment is replaced by the name of the key here.
    let two: Vec<_> = line.split_whitespace().take(2).collect();
    Ok(format!("{} {}", two.join(" "), name.replace(char::is_whitespace, "-")))
}
pub fn generate(name: &str) -> Result<Key> {
    entry(name, &PrivateKey::from(Ed25519Keypair::from_seed(&crate::util::random::<32>())))
}
/// A new key as the vault keeps it
pub fn entry(name: &str, k: &PrivateKey) -> Result<Key> {
    Ok(Key {
        id: crate::util::id(),
        name: name.into(),
        kind: kind(&k.algorithm()),
        private: k.to_openssh(LineEnding::LF).map_err(|e| fail("invalid_key", e))?.to_string(),
        public: public(k.public_key(), name)?,
        fingerprint: fingerprint(k.public_key()),
        passphrase: None,
    })
}
/// Reads a private key in any common format. An encrypted one needs its passphrase, which is only kept if wanted.
pub fn import(name: &str, text: &str, passphrase: Option<&str>, keep: bool) -> Result<Key> {
    let k = unlock(text, passphrase)?;
    Ok(Key {
        id: crate::util::id(),
        name: name.into(),
        kind: kind(&k.algorithm()),
        private: text.trim().to_owned() + "\n",
        public: public(k.public_key(), name)?,
        fingerprint: fingerprint(k.public_key()),
        passphrase: passphrase.filter(|p| keep && !p.is_empty()).map(Into::into),
    })
}
pub fn unlock(text: &str, passphrase: Option<&str>) -> Result<PrivateKey> {
    use russh::keys::Error as E;
    let pass = passphrase.filter(|p| !p.is_empty());
    match russh::keys::decode_secret_key(text, pass) {
        Ok(k) => Ok(k),
        Err(E::KeyIsEncrypted) => Err(err("key_encrypted")),
        Err(e) if pass.is_some() => Err(fail("wrong_passphrase", e)),
        Err(e) => Err(fail("invalid_key", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn create_and_import() {
        let k = generate("my laptop").unwrap();
        assert!(k.public.starts_with("ssh-ed25519 ") && k.public.ends_with(" my-laptop"));
        assert!(k.fingerprint.starts_with("SHA256:"));
        let again = import("x", &k.private, None, false).unwrap();
        assert_eq!(again.fingerprint, k.fingerprint);
        assert_ne!(generate("b").unwrap().fingerprint, k.fingerprint);
        assert!(import("x", "nonsense", None, false).is_err_and(|e| e.is("invalid_key")));
    }
}
