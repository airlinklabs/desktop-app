//! Forwarded ports. A forward stays on until it is turned off, also when the connection breaks in between.

use crate::ask::{Emit, Event};
use crate::error::{Error, Result, err};
use crate::ssh::{Conn, Ssh};
use crate::util::lock;
use crate::vault::{Forward, ForwardKind};
use serde::Serialize;
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Connecting,
    On,
    Off,
}
#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub id: String,
    pub state: State,
    pub error: Option<Error>,
    /// The port that is really open, when any was asked for.
    pub port: u16,
}
struct Active {
    stop: CancellationToken,
    view: View,
}
pub struct Forwards {
    ssh: Arc<Ssh>,
    emit: Emit,
    on: Mutex<HashMap<String, Active>>,
}
/// Closes a port of the server that was opened for a forward.
struct Undo<'a>(&'a Conn, u32);
impl Drop for Undo<'_> {
    fn drop(&mut self) {
        lock(&self.0.remote).remove(&self.1);
    }
}

impl Forwards {
    pub fn new(ssh: Arc<Ssh>, emit: Emit) -> Self {
        Self { ssh, emit, on: Mutex::default() }
    }
    pub fn list(&self) -> Vec<View> {
        lock(&self.on).values().map(|a| a.view.clone()).collect()
    }
    pub fn stop(&self, id: &str) {
        if let Some(a) = lock(&self.on).remove(id) {
            a.stop.cancel();
            (self.emit)(Event::Forward(View { state: State::Off, error: None, ..a.view }));
        }
    }
    pub fn stop_all(&self) {
        let ids: Vec<_> = lock(&self.on).keys().cloned().collect();
        ids.iter().for_each(|i| self.stop(i));
    }
    pub fn start(self: &Arc<Self>, f: Forward) {
        self.stop(&f.id);
        let stop = CancellationToken::new();
        let view = View { id: f.id.clone(), state: State::Connecting, error: None, port: f.bind_port };
        lock(&self.on).insert(f.id.clone(), Active { stop: stop.clone(), view: view.clone() });
        (self.emit)(Event::Forward(view));
        let all = self.clone();
        tokio::spawn(async move {
            let (id, halt) = (f.id.clone(), stop.clone());
            let work = all.keep(f, &stop);
            tokio::select! {
                () = halt.cancelled() => {}
                e = work => {
                    // Only if it was not started again in the meantime.
                    if !halt.is_cancelled() && let Some(a) = lock(&all.on).remove(&id) {
                        (all.emit)(Event::Forward(View { state: State::Off, error: Some(e), ..a.view }));
                    }
                }
            }
        });
    }
    fn set(&self, stop: &CancellationToken, id: &str, state: State, port: u16) {
        if stop.is_cancelled() {
            return;
        }
        if let Some(a) = lock(&self.on).get_mut(id) {
            a.view = View { id: id.into(), state, error: None, port };
            (self.emit)(Event::Forward(a.view.clone()));
        }
    }
    /// Ends only with a reason that trying again does not change.
    async fn keep(&self, f: Forward, stop: &CancellationToken) -> Error {
        let mut wait = 1;
        let mut worked = false;
        loop {
            match self.once(&f, stop, &mut worked).await {
                // It worked before, so the connection broke or the computer slept.
                Err(e)
                    if worked
                        && !["login_failed", "key_refused", "host_key_rejected", "cancelled"]
                            .contains(&&*e.code) => {}
                Err(e) => return e,
                Ok(()) => wait = 1,
            }
            self.set(stop, &f.id, State::Connecting, f.bind_port);
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(60);
        }
    }
    /// Returns when the connection is gone.
    async fn once(&self, f: &Forward, stop: &CancellationToken, worked: &mut bool) -> Result<()> {
        let conn = self.ssh.get(&self.ssh.vault.host(&f.host)?).await?;
        let gone = async {
            while conn.alive() {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        };
        let bind = if f.bind_address.is_empty() { "127.0.0.1" } else { &f.bind_address };
        if f.kind == ForwardKind::Remote {
            let port = conn.handle.tcpip_forward(bind, f.bind_port.into()).await?;
            let port = if port == 0 { u32::from(f.bind_port) } else { port };
            lock(&conn.remote).insert(port, (f.address.clone(), f.port));
            let _undo = Undo(&conn, port);
            *worked = true;
            self.set(stop, &f.id, State::On, port as u16);
            let (c, halt, b) = (conn.clone(), stop.clone(), bind.to_owned());
            tokio::spawn(async move {
                halt.cancelled().await;
                let _ = c.handle.cancel_tcpip_forward(b, port).await;
            });
            gone.await;
            return Ok(());
        }
        let l = TcpListener::bind((bind, f.bind_port)).await?;
        *worked = true;
        self.set(stop, &f.id, State::On, l.local_addr()?.port());
        let accept = async {
            loop {
                let Ok((tcp, from)) = l.accept().await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let _ = tcp.set_nodelay(true);
                let (conn, to, stop) = (conn.clone(), (f.address.clone(), f.port), stop.clone());
                let dynamic = f.kind == ForwardKind::Dynamic;
                tokio::spawn(async move {
                    let work = async {
                        if dynamic {
                            socks(&conn, tcp).await
                        } else {
                            tunnel(&conn, tcp, to, from.port()).await
                        }
                    };
                    tokio::select! { () = stop.cancelled() => {} _ = work => {} }
                });
            }
        };
        tokio::select! { () = accept => {} () = gone => {} }
        Ok(())
    }
}
async fn tunnel(conn: &Conn, mut tcp: TcpStream, to: (String, u16), from: u16) -> Result<()> {
    let ch = conn.handle.channel_open_direct_tcpip(to.0, to.1.into(), "127.0.0.1", from.into()).await?;
    tokio::io::copy_bidirectional(&mut tcp, &mut ch.into_stream()).await?;
    Ok(())
}
/// SOCKS 5 without a password, for connections only. Names are looked up on the other side.
async fn socks(conn: &Conn, mut tcp: TcpStream) -> Result<()> {
    let to = tokio::time::timeout(Duration::from_secs(10), greet(&mut tcp))
        .await
        .map_err(|_| err("timeout"))??;
    let from = tcp.peer_addr()?.port();
    match conn.handle.channel_open_direct_tcpip(to.0, to.1.into(), "127.0.0.1", from.into()).await {
        Ok(ch) => {
            tcp.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            tokio::io::copy_bidirectional(&mut tcp, &mut ch.into_stream()).await?;
            Ok(())
        }
        Err(e) => {
            tcp.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            Err(e.into())
        }
    }
}
async fn greet(tcp: &mut TcpStream) -> Result<(String, u16)> {
    let bad = || err("not_socks");
    let mut h = [0; 2];
    tcp.read_exact(&mut h).await?;
    let mut methods = vec![0; h[1].into()];
    tcp.read_exact(&mut methods).await?;
    if h[0] != 5 {
        return Err(bad());
    }
    if !methods.contains(&0) {
        tcp.write_all(&[5, 0xff]).await?;
        return Err(bad());
    }
    tcp.write_all(&[5, 0]).await?;
    let mut r = [0; 4];
    tcp.read_exact(&mut r).await?;
    if r[0] != 5 || r[1] != 1 {
        tcp.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Err(bad());
    }
    let host = match r[3] {
        1 => {
            let mut a = [0; 4];
            tcp.read_exact(&mut a).await?;
            Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut a = vec![0; tcp.read_u8().await?.into()];
            tcp.read_exact(&mut a).await?;
            String::from_utf8(a).map_err(|_| bad())?
        }
        4 => {
            let mut a = [0; 16];
            tcp.read_exact(&mut a).await?;
            Ipv6Addr::from(a).to_string()
        }
        _ => return Err(bad()),
    };
    Ok((host, tcp.read_u16().await?))
}
