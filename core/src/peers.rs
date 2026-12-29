//! Direct connections between devices, wherever they are.
//!
//! Each device has a key of its own, and that key is its name: a connection only comes about when the other side
//! proves to hold the key that was asked for. QUIC with TLS 1.3 does this and encrypts everything.
//!
//! In the same network, devices find each other by the addresses they told each other and by a call into the
//! network. Everywhere else `iroh` finds them by their key: public servers of its makers know which relay a device
//! can be asked at, the relay introduces two devices, and both open a direct way through their routers. Where no
//! direct way exists, as between some mobile networks, the relay passes on the encrypted packets. It sees the keys
//! and addresses of the devices, and never what they say.

use crate::ask::{Asker, Event};
use crate::error::{Error, Result, err, fail};
use crate::share::Shares;
use crate::sync::{self, Items};
use crate::util::{lock, now, random};
use crate::vault::{Device, Me, Vault};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use futures_util::StreamExt;
use iroh::address_lookup::{DnsAddressLookup, PkarrPublisher, PkarrResolver};
use iroh::endpoint::{
    BindOpts, Connection, ConnectionError, Endpoint, PortmapperConfig, QuicTransportConfig, ReadExactError,
    RecvStream, SendStream, VarInt, WriteError, presets,
};
use iroh::tls::CaTlsConfig;
use iroh::{EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

const ALPN: &[u8] = b"airlink-peer/2";
/// Where devices listen for the call of another one in the same network. Not registered for anything.
const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 78);
const GROUP_PORT: u16 = 47_812;
const PAIR_TIME: Duration = Duration::from_secs(5 * 60);
/// How often this device looks whether it is in another network, and calls for devices that are missing
const TICK: Duration = Duration::from_secs(10);
/// Ticks until a missing device is dialed again. It dials too once it is there, so waiting longer costs nothing.
const PAUSES: [u32; 4] = [2, 3, 6, 30];
const MAX_FRAME: usize = 32 << 20;
/// Connections of strangers that did not say yet what they want
const STRANGERS: usize = 32;

/// Reasons for the end of a connection that the other side is told
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bye {
    Done = 0,
    Removed = 1,
    Refused = 2,
    Ended = 3,
    Expired = 4,
    Double = 5,
    Taken = 6,
}
impl Bye {
    pub fn close(self, c: &Connection) {
        c.close(VarInt::from_u32(self as u32), b"");
    }
}
/// The reason why a connection ended, as an error for the person.
pub fn why(c: &Connection) -> Error {
    match c.close_reason() {
        Some(ConnectionError::ApplicationClosed(a)) => err(match a.error_code.into_inner() {
            1 => "device_removed",
            2 => "share_refused",
            4 => "code_expired",
            6 => "share_taken",
            _ => "share_ended",
        }),
        _ => err("connection_lost"),
    }
}

// ── Keys ──────────────────────────────────────────────────────────────────────
fn key(me: &Me) -> Option<SecretKey> {
    let seed: [u8; 32] = hex::decode(&me.seed).ok()?.try_into().ok()?;
    Some(SecretKey::from_bytes(&seed))
}
/// The public key of this device in hex, once it has one.
pub fn own_id(me: &Me) -> Option<String> {
    key(me).map(|k| hex::encode(k.public().as_bytes()))
}
fn endpoint_id(id: &str) -> Option<EndpointId> {
    EndpointId::from_bytes(&hex::decode(id).ok()?.try_into().ok()?).ok()
}
pub fn peer(c: &Connection) -> String {
    hex::encode(c.remote_id().as_bytes())
}
/// Whether a relay passes on what is said, because there is no direct way (yet).
fn relayed(c: &Connection) -> bool {
    c.paths().iter().any(|p| p.is_selected() && p.is_relay())
}

// ── Codes ─────────────────────────────────────────────────────────────────────
/// What a QR code or a link carries: whom to call, where, and the proof of having seen the code.
#[derive(Clone, PartialEq, Debug)]
pub struct Ticket {
    pub id: String,
    pub secret: [u8; 16],
    pub addresses: Vec<SocketAddr>,
}
impl Ticket {
    pub fn text(&self, kind: &str) -> String {
        let mut b = vec![1];
        b.extend(hex::decode(&self.id).unwrap_or_default());
        b.extend(self.secret);
        for a in &self.addresses {
            match a.ip() {
                IpAddr::V4(i) => {
                    b.push(4);
                    b.extend(i.octets());
                }
                IpAddr::V6(i) => {
                    b.push(6);
                    b.extend(i.octets());
                }
            }
            b.extend(a.port().to_be_bytes());
        }
        format!("airlink://{kind}/{}", B64.encode(b))
    }
    pub fn parse(text: &str, kind: &str) -> Result<Self> {
        let text: String = text.split_whitespace().collect();
        let read = || {
            let b =
                B64.decode(text.strip_prefix(&format!("airlink://{kind}/"))?.trim_end_matches('/')).ok()?;
            let (&[1], b) = b.split_first_chunk::<1>()? else { return None };
            let (id, b) = b.split_first_chunk::<32>()?;
            let (secret, mut b) = b.split_first_chunk::<16>()?;
            let mut addresses = vec![];
            while let Some((&k, rest)) = b.split_first() {
                let (ip, rest): (IpAddr, _) = match k {
                    4 => rest.split_first_chunk::<4>().map(|(i, r)| (Ipv4Addr::from(*i).into(), r))?,
                    6 => rest.split_first_chunk::<16>().map(|(i, r)| (Ipv6Addr::from(*i).into(), r))?,
                    _ => return None,
                };
                let (port, rest) = rest.split_first_chunk::<2>()?;
                addresses.push(SocketAddr::new(ip, u16::from_be_bytes(*port)));
                b = rest;
            }
            // Someone else's code must not turn this device into a source of traffic to many places.
            (addresses.len() <= 16).then(|| Self { id: hex::encode(id), secret: *secret, addresses })
        };
        read().ok_or_else(|| err("code_invalid"))
    }
}
/// Compares without telling by the time it takes how much was right.
pub fn same(a: &[u8; 16], b: &str) -> bool {
    let Ok(b) = hex::decode(b) else { return false };
    b.len() == 16 && a.iter().zip(&b).fold(0, |n, (x, y)| n | (x ^ y)) == 0
}

// ── Messages ──────────────────────────────────────────────────────────────────
#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Hello {
    /// A new device that saw the code
    Pair { secret: String, device: Device },
    /// A device that belongs together with this one
    Sync,
    /// Somebody who wants to see a shared terminal
    Watch { secret: String, name: String },
}
pub async fn send(s: &mut SendStream, kind: u8, data: &[u8]) -> Result<()> {
    let lost = |e: WriteError| fail("connection_lost", e);
    let n = u32::try_from(data.len()).map_err(|_| err("too_large"))?;
    s.write_all(&n.to_be_bytes()).await.map_err(lost)?;
    s.write_all(&[kind]).await.map_err(lost)?;
    s.write_all(data).await.map_err(lost)
}
/// Nothing at the proper end of the stream.
pub async fn receive(r: &mut RecvStream, max: usize) -> Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0; 5];
    match r.read_exact(&mut head).await {
        Ok(()) => {}
        Err(ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(fail("connection_lost", e)),
    }
    let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if n > max {
        return Err(err("too_large"));
    }
    // Grows with what really arrives, not with what was announced.
    let mut data = Vec::with_capacity(n.min(64 << 10));
    while data.len() < n {
        match r.read_chunk(n - data.len()).await {
            Ok(Some(c)) => data.extend_from_slice(&c),
            Ok(None) => return Err(err("connection_lost")),
            Err(e) => return Err(fail("connection_lost", e)),
        }
    }
    Ok(Some((head[4], data)))
}
pub async fn hello(s: &mut SendStream, h: &Hello) -> Result<()> {
    send(s, 0, &serde_json::to_vec(h)?).await
}

// ── Network ───────────────────────────────────────────────────────────────────
/// Which ways a device may use. Everything but `All` is for tests on one machine.
#[derive(Clone, Default)]
pub enum Ways {
    #[default]
    All,
    Loopback,
    /// Only over this relay, as if every network in between was closed
    Relay(RelayUrl),
}
struct Net {
    id: String,
    end: Endpoint,
    port: u16,
    stop: CancellationToken,
    poke: Notify,
    strangers: Arc<tokio::sync::Semaphore>,
}
impl Drop for Net {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
struct Pairing {
    secret: [u8; 16],
    until: std::time::Instant,
}
struct Live {
    conn: Connection,
    /// This device made the connection.
    mine: bool,
}
pub struct Peers {
    pub vault: Arc<Vault>,
    pub asker: Arc<Asker>,
    pub shares: Shares,
    /// How this device is called unless the person chose something else
    name: Mutex<String>,
    net: tokio::sync::Mutex<Option<Arc<Net>>>,
    live: Mutex<HashMap<String, Live>>,
    dialing: Mutex<HashSet<String>>,
    pairing: Mutex<Option<Pairing>>,
    /// Devices that somebody waits for, and the way to tell where they were heard
    calls: Mutex<HashMap<String, mpsc::Sender<SocketAddr>>>,
    ways: Mutex<Ways>,
}
/// Forgets who was waited for, also when the wait was given up.
struct Expect<'a>(&'a Peers, String);
impl Drop for Expect<'_> {
    fn drop(&mut self) {
        lock(&self.0.calls).remove(&self.1);
    }
}

async fn bind(me: &Me, port: u16, ways: Ways) -> Result<Endpoint> {
    let bad = |e: &dyn std::fmt::Display| fail("peer_network", e);
    let transport = QuicTransportConfig::builder()
        .keep_alive_interval(Duration::from_secs(5))
        .max_idle_timeout(Some(VarInt::from_u32(20_000).into()))
        .max_concurrent_bidi_streams(VarInt::from_u32(8))
        .max_concurrent_uni_streams(VarInt::from_u32(0));
    let mut b = Endpoint::builder(presets::Minimal)
        .secret_key(key(me).ok_or_else(|| err("vault_damaged"))?)
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport.build())
        .clear_ip_transports();
    if me.quiet || !matches!(ways, Ways::All) {
        b = b.portmapper_config(PortmapperConfig::Disabled);
    }
    b = match ways {
        // Published is only the relay of this device, not its addresses.
        Ways::All => b
            .relay_mode(RelayMode::Default)
            .address_lookup(PkarrPublisher::n0_dns())
            .address_lookup(PkarrResolver::n0_dns())
            .address_lookup(DnsAddressLookup::n0_dns())
            .ca_tls_config(CaTlsConfig::embedded().with_extra_roots(crate::panel::system_roots()))
            .proxy_from_env()
            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
            .map_err(|e| bad(&e))?
            .bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), BindOpts::default().set_is_required(false))
            .map_err(|e| bad(&e))?,
        Ways::Loopback => {
            b.relay_mode(RelayMode::Disabled).bind_addr((Ipv4Addr::LOCALHOST, port)).map_err(|e| bad(&e))?
        }
        Ways::Relay(url) => b.relay_mode(RelayMode::custom([url])),
    };
    b.bind().await.map_err(|e| bad(&e))
}
fn networks() -> Vec<if_addrs::Interface> {
    // Networks of containers and virtual machines lead nowhere for another device.
    let inner = ["docker", "br-", "veth", "virbr", "vEthernet", "vmnet", "lxc", "cni"];
    let mut all = if_addrs::get_if_addrs().unwrap_or_default();
    all.retain(|i| !i.is_loopback() && !inner.iter().any(|n| i.name.starts_with(n)));
    all
}
/// Whether an address is one of the internet.
fn global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(i) => {
            let [a, b, ..] = i.octets();
            !(i.is_private()
                || i.is_loopback()
                || i.is_link_local()
                || i.is_unspecified()
                || i.is_multicast())
                && !(a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(i) => i.segments()[0] & 0xe000 == 0x2000,
    }
}
/// Addresses of this device that another one could use, the most promising first.
fn addresses(port: u16) -> Vec<SocketAddr> {
    let mut all: Vec<IpAddr> = networks()
        .iter()
        .map(|i| i.ip())
        .filter(|i| match i {
            IpAddr::V4(i) => !i.is_link_local(),
            IpAddr::V6(i) => !(i.is_unicast_link_local() || i.is_multicast()),
        })
        .collect();
    all.sort_by_key(|i| (i.is_ipv6(), !global(*i), *i));
    all.dedup();
    let (v4, v6): (Vec<_>, Vec<_>) = all.into_iter().partition(IpAddr::is_ipv4);
    v4.into_iter().take(5).chain(v6.into_iter().take(4)).map(|i| SocketAddr::new(i, port)).collect()
}
/// Recognizes a device by its key without telling the network who it is.
fn tag(id: &str, nonce: &[u8]) -> [u8; 8] {
    let d = Sha256::new().chain_update(b"airlink here 1").chain_update(id).chain_update(nonce).finalize();
    std::array::from_fn(|i| d[i])
}
impl Net {
    fn addresses(&self, ways: &Ways) -> Vec<SocketAddr> {
        match ways {
            Ways::All => addresses(self.port),
            Ways::Loopback => vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), self.port)],
            Ways::Relay(_) => vec![],
        }
    }
    /// Calls into the own networks: whoever waits for this device now knows where it is.
    fn call_out(&self) {
        let nonce = random::<8>();
        let text = [&b"ALN2"[..], &nonce, &tag(&self.id, &nonce), &self.port.to_be_bytes()].concat();
        for i in networks() {
            if let IpAddr::V4(ip) = i.ip()
                && let Ok(s) = UdpSocket::bind((ip, 0))
            {
                let _ = SockRef::from(&s).set_multicast_if_v4(&ip);
                let _ = s.send_to(&text, (GROUP, GROUP_PORT));
            }
        }
    }
}
fn listener() -> std::io::Result<tokio::net::UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), GROUP_PORT).into())?;
    tokio::net::UdpSocket::from_std(s.into())
}
impl Peers {
    pub fn new(vault: Arc<Vault>, asker: Arc<Asker>, name: String) -> Arc<Self> {
        Arc::new(Self {
            vault,
            asker,
            shares: Shares::default(),
            name: Mutex::new(name),
            net: Default::default(),
            live: Mutex::default(),
            dialing: Mutex::default(),
            pairing: Mutex::default(),
            calls: Mutex::default(),
            ways: Mutex::default(),
        })
    }
    /// For tests
    pub fn set_ways(&self, w: Ways) {
        *lock(&self.ways) = w;
    }
    fn ways(&self) -> Ways {
        lock(&self.ways).clone()
    }
    pub fn set_name(&self, n: String) {
        *lock(&self.name) = n;
    }
    pub fn name(&self) -> String {
        let own = self.vault.read(|d| d.me.name.clone()).unwrap_or_default();
        if own.is_empty() { lock(&self.name).clone() } else { own }
    }
    /// Goes online if there is anybody to talk to. Until then the app listens to nobody.
    pub async fn resume(self: &Arc<Self>) -> Result<()> {
        if self.vault.read(|d| d.devices.len() > 1)? {
            self.net().await?;
        }
        Ok(())
    }
    pub async fn stop(&self) {
        self.shares.clear();
        *lock(&self.pairing) = None;
        if let Some(n) = self.net.lock().await.take() {
            n.stop.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(3), n.end.close()).await;
        }
        lock(&self.live).clear();
    }
    async fn net(self: &Arc<Self>) -> Result<Arc<Net>> {
        let mut slot = self.net.lock().await;
        if let Some(n) = slot.as_ref() {
            return Ok(n.clone());
        }
        let mut me = self.vault.read(|d| d.me.clone())?;
        if own_id(&me).is_none() {
            me.seed = hex::encode(random::<32>());
        }
        // The same port each time, so others still find the way. Another one if somebody else has it.
        let end = match bind(&me, me.port, self.ways()).await {
            Err(_) if me.port != 0 => bind(&me, 0, self.ways()).await?,
            r => r?,
        };
        let port = end.bound_sockets().iter().find(|a| a.is_ipv4()).map_or(0, SocketAddr::port);
        me.port = port;
        let n = Arc::new(Net {
            id: own_id(&me).ok_or_else(|| err("vault_damaged"))?,
            end,
            port,
            stop: CancellationToken::new(),
            poke: Notify::new(),
            strangers: Arc::new(tokio::sync::Semaphore::new(STRANGERS)),
        });
        self.vault.change(|d| {
            d.me = me;
            Ok(())
        })?;
        self.run(&n);
        *slot = Some(n.clone());
        Ok(n)
    }
    // Not part of `net`, because the work that starts here calls it again.
    fn run(self: &Arc<Self>, n: &Arc<Net>) {
        tokio::spawn(self.clone().accept(n.clone()));
        tokio::spawn(self.clone().rounds(Arc::downgrade(n), n.stop.clone()));
        if matches!(self.ways(), Ways::All) {
            tokio::spawn(self.clone().listen(n.stop.clone()));
        }
    }
    /// Tells the others where this device is, if that changed.
    fn announce(&self, n: &Net) {
        let (name, at) = (self.name(), n.addresses(&self.ways()));
        let at: Vec<String> = at.iter().map(ToString::to_string).collect();
        let is = self.vault.read(|d| {
            d.devices.is_empty()
                || d.devices.iter().any(|x| x.id == n.id && x.name == name && x.addresses == at)
        });
        if is.unwrap_or(true) {
            return;
        }
        let _ = self.vault.change(|d| {
            match d.devices.iter_mut().find(|x| x.id == n.id) {
                Some(x) => (x.name, x.addresses) = (name, at),
                None => d.devices.push(Device {
                    id: n.id.clone(),
                    name,
                    os: std::env::consts::OS.into(),
                    addresses: at,
                    added: now(),
                }),
            }
            Ok(())
        });
    }
    fn open_to_others(&self) -> bool {
        let mut p = lock(&self.pairing);
        if p.as_ref().is_some_and(|p| p.until < std::time::Instant::now()) {
            *p = None;
        }
        p.is_some() || self.shares.any()
    }
    /// Calls and dials again and again for as long as somebody is missing.
    async fn rounds(self: Arc<Self>, net: std::sync::Weak<Net>, stop: CancellationToken) {
        let all = matches!(self.ways(), Ways::All);
        let (mut ticks, mut pause) = (0, 0);
        let mut place = addresses(0);
        loop {
            let Some(n) = net.upgrade() else { return };
            let now = addresses(0);
            if all && now != place {
                // Android does not tell by itself that the phone went from Wi-Fi to mobile data.
                place = now;
                n.end.network_change().await;
                (ticks, pause) = (0, 0);
            }
            self.announce(&n);
            let missing: Vec<Device> = self
                .vault
                .read(|d| d.devices.iter().filter(|x| x.id != n.id).cloned().collect())
                .unwrap_or_default();
            let missing: Vec<_> =
                missing.into_iter().filter(|d| !lock(&self.live).contains_key(&d.id)).collect();
            let open = self.open_to_others();
            if all && (open || !missing.is_empty()) {
                n.call_out();
            }
            if missing.is_empty() {
                (ticks, pause) = (0, 0);
            } else if ticks == 0 {
                ticks = PAUSES[pause];
                pause = (pause + 1).min(PAUSES.len() - 1);
                for d in missing {
                    let at = d.addresses.iter().take(16).filter_map(|a| a.parse().ok()).collect();
                    tokio::spawn(self.clone().meet(d.id, at));
                }
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = n.poke.notified() => (ticks, pause) = (0, 0),
                () = tokio::time::sleep(if open { Duration::from_secs(2) } else { TICK }) => {
                    if !open {
                        ticks = ticks.saturating_sub(1);
                    }
                }
            }
        }
    }
    /// Hears the calls of others in the same network.
    async fn listen(self: Arc<Self>, stop: CancellationToken) {
        let Ok(s) = listener() else { return };
        let mut joined = HashSet::new();
        let mut b = [0; 64];
        loop {
            for i in networks() {
                if let IpAddr::V4(ip) = i.ip()
                    && !joined.contains(&ip)
                    && s.join_multicast_v4(GROUP, ip).is_ok()
                {
                    joined.insert(ip);
                }
            }
            let r = tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_secs(30)) => continue,
                r = s.recv_from(&mut b) => r,
            };
            let Ok((22, mut from)) = r else {
                if r.is_err() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                continue;
            };
            if &b[..4] != b"ALN2" {
                continue;
            }
            from.set_port(u16::from_be_bytes([b[20], b[21]]));
            let is = |id: &str| tag(id, &b[4..12]) == b[12..20];
            let wanted = lock(&self.calls).iter().find(|(id, _)| is(id)).map(|(_, tx)| tx.clone());
            if let Some(tx) = wanted {
                let _ = tx.try_send(from);
                continue;
            }
            let own = self.vault.read(|d| d.devices.iter().find(|x| is(&x.id)).map(|x| x.id.clone()));
            if let Ok(Some(id)) = own
                && !lock(&self.live).contains_key(&id)
            {
                tokio::spawn(self.clone().meet(id, vec![from]));
            }
        }
    }
    /// One try to reach a device that belongs to this one.
    async fn meet(self: Arc<Self>, id: String, at: Vec<SocketAddr>) {
        let own = self.vault.read(|d| own_id(&d.me)).ok().flatten();
        if own.as_ref() == Some(&id) || !lock(&self.dialing).insert(id.clone()) {
            return;
        }
        let r = self.reach(&id, at, Duration::from_secs(20)).await;
        lock(&self.dialing).remove(&id);
        let Ok(c) = r else { return };
        let work = async {
            let (mut s, r) = c.open_bi().await.map_err(|e| fail("connection_lost", e))?;
            hello(&mut s, &Hello::Sync).await?;
            self.sync(&c, true, false, s, r).await
        };
        let _ = work.await;
        self.farewell(&c);
    }
    /// If the others took this device out, it starts over with a new key, so it can be added again.
    fn farewell(&self, c: &Connection) {
        if why(c).is("device_removed") {
            self.start_over();
        }
    }
    fn start_over(&self) {
        let r = self.vault.change(|d| {
            d.me.seed = String::new();
            d.devices.clear();
            Ok(())
        });
        let _ = r.and_then(|()| {
            self.vault.change(|d| {
                d.stamps.retain(|k, _| !k.starts_with("device:"));
                Ok(())
            })
        });
        (self.asker.emit)(Event::Unpaired);
        (self.asker.emit)(Event::Changed);
    }
    /// A connection to exactly this device, over whatever way works first.
    pub(crate) async fn reach(
        self: &Arc<Self>,
        id: &str,
        at: Vec<SocketAddr>,
        patience: Duration,
    ) -> Result<Connection> {
        let n = self.net().await?;
        if n.id == id {
            return Err(err("code_own"));
        }
        let who = endpoint_id(id).ok_or_else(|| err("code_invalid"))?;
        let (tx, mut heard) = mpsc::channel(8);
        lock(&self.calls).insert(id.into(), tx);
        let _forget = Expect(self, id.into());
        let mut to = EndpointAddr::new(who);
        if let Ways::Relay(url) = self.ways() {
            to = to.with_relay_url(url);
        }
        for a in at {
            to = to.with_ip_addr(a);
        }
        let mut tries = JoinSet::new();
        let dial = |tries: &mut JoinSet<Option<Connection>>, to: EndpointAddr| {
            let end = n.end.clone();
            tries.spawn(async move {
                tokio::time::timeout(Duration::from_secs(10), end.connect(to, ALPN)).await.ok()?.ok()
            });
        };
        // The other side may just have started, and nobody knows yet where it is. A new try asks again.
        let mut again = tokio::time::interval(Duration::from_millis(2500));
        let end = tokio::time::sleep(patience);
        tokio::pin!(end);
        loop {
            tokio::select! {
                () = &mut end => return Err(err("peer_unreachable")),
                () = n.stop.cancelled() => return Err(err("cancelled")),
                Some(a) = heard.recv() => {
                    if to.addrs.len() < 32 && !to.ip_addrs().any(|x| *x == a) {
                        to = to.with_ip_addr(a);
                        dial(&mut tries, to.clone());
                    }
                }
                _ = again.tick() => dial(&mut tries, to.clone()),
                Some(r) = tries.join_next() => if let Ok(Some(c)) = r {
                    return Ok(c);
                },
            }
        }
    }

    // ── Being called ──────────────────────────────────────────────────────────
    async fn accept(self: Arc<Self>, n: Arc<Net>) {
        let (e, stop, strangers) = (n.end.clone(), n.stop.clone(), n.strangers.clone());
        drop(n);
        loop {
            let i = tokio::select! {
                () = stop.cancelled() => return,
                i = e.accept() => i,
            };
            let Some(i) = i else { return };
            let Ok(place) = strangers.clone().try_acquire_owned() else {
                i.refuse();
                continue;
            };
            // The sender of the first packet could be made up. Under load it has to answer first.
            if strangers.available_permits() < STRANGERS / 2 && !i.remote_addr_validated() {
                let _ = i.retry();
                continue;
            }
            let me = self.clone();
            tokio::spawn(async move {
                let limit = Duration::from_secs(10);
                if let Ok(c) = i.accept()
                    && let Ok(Ok(c)) = tokio::time::timeout(limit, c).await
                {
                    me.serve(c, place).await;
                }
            });
        }
    }
    /// Answers what the other side of a connection begins.
    async fn serve(self: Arc<Self>, c: Connection, place: tokio::sync::OwnedSemaphorePermit) {
        let mut place = Some(place);
        let id = peer(&c);
        loop {
            // Whoever does not say what they want is a stranger and has to be quick.
            let limit = Duration::from_secs(if place.is_some() { 10 } else { 86_400 * 365 });
            let Ok(Ok((s, mut r))) = tokio::time::timeout(limit, c.accept_bi()).await else {
                if place.is_some() {
                    Bye::Refused.close(&c);
                }
                return;
            };
            let first = tokio::time::timeout(Duration::from_secs(10), receive(&mut r, 8 << 10)).await;
            let h = first.ok().and_then(Result::ok).flatten().filter(|f| f.0 == 0);
            let Some(h) = h.and_then(|f| serde_json::from_slice::<Hello>(&f.1).ok()) else {
                return Bye::Refused.close(&c);
            };
            place = None;
            match h {
                Hello::Pair { secret, device } => {
                    tokio::spawn(self.clone().paired(c.clone(), id.clone(), secret, device, s, r));
                }
                Hello::Sync => {
                    let ok = self.vault.read(|d| d.devices.iter().any(|x| x.id == id)).unwrap_or(false);
                    if !ok {
                        return self.turn_away(&c, &id);
                    }
                    let (me, c) = (self.clone(), c.clone());
                    tokio::spawn(async move {
                        let _ = me.sync(&c, false, false, s, r).await;
                        me.farewell(&c);
                    });
                }
                Hello::Watch { secret, name } => {
                    tokio::spawn(self.clone().watched(c.clone(), id.clone(), secret, name, s, r));
                }
            }
        }
    }
    /// Says goodbye to a device that is not known, and tells one that was removed why.
    fn turn_away(&self, c: &Connection, id: &str) {
        let gone = self.vault.read(|d| d.stamps.get(&format!("device:{id}")).is_some_and(|s| s.gone));
        if gone.unwrap_or(false) { Bye::Removed.close(c) } else { Bye::Refused.close(c) }
    }

    // ── Devices ───────────────────────────────────────────────────────────────
    /// A code that adds one device. It works once and for a few minutes.
    pub async fn invite(self: &Arc<Self>) -> Result<String> {
        let n = self.net().await?;
        let secret = random::<16>();
        *lock(&self.pairing) = Some(Pairing { secret, until: std::time::Instant::now() + PAIR_TIME });
        n.poke.notify_one();
        Ok(Ticket { id: n.id.clone(), secret, addresses: n.addresses(&self.ways()) }.text("pair"))
    }
    pub fn uninvite(&self) {
        *lock(&self.pairing) = None;
    }
    async fn paired(
        self: Arc<Self>,
        c: Connection,
        id: String,
        secret: String,
        mut device: Device,
        mut s: SendStream,
        r: RecvStream,
    ) {
        let gone = self.vault.read(|d| d.stamps.get(&format!("device:{id}")).is_some_and(|s| s.gone));
        if gone.unwrap_or(true) {
            return Bye::Removed.close(&c);
        }
        {
            let mut p = lock(&self.pairing);
            let ok =
                p.as_ref().is_some_and(|p| p.until > std::time::Instant::now() && same(&p.secret, &secret));
            if !ok {
                return Bye::Expired.close(&c);
            }
            *p = None;
        }
        device.id = id.clone();
        device.name = clean(&device.name);
        device.added = now();
        let name = device.name.clone();
        let r = async {
            let n = self.net().await?;
            self.vault.change(|d| {
                d.devices.retain(|x| x.id != id);
                d.devices.push(device);
                Ok(())
            })?;
            self.announce(&n);
            send(&mut s, 1, b"").await?;
            (self.asker.emit)(Event::Paired { name });
            (self.asker.emit)(Event::Changed);
            self.sync(&c, false, true, s, r).await
        };
        let _ = r.await;
        self.farewell(&c);
    }
    /// Joins the devices of whoever made the code.
    pub async fn join(self: &Arc<Self>, code: &str) -> Result<String> {
        let t = Ticket::parse(code, "pair")?;
        for again in [false, true] {
            let c = self.reach(&t.id, t.addresses.clone(), Duration::from_secs(45)).await?;
            let n = self.net().await?;
            let (mut s, mut r) = c.open_bi().await.map_err(|e| fail("connection_lost", e))?;
            let at = n.addresses(&self.ways());
            let device = Device {
                id: n.id.clone(),
                name: self.name(),
                os: std::env::consts::OS.into(),
                addresses: at.iter().map(ToString::to_string).collect(),
                added: now(),
            };
            hello(&mut s, &Hello::Pair { secret: hex::encode(t.secret), device: device.clone() }).await?;
            match tokio::time::timeout(Duration::from_secs(10), receive(&mut r, 8 << 10)).await {
                Ok(Ok(Some((1, _)))) => {}
                _ => {
                    let e = why(&c);
                    // The others removed this device once. With a new key it is a new one.
                    if e.is("device_removed") && !again {
                        self.stop().await;
                        self.start_over();
                        continue;
                    }
                    return Err(e);
                }
            }
            self.vault.change(|d| {
                d.devices.retain(|x| x.id != n.id);
                d.devices.push(device);
                Ok(())
            })?;
            let (me, id) = (self.clone(), t.id.clone());
            let (tx, first) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let _ = me.sync_until(&c, true, true, s, r, Some(tx)).await;
                me.farewell(&c);
            });
            // The list should be there when the person sees that it worked.
            let _ = tokio::time::timeout(Duration::from_secs(10), first).await;
            return self
                .vault
                .read(|d| d.devices.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default());
        }
        Err(err("device_removed"))
    }
    /// Takes a device out, for all others too. Taking out this one leaves them.
    pub async fn remove(self: &Arc<Self>, id: &str) -> Result<()> {
        let own = self.vault.read(|d| own_id(&d.me))?;
        self.vault.change(|d| {
            d.devices.retain(|x| x.id != id);
            Ok(())
        })?;
        if own.as_deref() == Some(id) {
            // A moment for the others to hear it. Who is away keeps this device in the list, but it no longer has
            // the key that it is known by.
            tokio::time::sleep(Duration::from_millis(700)).await;
            self.stop().await;
            self.start_over();
        } else {
            let live = lock(&self.live).remove(id);
            if let Some(l) = live {
                Bye::Removed.close(&l.conn);
            }
        }
        (self.asker.emit)(Event::Changed);
        Ok(())
    }
    pub async fn rename(self: &Arc<Self>, name: &str) -> Result<()> {
        self.vault.change(|d| {
            d.me.name = clean(name);
            Ok(())
        })?;
        if let Some(n) = self.net.lock().await.as_ref() {
            self.announce(n);
        }
        Ok(())
    }
    /// Whether the router may be asked for an open port.
    pub async fn set_router(self: &Arc<Self>, on: bool) -> Result<()> {
        self.vault.change(|d| {
            d.me.quiet = !on;
            Ok(())
        })?;
        self.stop().await;
        self.resume().await
    }
    pub fn view(&self) -> Result<Value> {
        let (me, quiet) = self.vault.read(|d| (own_id(&d.me), d.me.quiet))?;
        let live = lock(&self.live);
        Ok(json!({
            "me": me,
            "name": self.name(),
            "live": live.keys().collect::<Vec<_>>(),
            "relayed": live.iter().filter(|(_, l)| relayed(&l.conn)).map(|(id, _)| id).collect::<Vec<_>>(),
            "router": !quiet,
        }))
    }
    pub(crate) async fn ticket(self: &Arc<Self>, secret: [u8; 16]) -> Result<Ticket> {
        let n = self.net().await?;
        n.poke.notify_one();
        Ok(Ticket { id: n.id.clone(), secret, addresses: n.addresses(&self.ways()) })
    }

    // ── Keeping the same ──────────────────────────────────────────────────────
    async fn sync(
        self: &Arc<Self>,
        c: &Connection,
        mine: bool,
        new: bool,
        s: SendStream,
        r: RecvStream,
    ) -> Result<()> {
        self.sync_until(c, mine, new, s, r, None).await
    }
    async fn sync_until(
        self: &Arc<Self>,
        c: &Connection,
        mine: bool,
        mut new: bool,
        mut s: SendStream,
        mut r: RecvStream,
        mut first: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Result<()> {
        let id = peer(c);
        let own = self.net().await?.id.clone();
        {
            // Both may have dialed at the same time. Of two connections, both ends keep the same one.
            let mut live = lock(&self.live);
            if let Some(l) = live.get(&id)
                && l.conn.close_reason().is_none()
                && l.mine != mine
                && mine != (own < id)
            {
                drop(live);
                Bye::Double.close(c);
                return Ok(());
            }
            if let Some(l) = live.insert(id.clone(), Live { conn: c.clone(), mine }) {
                Bye::Double.close(&l.conn);
            }
        }
        (self.asker.emit)(Event::Devices);
        let (tx, mut frames) = mpsc::channel(4);
        let reader = tokio::spawn(async move {
            while let Ok(Some(f)) = receive(&mut r, MAX_FRAME).await {
                if tx.send(f).await.is_err() {
                    return;
                }
            }
        });
        let mut changes = self.vault.changes.subscribe();
        // What the other side has for sure
        let mut there = Items::new();
        let work = async {
            loop {
                changes.borrow_and_update();
                let all = self.vault.read(sync::items)?;
                if !new && !all.get(&format!("device:{id}")).is_some_and(|i| i.value.is_some()) {
                    Bye::Removed.close(c);
                    return Ok(());
                }
                let news: Items = all.into_iter().filter(|(k, i)| sync::beats(k, i, there.get(k))).collect();
                if !news.is_empty() {
                    send(&mut s, 2, &serde_json::to_vec(&news)?).await?;
                    there.extend(news);
                }
                tokio::select! {
                    f = frames.recv() => {
                        let Some((2, b)) = f else { return Err(err("connection_lost")) };
                        let theirs: Items = serde_json::from_slice(&b)?;
                        for (k, i) in &theirs {
                            if sync::beats(k, i, there.get(k)) {
                                there.insert(k.clone(), i.clone());
                            }
                        }
                        let mut changed = self.vault.merge(theirs)?;
                        if std::mem::take(&mut new) {
                            self.vault.change(|d| {
                                sync::tidy(d);
                                Ok(())
                            })?;
                            changed.push("panel:".into());
                        }
                        if let Some(f) = first.take() {
                            let _ = f.send(());
                        }
                        if !changed.is_empty() {
                            (self.asker.emit)(Event::Merged(changed));
                            (self.asker.emit)(Event::Changed);
                        }
                        // The others took this device out while it was away.
                        if !self.vault.read(|d| d.devices.iter().any(|x| x.id == own))? {
                            self.start_over();
                            return Ok(());
                        }
                    }
                    r = changes.changed() => {
                        r.map_err(|_| err("vault_locked"))?;
                        // Several changes in a row go over together.
                        tokio::time::sleep(Duration::from_millis(150)).await;
                    }
                }
            }
        };
        // A connection often starts over a relay and soon finds a direct way.
        let way = async {
            let (mut paths, mut was) = (c.paths_stream(), relayed(c));
            while paths.next().await.is_some() {
                if std::mem::replace(&mut was, relayed(c)) != was {
                    (self.asker.emit)(Event::Devices);
                }
            }
            std::future::pending::<()>().await;
        };
        let r = tokio::select! {
            r = work => r,
            _ = c.closed() => Ok(()),
            () = way => Ok(()),
        };
        reader.abort();
        {
            let mut live = lock(&self.live);
            if live.get(&id).is_some_and(|l| l.conn.stable_id() == c.stable_id()) {
                live.remove(&id);
            }
        }
        if c.close_reason().is_none() {
            Bye::Done.close(c);
        }
        (self.asker.emit)(Event::Devices);
        r
    }
}
/// A name that another device chose, safe to show.
pub fn clean(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control()).take(40).collect();
    n.trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes() {
        let t = Ticket {
            id: "ab".repeat(32),
            secret: random(),
            addresses: vec!["192.168.1.5:4000".parse().unwrap(), "[2001:db8::1]:4000".parse().unwrap()],
        };
        let text = t.text("pair");
        assert_eq!(Ticket::parse(&format!("{} \n{}", &text[..40], &text[40..]), "pair").unwrap(), t);
        assert!(Ticket::parse(&text, "watch").is_err());
        assert!(Ticket::parse(&text[..text.len() - 3], "pair").is_err());
        assert!(same(&t.secret, &hex::encode(t.secret)) && !same(&t.secret, "00"));
    }
    #[test]
    fn a_key_is_a_name() {
        // The first test of RFC 8032
        let seed = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60".into();
        let id = own_id(&Me { seed, ..Default::default() }).unwrap();
        assert_eq!(id, "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        assert!(endpoint_id(&id).is_some());
        assert!(own_id(&Me::default()).is_none());
    }
    #[test]
    fn who_is_outside() {
        for (ip, out) in [
            ("10.1.1.1", false),
            ("100.72.0.1", false),
            ("8.8.8.8", true),
            ("fe80::1", false),
            ("2a02::1", true),
            ("fd00::1", false),
        ] {
            assert_eq!(global(ip.parse().unwrap()), out, "{ip}");
        }
    }
}
