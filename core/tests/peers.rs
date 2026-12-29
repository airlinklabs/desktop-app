//! Several devices on this computer that find each other.

use airlink_desktop_core::app::{App, HostInput};
use airlink_desktop_core::ask::{Answer, Event, Kind};
use airlink_desktop_core::error::{Result, err};
use airlink_desktop_core::peers::Ways;
use airlink_desktop_core::term::{In, Note, Out, Sink};
use airlink_desktop_core::vault::KeyStore;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Default)]
struct Memory(Mutex<Option<String>>);
impl KeyStore for Memory {
    fn get(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn set(&self, v: &str) -> Result<()> {
        *self.0.lock().unwrap() = Some(v.into());
        Ok(())
    }
    fn remove(&self) -> Result<()> {
        Err(err("no"))
    }
}
struct Dev {
    app: Arc<App>,
    events: mpsc::UnboundedReceiver<Event>,
    _dir: tempfile::TempDir,
}
fn device(name: &str) -> Dev {
    let dir = tempfile::tempdir().unwrap();
    let (tx, events) = mpsc::unbounded_channel();
    let emit = Arc::new(move |e| {
        let _ = tx.send(e);
    });
    let app = App::new(dir.path().join("data"), dir.path().join("cache"), Box::<Memory>::default(), emit);
    app.vault.start().unwrap();
    app.peers.set_name(name.into());
    app.peers.set_ways(Ways::Loopback);
    Dev { app, events, _dir: dir }
}
impl Dev {
    async fn host(&self, name: &str) -> String {
        let h = serde_json::json!({ "id": null, "name": name, "address": name, "port": 22, "user": "u",
            "password": "hunter2", "key": null, "jump": null, "startup": "", "favorite": false });
        self.app.save_host(serde_json::from_value::<HostInput>(h).unwrap()).await.unwrap()
    }
    fn names(&self) -> Vec<String> {
        let mut n: Vec<_> =
            self.app.vault.read(|d| d.hosts.iter().map(|h| h.name.clone()).collect()).unwrap();
        n.sort();
        n
    }
    async fn has(&self, names: &[&str]) {
        until(&format!("{names:?}, not {:?}", self.names()), || self.names() == names).await;
    }
    fn devices(&self) -> usize {
        self.app.vault.read(|d| d.devices.len()).unwrap()
    }
    async fn event<T>(&mut self, f: impl Fn(&Event) -> Option<T>) -> T {
        let work = async {
            loop {
                if let Some(t) = f(&self.events.recv().await.unwrap()) {
                    return t;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), work).await.expect("no event")
    }
}
async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_keep_the_same() {
    let (mut a, mut b, c) = (device("PC"), device("Phone"), device("Laptop"));
    a.host("one").await;
    b.host("two").await;
    let code = a.app.peers.invite().await.unwrap();
    assert!(a.app.peers.join(&code).await.unwrap_err().is("code_own"));
    assert_eq!(b.app.peers.join(&code).await.unwrap(), "PC");
    assert_eq!(
        a.event(|e| if let Event::Paired { name } = e { Some(name.clone()) } else { None }).await,
        "Phone"
    );
    a.has(&["one", "two"]).await;
    b.has(&["one", "two"]).await;
    // A code works once.
    assert!(c.app.peers.join(&code).await.unwrap_err().is("code_expired"));
    // The third one learns about the first from the second.
    c.app.peers.join(&b.app.peers.invite().await.unwrap()).await.unwrap();
    c.has(&["one", "two"]).await;
    until("three devices", || a.devices() == 3 && b.devices() == 3 && c.devices() == 3).await;
    let three = c.host("three").await;
    a.has(&["one", "three", "two"]).await;
    assert_eq!(a.app.vault.host(&three).unwrap().password.as_deref(), Some("hunter2"));
    // What happens while a device is away arrives when it is back.
    b.app.peers.stop().await;
    a.app.delete("host", &three).await.unwrap();
    b.host("four").await;
    c.has(&["one", "two"]).await;
    b.app.peers.resume().await.unwrap();
    b.has(&["four", "one", "two"]).await;
    a.has(&["four", "one", "two"]).await;
    c.has(&["four", "one", "two"]).await;
    // A lost device is taken out: it gets nothing any more, and learns it as soon as it comes back.
    let lost = b.app.peers.view().unwrap()["me"].as_str().unwrap().to_owned();
    b.app.peers.stop().await;
    a.app.peers.remove(&lost).await.unwrap();
    until("two devices", || a.devices() == 2 && c.devices() == 2).await;
    a.host("secret").await;
    while b.events.try_recv().is_ok() {}
    b.app.peers.resume().await.unwrap();
    b.event(|e| matches!(e, Event::Unpaired).then_some(())).await;
    assert_eq!(b.names(), ["four", "one", "two"]);
    assert_eq!((b.devices(), a.devices()), (0, 2));
    // Added again on purpose, it takes part again.
    b.app.peers.stop().await;
    b.app.peers.join(&a.app.peers.invite().await.unwrap()).await.unwrap();
    b.has(&["four", "one", "secret", "two"]).await;
    until("three devices again", || a.devices() == 3 && c.devices() == 3).await;
}
/// Collects what a guest sees.
fn screen() -> (Sink, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let sink: Sink = Arc::new(move |o| {
        let _ = tx.send(match o {
            Out::Data(b) => String::from_utf8_lossy(&b).into_owned(),
            Out::Note(n @ (Note::Size { .. } | Note::Write { .. } | Note::Closed { .. })) => {
                serde_json::to_string(&n).unwrap()
            }
            Out::Note(_) => return,
        });
    });
    (sink, rx)
}
async fn sees(rx: &mut mpsc::UnboundedReceiver<String>, text: &str) {
    let mut all = String::new();
    let work = async {
        while !all.contains(text) {
            all += &rx.recv().await.expect("ended");
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(10), work).await.is_ok(), "no {text}");
}
async fn asked(d: &mut Dev, how: Option<&str>) {
    let q = d.event(|e| if let Event::Question(q) = e { Some(q.clone()) } else { None }).await;
    assert_eq!((q.kind, q.about.as_str()), (Kind::Guest, "Friend"));
    let a = how.map(|h| Answer { values: vec![h.into()], remember: false });
    d.app.asker.answer(&q.id, a);
}
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_sees_a_terminal() {
    let (mut a, friend, other) = (device("PC"), device("Friend"), device("Other"));
    a.host("one").await;
    let (id, code) = a.app.peers.share(90, 30).await.unwrap();
    let (sink, mut rx) = screen();
    // Refused once, and then let in to look only.
    friend.app.open_guest(code.clone(), sink.clone()).unwrap();
    asked(&mut a, None).await;
    sees(&mut rx, "share_refused").await;
    let term = friend.app.open_guest(code.clone(), sink.clone()).unwrap();
    asked(&mut a, Some("watch")).await;
    sees(&mut rx, "\"cols\":90,\"rows\":30").await;
    a.event(|e| matches!(e, Event::Guest { state: "joined", write: false, .. }).then_some(())).await;
    a.app.peers.shares.data(&id, b"hello guest", true);
    sees(&mut rx, "hello guest").await;
    a.app.peers.shares.resize(&id, 70, 20);
    sees(&mut rx, "\"cols\":70,\"rows\":20").await;
    // The code is taken now.
    let (sink2, mut rx2) = screen();
    other.app.open_guest(code.clone(), sink2).unwrap();
    sees(&mut rx2, "share_taken").await;
    // Typing only counts while it is allowed.
    friend.app.sessions.send(&term, In::Data("rm -rf".into())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    a.app.peers.shares.set_write(&id, true);
    sees(&mut rx, "\"on\":true").await;
    friend.app.sessions.send(&term, In::Data("ls".into())).await.unwrap();
    let typed =
        a.event(|e| if let Event::GuestInput { data, .. } = e { Some(data.clone()) } else { None }).await;
    assert_eq!(typed, "ls");
    // One call ends it, and the code is worth nothing any more.
    a.app.peers.shares.stop(&id);
    sees(&mut rx, "share_ended").await;
    friend.app.open_guest(code, sink).unwrap();
    sees(&mut rx, "code_expired").await;
    // The guest never got anything else.
    assert!(friend.names().is_empty() && friend.devices() == 0);
}
/// Every network in between is closed, so only a relay leads from one to the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_relay_helps_out() {
    let mut config = iroh_relay::server::ServerConfig::default();
    config.relay = Some(iroh_relay::server::RelayConfig::new(([127, 0, 0, 1], 0)));
    let relay = iroh_relay::server::Server::spawn(config).await.unwrap();
    let url = format!("http://{}", relay.http_addr().unwrap());
    let (mut a, b, friend) = (device("PC"), device("Phone"), device("Friend"));
    for d in [&a, &b, &friend] {
        d.app.peers.set_ways(Ways::Relay(url.parse().unwrap()));
    }
    a.host("one").await;
    b.app.peers.join(&a.app.peers.invite().await.unwrap()).await.unwrap();
    b.has(&["one"]).await;
    let v = a.app.peers.view().unwrap();
    assert_eq!((v["live"].as_array().unwrap().len(), v["relayed"].as_array().unwrap().len()), (1, 1));
    let (id, code) = a.app.peers.share(80, 24).await.unwrap();
    let (sink, mut rx) = screen();
    friend.app.open_guest(code, sink).unwrap();
    asked(&mut a, Some("write")).await;
    a.event(|e| matches!(e, Event::Guest { state: "joined", write: true, .. }).then_some(())).await;
    a.app.peers.shares.data(&id, b"found", true);
    sees(&mut rx, "found").await;
}
/// With the public servers, and only the key in the code: `cargo test -- --ignored over_the_internet`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn over_the_internet() {
    use airlink_desktop_core::peers::Ticket;
    let (a, b) = (device("PC"), device("Phone"));
    for d in [&a, &b] {
        d.app.peers.set_ways(Ways::All);
    }
    a.host("one").await;
    let t = Ticket::parse(&a.app.peers.invite().await.unwrap(), "pair").unwrap();
    let start = std::time::Instant::now();
    b.app.peers.join(&Ticket { addresses: vec![], ..t }.text("pair")).await.unwrap();
    b.has(&["one"]).await;
    println!("{:?} {}", start.elapsed(), a.app.peers.view().unwrap());
}
/// Whoever has neither a code nor belongs to the devices gets nothing.
#[tokio::test(flavor = "multi_thread")]
async fn strangers_get_nothing() {
    use airlink_desktop_core::peers::Ticket;
    let (a, b, evil) = (device("PC"), device("Phone"), device("Evil"));
    a.host("one").await;
    b.app.peers.join(&a.app.peers.invite().await.unwrap()).await.unwrap();
    let real = Ticket::parse(&a.app.peers.invite().await.unwrap(), "pair").unwrap();
    // The right device, but a guessed secret
    let guess = Ticket { secret: [7; 16], ..real.clone() }.text("pair");
    assert!(evil.app.peers.join(&guess).await.unwrap_err().is("code_expired"));
    // Another device at the same address does not pass for the real one.
    let me = Ticket::parse(&evil.app.peers.invite().await.unwrap(), "pair").unwrap();
    let wrong = Ticket { id: "11".repeat(32), ..me }.text("watch");
    let (sink, mut rx) = screen();
    b.app.open_guest(wrong, sink).unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.is_err());
    // Claiming to be one of the devices is not enough without its key.
    let list = a.app.vault.read(|d| d.devices.clone()).unwrap();
    evil.app
        .vault
        .change(|d| {
            d.devices = list;
            Ok(())
        })
        .unwrap();
    evil.app.peers.stop().await;
    evil.app.peers.resume().await.unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(evil.names().is_empty());
    assert_eq!(a.devices(), 2);
}
