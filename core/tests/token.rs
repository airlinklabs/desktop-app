//! Security keys: the protocol in all its versions, and the vault.
mod key;

use airlink_desktop_core::app::App;
use airlink_desktop_core::ask::{Answer, Event, Kind};
use airlink_desktop_core::error::Result;
use airlink_desktop_core::fido::{Get, Make, Reader, Stop};
use airlink_desktop_core::vault::{KeyStore, Status};
use key::{Key, Model, Ports, YUBIKEY};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

#[derive(Default, Clone)]
struct Memory(Arc<Mutex<Option<String>>>);
impl KeyStore for Memory {
    fn get(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn set(&self, v: &str) -> Result<()> {
        *self.0.lock().unwrap() = Some(v.into());
        Ok(())
    }
    fn remove(&self) -> Result<()> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}
/// An app where the person types these PINs, one after the other, and lets the question for a touch stand
struct Person {
    app: Arc<App>,
    ports: Ports,
    pins: Arc<Mutex<Vec<&'static str>>>,
    asked: Arc<Mutex<Vec<(Kind, String)>>>,
    /// Closes the question for a touch.
    leaves: Arc<Mutex<bool>>,
}
fn person(dir: &Path, store: &Memory) -> Person {
    let (pins, asked) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
    let leaves = Arc::new(Mutex::new(false));
    let app: Arc<Mutex<Option<Arc<App>>>> = Arc::default();
    let (a, p, k, l) = (app.clone(), pins.clone(), asked.clone(), leaves.clone());
    let x = App::new(
        dir.join("data"),
        dir.join("cache"),
        Box::new(store.clone()),
        Arc::new(move |e| {
            let Event::Question(q) = e else { return };
            k.lock().unwrap().push((q.kind, q.detail["left"].to_string()));
            let app = a.lock().unwrap().clone().unwrap();
            if q.kind == Kind::Token {
                if *l.lock().unwrap() {
                    app.asker.answer(&q.id, None);
                }
                return;
            }
            let mut pins = p.lock().unwrap();
            let pin = (!pins.is_empty()).then(|| pins.remove(0));
            app.asker.answer(&q.id, pin.map(|p: &str| Answer { values: vec![p.into()], remember: false }));
        }),
    );
    *app.lock().unwrap() = Some(x.clone());
    let ports = Ports::default();
    x.ssh.fido.set_reader(ports.reader());
    Person { app: x, ports, pins, asked, leaves }
}

#[test]
fn every_version_of_the_protocol() {
    let stop = Stop::default();
    // Protocol 1 is tested in `ctap.rs`.
    for (algorithm, new) in [(-8, true), (-7, true), (-8, false), (-7, false)] {
        let k = Key::new(Model { algorithm, new, ..YUBIKEY });
        let r = Ports::with(&[&k]).reader();
        let pin = Some("123456");
        let m = Make { rp: "test".into(), name: "x".into(), verify: true, secret: true, not: vec![] };
        assert!(r.make(&m, None, &stop).unwrap_err().is("token_pin_needed"));
        let made = r.make(&m, pin, &stop).unwrap();
        let again = Make { not: vec![made.id.clone()], ..m.clone() };
        assert!(r.make(&again, pin, &stop).unwrap_err().is("token_known"));
        let g = |salt| Get {
            rp: "test".into(),
            ids: vec![vec![9; 40], made.id.clone()],
            data: b"data".into(),
            verify: true,
            salt: Some([salt; 32]),
        };
        let one = r.get(&g(1), pin, &stop).unwrap();
        assert_eq!((one.id == made.id, one.flags & 5), (true, 5));
        let one = one.secret.unwrap();
        assert!(one == r.get(&g(1), pin, &stop).unwrap().secret.unwrap(), "the same each time");
        assert!(one != r.get(&g(2), pin, &stop).unwrap().secret.unwrap());
        // For something else it is another key.
        let other = Get { rp: "other".into(), ..g(1) };
        assert!(r.get(&other, pin, &stop).err().unwrap().is("token_other"));
    }
}
#[test]
fn wrong_pins_are_counted() {
    let (k, stop) = (Key::new(YUBIKEY), Stop::default());
    let r = Ports::with(&[&k]).reader();
    let m = Make { rp: "test".into(), verify: true, ..Default::default() };
    // Too short to be one, so it costs no try
    let e = r.make(&m, Some("12"), &stop).unwrap_err();
    assert_eq!((e.is("token_pin_wrong"), &e.params["left"]), (true, &8.into()));
    let e = r.make(&m, Some("654321"), &stop).unwrap_err();
    assert_eq!((e.is("token_pin_wrong"), &e.params["left"]), (true, &7.into()));
    r.make(&m, Some("123456"), &stop).unwrap();
}
#[test]
fn several_and_none() {
    let stop = Stop::default();
    let open = Model { pin: None, ..YUBIKEY };
    let (a, b) = (Key::new(open), Key::new(open));
    let ports = Ports::with(&[&a, &b]);
    let r = ports.reader();
    let m = Make { rp: "test".into(), ..Default::default() };
    assert!(r.make(&m, None, &stop).unwrap_err().is("token_several"));
    ports.plug(&[&b]);
    // Without a PIN a touch is enough, but not for the vault.
    let made = r.make(&m, None, &stop).unwrap();
    assert!(r.make(&Make { verify: true, ..m }, None, &stop).unwrap_err().is("token_no_pin"));
    let g = Get { rp: "test".into(), ids: vec![made.id], ..Default::default() };
    ports.plug(&[&a, &b]);
    r.get(&g, None, &stop).unwrap();
    assert_eq!((a.touches(), b.touches()), (0, 2), "only the right one is touched");
    ports.plug(&[&a]);
    assert!(r.get(&g, None, &stop).err().unwrap().is("token_other"));
    ports.plug(&[]);
    stop.set();
    assert!(r.get(&g, None, &stop).err().unwrap().is("cancelled"));
}

#[tokio::test]
async fn opens_the_vault() {
    let (dir, store) = (tempfile::tempdir().unwrap(), Memory::default());
    let p = person(dir.path(), &store);
    let v = &p.app.vault;
    let (one, two) = (Key::new(YUBIKEY), Key::new(YUBIKEY));
    v.start().unwrap();
    p.app.generate_key("inside").unwrap();
    // A lost security key must not be the end of the vault.
    assert!(p.app.add_token("one").await.unwrap_err().is("no_master_password"));
    v.set_password(Some("correct horse")).unwrap();
    p.ports.plug(&[&one]);
    p.pins.lock().unwrap().extend(["111111", "123456"]);
    p.app.add_token("one").await.unwrap();
    let kinds: Vec<_> = std::mem::take(&mut *p.asked.lock().unwrap());
    let pins: Vec<_> = kinds.iter().filter(|k| k.0 == Kind::TokenPin).map(|k| k.1.as_str()).collect();
    assert_eq!(pins, ["null", "7"], "asked once, and again after the wrong one");
    p.pins.lock().unwrap().push("123456");
    assert!(p.app.add_token("again").await.unwrap_err().is("token_known"));
    p.ports.plug(&[&two]);
    p.pins.lock().unwrap().push("123456");
    p.app.add_token("two").await.unwrap();
    let saved = p.app.saved().unwrap();
    assert_eq!(saved["tokens"].as_array().unwrap().len(), 2);
    assert!(!saved.to_string().contains("wraps"));

    // Either of them opens it, also after a restart.
    let file = dir.path().join("data/vault.json");
    let before = std::fs::read(&file).unwrap();
    p.app.lock_vault().await.unwrap();
    for k in [&one, &two] {
        let p = person(dir.path(), &store);
        assert_eq!(p.app.vault.start().unwrap(), Status::Locked);
        assert!(p.app.vault.has_tokens() && p.app.saved().is_err());
        p.ports.plug(&[k]);
        p.pins.lock().unwrap().push("123456");
        p.app.unlock_with_token().await.unwrap();
        assert_eq!(p.app.saved().unwrap()["keys"][0]["name"], "inside");
    }
    // A new password keeps them, and a stranger does not get in.
    let p = person(dir.path(), &store);
    v.unlock("correct horse").unwrap();
    v.set_password(Some("another horse")).unwrap();
    p.ports.plug(&[&Key::new(YUBIKEY)]);
    p.pins.lock().unwrap().push("123456");
    assert!(p.app.unlock_with_token().await.unwrap_err().is("token_other"));
    p.ports.plug(&[&one]);
    p.pins.lock().unwrap().push("123456");
    p.app.unlock_with_token().await.unwrap();

    // Taken out, it opens neither this vault nor with the help of an old copy of the file.
    let v = &p.app.vault;
    let id = v.tokens().iter().find(|t| t["name"] == "one").unwrap()["id"].as_str().unwrap().to_owned();
    v.remove_token(&id).unwrap();
    v.close().unwrap();
    p.pins.lock().unwrap().push("123456");
    assert!(p.app.unlock_with_token().await.unwrap_err().is("token_other"));
    let now: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let mut mixed: serde_json::Value = serde_json::from_slice(&before).unwrap();
    for k in ["nonce", "data"] {
        mixed[k] = now[k].clone();
    }
    let good = std::fs::read(&file).unwrap();
    std::fs::write(&file, mixed.to_string()).unwrap();
    p.pins.lock().unwrap().push("123456");
    assert!(p.app.unlock_with_token().await.unwrap_err().is("vault_damaged"));
    std::fs::write(&file, good).unwrap();
    p.ports.plug(&[&two]);
    p.pins.lock().unwrap().push("123456");
    p.app.unlock_with_token().await.unwrap();
    v.close().unwrap();
    v.unlock("another horse").unwrap();
    // Without a master password nothing is asked any more, so they go too.
    v.set_password(None).unwrap();
    assert!(!v.has_tokens() && v.tokens().is_empty());
    assert_eq!(person(dir.path(), &store).app.vault.start().unwrap(), Status::Open);
}
#[tokio::test]
async fn cancelled() {
    let (dir, store) = (tempfile::tempdir().unwrap(), Memory::default());
    let p = person(dir.path(), &store);
    p.app.vault.start().unwrap();
    let k = Key::new(Model { pin: None, ..YUBIKEY });
    k.finger.away.store(true, Ordering::Relaxed);
    p.ports.plug(&[&k]);
    *p.leaves.lock().unwrap() = true;
    assert!(p.app.token_key("x", false).await.unwrap_err().is("cancelled"));
    assert!(p.app.saved().unwrap()["keys"].as_array().unwrap().is_empty());
}
/// A vault that an older version wrote knows nothing about security keys.
#[tokio::test]
async fn older_vault() {
    let (dir, store) = (tempfile::tempdir().unwrap(), Memory::default());
    let p = person(dir.path(), &store);
    p.app.vault.start().unwrap();
    p.app.vault.set_password(Some("correct horse")).unwrap();
    p.app
        .vault
        .change(|d| {
            d.me.wraps.clear();
            Ok(())
        })
        .unwrap();
    p.app.vault.close().unwrap();
    p.app.vault.unlock("correct horse").unwrap();
    p.ports.plug(&[&Key::new(YUBIKEY)]);
    p.pins.lock().unwrap().push("123456");
    p.app.add_token("one").await.unwrap();
    let id = p.app.vault.tokens()[0]["id"].as_str().unwrap().to_owned();
    p.app.vault.remove_token(&id).unwrap();
    p.app.vault.close().unwrap();
    p.app.vault.unlock("correct horse").unwrap();
}
