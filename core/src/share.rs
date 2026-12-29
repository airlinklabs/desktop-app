//! Letting somebody else see an open terminal, and type in it if that is allowed.
//!
//! The guest gets the picture of the terminal and nothing else: no address, no login, no other terminal. Whether
//! the guest may type is checked here, on the side of the one who shares.

use crate::ask::{Event, Kind};
use crate::error::{Result, err, fail};
use crate::peers::{Bye, Hello, Peers, Ticket, clean, hello, receive, same, send, why};
use crate::term::{In, Note, Output};
use crate::util::{id, lock, random};
use quinn::{Connection, RecvStream, SendStream};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

const SIZE: u8 = 0;
const DATA: u8 = 1;
const WRITE: u8 = 2;
/// The start of the picture. What came before on the other side is out of date.
const FRESH: u8 = 3;
const CHUNK: usize = 1 << 20;
/// Frames that may wait for a slow guest. The one who shares never waits.
const QUEUE: usize = 4096;

struct Share {
    secret: [u8; 16],
    /// The first who was let in. The code is of no use to anybody else afterwards.
    guest: Option<String>,
    asking: bool,
    write: bool,
    size: (u16, u16),
    out: Option<(Connection, mpsc::Sender<(u8, Vec<u8>)>)>,
}
impl Share {
    /// A guest that cannot keep up loses the connection and gets a new picture when it comes back.
    fn tell(&mut self, kind: u8, data: Vec<u8>) {
        if let Some((c, tx)) = &self.out
            && tx.try_send((kind, data)).is_err()
        {
            Bye::Done.close(c);
            self.out = None;
        }
    }
}
fn size((cols, rows): (u16, u16)) -> Vec<u8> {
    [cols.to_be_bytes(), rows.to_be_bytes()].concat()
}
#[derive(Default)]
pub struct Shares(Mutex<HashMap<String, Share>>);
impl Shares {
    pub fn any(&self) -> bool {
        !lock(&self.0).is_empty()
    }
    pub fn has(&self, secret: &str) -> bool {
        lock(&self.0).values().any(|s| same(&s.secret, secret))
    }
    pub fn clear(&self) {
        for (_, s) in lock(&self.0).drain() {
            if let Some((c, _)) = s.out {
                Bye::Ended.close(&c);
            }
        }
    }
    /// Ends it at once. What the guest saw stays on their screen, but nothing new comes.
    pub fn stop(&self, id: &str) {
        let s = lock(&self.0).remove(id);
        if let Some((c, _)) = s.and_then(|s| s.out) {
            Bye::Ended.close(&c);
        }
    }
    pub fn set_write(&self, id: &str, on: bool) {
        if let Some(s) = lock(&self.0).get_mut(id) {
            s.write = on;
            s.tell(WRITE, vec![on.into()]);
        }
    }
    pub fn resize(&self, id: &str, cols: u16, rows: u16) {
        if let Some(s) = lock(&self.0).get_mut(id) {
            s.size = (cols, rows);
            s.tell(SIZE, size(s.size));
        }
    }
    /// Output for the guest. `fresh` begins with a picture of the whole terminal.
    pub fn data(&self, id: &str, data: &[u8], fresh: bool) {
        if let Some(s) = lock(&self.0).get_mut(id) {
            if fresh {
                s.tell(FRESH, vec![]);
            }
            for c in data.chunks(CHUNK) {
                s.tell(DATA, c.to_vec());
            }
        }
    }
}

impl Peers {
    /// Makes a code with which one person can see a terminal.
    pub async fn share(self: &Arc<Self>, cols: u16, rows: u16) -> Result<(String, String)> {
        let (id, secret) = (id(), random::<16>());
        let s = Share { secret, guest: None, asking: false, write: false, size: (cols, rows), out: None };
        lock(&self.shares.0).insert(id.clone(), s);
        match self.ticket(secret).await {
            Ok(t) => Ok((id, t.text("watch"))),
            Err(e) => {
                self.shares.stop(&id);
                Err(e)
            }
        }
    }
    /// Somebody came with a code. The person decides whether they may look, and whether they may type.
    pub(crate) async fn watched(
        self: Arc<Self>,
        c: Connection,
        who: String,
        secret: String,
        name: String,
        mut s: SendStream,
        mut r: RecvStream,
    ) {
        let name = clean(&name);
        let share = {
            let mut all = lock(&self.shares.0);
            let Some((id, x)) = all.iter_mut().find(|(_, x)| same(&x.secret, &secret)) else {
                drop(all);
                return Bye::Expired.close(&c);
            };
            let again = x.guest.as_ref() == Some(&who);
            if x.asking || (x.guest.is_some() && !again) {
                drop(all);
                return Bye::Taken.close(&c);
            }
            x.asking = !again;
            (id.clone(), again)
        };
        let (id, again) = share;
        if !again {
            // The start of the key tells two people with the same name apart.
            let detail = json!({ "device": &who[..8] });
            let a = tokio::select! {
                a = self.asker.ask(Kind::Guest, &name, detail, vec![], false) => a.ok(),
                _ = c.closed() => None,
            };
            let how = a.and_then(|a| a.values.into_iter().next());
            let mut all = lock(&self.shares.0);
            let Some(x) = all.get_mut(&id) else {
                drop(all);
                return Bye::Ended.close(&c);
            };
            x.asking = false;
            if !matches!(how.as_deref(), Some("watch" | "write")) {
                drop(all);
                return Bye::Refused.close(&c);
            }
            (x.guest, x.write) = (Some(who.clone()), how.as_deref() == Some("write"));
        }
        let (tx, mut rx) = mpsc::channel(QUEUE);
        let write = {
            let mut all = lock(&self.shares.0);
            let Some(x) = all.get_mut(&id) else {
                drop(all);
                return Bye::Ended.close(&c);
            };
            if let Some((old, _)) = x.out.replace((c.clone(), tx)) {
                Bye::Double.close(&old);
            }
            let (at, w) = (size(x.size), x.write);
            x.tell(SIZE, at);
            x.tell(WRITE, vec![w.into()]);
            w
        };
        let tell = |state: &'static str, write: bool| {
            (self.asker.emit)(Event::Guest { share: id.clone(), name: name.clone(), state, write });
        };
        // The interface answers with the picture of the terminal.
        tell("joined", write);
        let output = async {
            while let Some((k, d)) = rx.recv().await {
                send(&mut s, k, &d).await?;
            }
            Ok::<(), crate::error::Error>(())
        };
        let input = async {
            while let Some((k, d)) = receive(&mut r, 256 << 10).await? {
                let may = lock(&self.shares.0).get(&id).is_some_and(|x| x.write);
                if k == DATA && may {
                    let data = String::from_utf8_lossy(&d).into_owned();
                    (self.asker.emit)(Event::GuestInput { share: id.clone(), data });
                }
            }
            Ok(())
        };
        let _ = tokio::select! { r = output => r, r = input => r };
        let left = {
            let mut all = lock(&self.shares.0);
            let mine = all
                .get_mut(&id)
                .filter(|x| x.out.as_ref().is_none_or(|(o, _)| o.stable_id() == c.stable_id()));
            mine.map(|x| x.out = None).is_some()
        };
        if c.close_reason().is_none() {
            Bye::Done.close(&c);
        }
        if left {
            tell("left", false);
        }
    }
    /// The side of the guest: a terminal like any other, only that somebody else decides about its size.
    pub async fn watch(
        self: Arc<Self>,
        code: String,
        mut rx: mpsc::Receiver<In>,
        out: Output,
    ) -> Result<Option<u32>> {
        let t = Ticket::parse(&code, "watch")?;
        // Long enough to send a code back, see [`Peers::reply`].
        let slow = async {
            tokio::time::sleep(Duration::from_secs(6)).await;
            out.note(Note::Far);
            std::future::pending::<()>().await
        };
        let c = tokio::select! {
            c = self.reach(&t.id, t.addresses, Duration::from_secs(600)) => c?,
            () = slow => return Err(err("peer_unreachable")),
        };
        let lost = |e| fail("connection_lost", e);
        let (mut s, mut r) = c.open_bi().await.map_err(lost)?;
        hello(&mut s, &Hello::Watch { secret: hex::encode(t.secret), name: self.name() }).await?;
        out.note(Note::Asked);
        let input = async {
            while let Some(m) = rx.recv().await {
                if let In::Data(b) = m {
                    for b in b.chunks(64 << 10) {
                        send(&mut s, DATA, b).await?;
                    }
                }
            }
            std::future::pending::<Result<()>>().await
        };
        let output = async {
            let mut live = false;
            loop {
                out.flow.room().await;
                let Some((k, d)) = receive(&mut r, CHUNK).await? else { return Ok(()) };
                match (k, d.as_slice()) {
                    (SIZE, &[a, b, x, y]) => out.note(Note::Size {
                        cols: u16::from_be_bytes([a, b]).clamp(2, 1000),
                        rows: u16::from_be_bytes([x, y]).clamp(1, 1000),
                    }),
                    (WRITE, &[on]) => out.note(Note::Write { on: on == 1 }),
                    (FRESH, _) => {
                        out.note(Note::Fresh);
                        if !std::mem::replace(&mut live, true) {
                            out.note(Note::Live);
                        }
                    }
                    (DATA, d) => out.data(bytes::Bytes::copy_from_slice(d)),
                    _ => {}
                }
            }
        };
        let r: Result<()> = tokio::select! { r = input => r, r = output => r };
        // The reason that the other side gave says more than the broken stream.
        let e = match c.close_reason() {
            Some(_) => why(&c),
            None => r.err().unwrap_or_else(|| err("connection_lost")),
        };
        Bye::Done.close(&c);
        Err(e)
    }
}
