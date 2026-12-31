//! A security key in memory. Its side of the protocol comes from another project, so both sides cannot be wrong in
//! the same way.
#![allow(dead_code)]

use airlink_desktop_core::error::Result;
use airlink_desktop_core::fido::Stop;
use airlink_desktop_core::fido::ctap::{Ctap, Link, Plug};
use soft_fido2_ctap::callbacks::PlatformCallbacks;
use soft_fido2_ctap::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Answer<T> = std::result::Result<T, StatusCode>;
#[derive(Default)]
pub struct Finger {
    pub touches: AtomicUsize,
    /// Nobody touches it.
    pub away: AtomicBool,
}
struct Person(Arc<Finger>);
impl PlatformCallbacks for Person {
    fn get_timestamp_ms(&self) -> u64 {
        1000
    }
}
impl UserInteractionCallbacks for Person {
    fn request_up(&self, _: &str, _: Option<&str>, _: &str) -> Answer<UpResult> {
        if self.0.away.load(Ordering::Relaxed) {
            return Ok(UpResult::Timeout);
        }
        self.0.touches.fetch_add(1, Ordering::Relaxed);
        Ok(UpResult::Accepted)
    }
    fn request_uv(&self, _: &str, _: Option<&str>, _: &str) -> Answer<UvResult> {
        Ok(UvResult::Denied)
    }
    fn select_credential(&self, _: &str, _: &[String]) -> Answer<usize> {
        Ok(0)
    }
}
/// It stores nothing: everything is in the handle, as with keys of OpenSSH.
impl CredentialStorageCallbacks for Person {
    fn write_credential(&self, _: &Credential) -> Answer<()> {
        Err(StatusCode::KeyStoreFull)
    }
    fn delete_credential(&self, _: &[u8]) -> Answer<()> {
        Err(StatusCode::NoCredentials)
    }
    fn read_credentials(&self, _: &str, _: Option<&[u8]>) -> Answer<Vec<Credential>> {
        Ok(vec![])
    }
    fn credential_exists(&self, _: &[u8]) -> Answer<bool> {
        Ok(false)
    }
    fn get_credential(&self, _: &[u8]) -> Answer<Credential> {
        Err(StatusCode::NoCredentials)
    }
    fn update_credential(&self, _: &Credential) -> Answer<()> {
        Ok(())
    }
    fn enumerate_rps(&self) -> Answer<Vec<(String, Option<String>, usize)>> {
        Ok(vec![])
    }
    fn credential_count(&self) -> Answer<usize> {
        Ok(0)
    }
}
#[derive(Clone)]
pub struct Key {
    inside: Arc<Mutex<CommandDispatcher<Person>>>,
    pub finger: Arc<Finger>,
}
#[derive(Clone, Copy)]
pub struct Model {
    pub pin: Option<&'static str>,
    /// -8 for Ed25519, -7 for P-256
    pub algorithm: i32,
    /// CTAP 2.1
    pub new: bool,
}
pub const YUBIKEY: Model = Model { pin: Some("123456"), algorithm: -8, new: true };
impl Key {
    pub fn new(m: Model) -> Self {
        let finger = Arc::<Finger>::default();
        let mut options = AuthenticatorConfig::new().options;
        options.client_pin = Some(m.pin.is_some());
        options.pin_uv_auth_token = m.new;
        options.make_cred_uv_not_rqd = m.new;
        options.uv = None;
        let mut c = AuthenticatorConfig::new()
            .with_algorithms(vec![m.algorithm])
            .with_options(options)
            .with_extension("hmac-secret".into())
            .with_force_resident_keys(false);
        c.max_credential_id_length = None;
        let mut a = Authenticator::new(c, Person(finger.clone()));
        if let Some(p) = m.pin {
            a.set_pin(p).unwrap();
        }
        Self { inside: Arc::new(Mutex::new(CommandDispatcher::new(a))), finger }
    }
    pub fn touches(&self) -> usize {
        self.finger.touches.load(Ordering::Relaxed)
    }
}
impl Link for Key {
    fn ask(&mut self, command: &[u8], stop: &Stop) -> Result<Vec<u8>> {
        while self.finger.away.load(Ordering::Relaxed) && command[0] < 3 && !stop.is_set() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(match self.inside.lock().unwrap().dispatch(command) {
            Ok(r) => [&[0][..], &r].concat(),
            Err(e) => vec![e.to_u8()],
        })
    }
}
/// What is plugged in
#[derive(Clone, Default)]
pub struct Ports(pub Arc<Mutex<Vec<Key>>>);
impl Ports {
    pub fn with(k: &[&Key]) -> Self {
        let p = Self::default();
        p.plug(k);
        p
    }
    pub fn plug(&self, k: &[&Key]) {
        *self.0.lock().unwrap() = k.iter().map(|k| (*k).clone()).collect();
    }
    pub fn reader(&self) -> Arc<Ctap<Self>> {
        Arc::new(Ctap(self.clone()))
    }
}
impl Plug for Ports {
    fn links(&self) -> Result<Vec<Box<dyn Link>>> {
        Ok(self.0.lock().unwrap().iter().map(|k| Box::new(k.clone()) as Box<dyn Link>).collect())
    }
}
