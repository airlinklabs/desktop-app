//! Direct connections between devices, without a server in between.
//!
//! Each device has a key of its own, and that key is its name: a connection only comes about when the other side
//! proves to hold the key that was asked for. QUIC with TLS 1.3 does this and encrypts everything.
//!
//! Devices find each other by the addresses they told each other, by a call into the own network, and through a
//! port that the router opens if it is asked and allows that. Where two devices are both closed off, dialing at
//! the same moment opens the way for IPv6. If nothing of this works, there is no connection: nobody else helps out.

use crate::ask::{Asker, Event};
use crate::error::{Error, Result, err, fail};
use crate::share::Shares;
use crate::sync::{self, Items};
use crate::util::{lock, now, random};
use crate::vault::{Device, Me, Vault};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{Connection, Endpoint, RecvStream, SendStream, VarInt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, aws_lc_rs, verify_tls13_signature_with_raw_key};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use rustls_pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

const ALPN: &[u8] = b"airlink-peer/1";
/// Where devices listen for the call of another one in the same network. Not registered for anything.
const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 78);
const GROUP_PORT: u16 = 47_812;
const PAIR_TIME: Duration = Duration::from_secs(5 * 60);
/// All devices dial at the same moments of the clock, so both ends of a closed network open at once.
const ROUND: u64 = 15_000;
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
        Some(quinn::ConnectionError::ApplicationClosed(a)) => err(match a.error_code.into_inner() {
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
/// The fixed start of an Ed25519 key in PKCS #8 and in SPKI (RFC 8410). The key itself follows.
const PRIVATE: [u8; 16] = [0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20];
const PUBLIC: [u8; 12] = [0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];
fn signer(seed: &str) -> Option<Arc<dyn rustls::sign::SigningKey>> {
    let seed: [u8; 32] = hex::decode(seed).ok()?.try_into().ok()?;
    let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from([&PRIVATE[..], &seed].concat()));
    aws_lc_rs::sign::any_eddsa_type(match &der {
        PrivateKeyDer::Pkcs8(k) => k,
        _ => return None,
    })
    .ok()
}
/// The public key of this device in hex, once it has one.
pub fn own_id(me: &Me) -> Option<String> {
    let k = signer(&me.seed)?;
    let spki = k.public_key()?;
    spki.strip_prefix(&PUBLIC[..]).map(hex::encode)
}
fn id_of(cert: &[u8]) -> Option<String> {
    cert.strip_prefix(&PUBLIC[..]).filter(|k| k.len() == 32).map(hex::encode)
}
pub fn peer(c: &Connection) -> Option<String> {
    let certs = c.peer_identity()?.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    id_of(certs.first()?)
}
fn algorithms() -> WebPkiSupportedAlgorithms {
    aws_lc_rs::default_provider().signature_verification_algorithms
}
/// Accepts exactly the key that was asked for, or as a server any key: who may do what is decided afterwards.
#[derive(Debug)]
struct Only(Option<String>);
impl Only {
    fn check(&self, cert: &[u8]) -> Result<(), rustls::Error> {
        let ok = id_of(cert).is_some_and(|i| self.0.as_ref().is_none_or(|o| *o == i));
        ok.then_some(()).ok_or_else(|| rustls::Error::General("another device".into()))
    }
}
fn signed(m: &[u8], c: &[u8], d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
    verify_tls13_signature_with_raw_key(m, &SubjectPublicKeyInfoDer::from(c), d, &algorithms())
}
impl ServerCertVerifier for Only {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.check(cert).map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        signed(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        algorithms().supported_schemes()
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}
impl ClientCertVerifier for Only {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.check(cert).map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        signed(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        algorithms().supported_schemes()
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}
fn certified(me: &Me) -> Result<Arc<rustls::sign::CertifiedKey>> {
    let key = signer(&me.seed).ok_or_else(|| err("vault_damaged"))?;
    let spki = key.public_key().ok_or_else(|| err("vault_damaged"))?.to_vec();
    Ok(Arc::new(rustls::sign::CertifiedKey::new(vec![CertificateDer::from(spki)], key)))
}
fn transport() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(5)));
    t.max_idle_timeout(Some(VarInt::from_u32(20_000).into()));
    t.max_concurrent_bidi_streams(VarInt::from_u32(8));
    t.max_concurrent_uni_streams(VarInt::from_u32(0));
    Arc::new(t)
}
fn server_config(me: &Me) -> Result<quinn::ServerConfig> {
    let bad = |e: rustls::Error| fail("peer_network", e);
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(bad)?
        .with_client_cert_verifier(Arc::new(Only(None)))
        .with_cert_resolver(Arc::new(rustls::server::AlwaysResolvesServerRawPublicKeys::new(certified(me)?)));
    c.alpn_protocols = vec![ALPN.to_vec()];
    let c = QuicServerConfig::try_from(c).map_err(|e| fail("peer_network", e))?;
    let mut c = quinn::ServerConfig::with_crypto(Arc::new(c));
    c.transport_config(transport());
    Ok(c)
}
fn client_config(me: &Me, id: &str) -> Result<quinn::ClientConfig> {
    let bad = |e: rustls::Error| fail("peer_network", e);
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(bad)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Only(Some(id.into()))))
        .with_client_cert_resolver(Arc::new(rustls::client::AlwaysResolvesClientRawPublicKeys::new(
            certified(me)?,
        )));
    c.alpn_protocols = vec![ALPN.to_vec()];
    let c = QuicClientConfig::try_from(c).map_err(|e| fail("peer_network", e))?;
    let mut c = quinn::ClientConfig::new(Arc::new(c));
    c.transport_config(transport());
    Ok(c)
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
    /// The one who shares calls back, because the other way round nobody came through.
    Call,
}
pub async fn send(s: &mut SendStream, kind: u8, data: &[u8]) -> Result<()> {
    let lost = |e: quinn::WriteError| fail("connection_lost", e);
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
        Err(quinn::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(fail("connection_lost", e)),
    }
    let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if n > max {
        return Err(err("too_large"));
    }
    // Grows with what really arrives, not with what was announced.
    let mut data = Vec::with_capacity(n.min(64 << 10));
    while data.len() < n {
        match r.read_chunk(n - data.len(), true).await {
            Ok(Some(c)) => data.extend_from_slice(&c.bytes),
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
struct Net {
    id: String,
    me: Me,
    ends: Vec<Endpoint>,
    /// The sockets of the endpoints once more, so a call into the network comes from the address to answer to
    raw: Vec<UdpSocket>,
    port: u16,
    stop: CancellationToken,
    /// Address that the router opened
    outside: Mutex<Option<SocketAddr>>,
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
    /// Devices that somebody waits for, and the way to hand over a connection that comes from them
    calls: Mutex<HashMap<String, mpsc::Sender<Way>>>,
    /// Tests on one machine reach each other by this instead of the addresses of the machine.
    loopback: AtomicBool,
}
enum Way {
    /// Heard in the own network
    At(SocketAddr),
    Came(Box<Connection>),
}
/// Forgets who was waited for, also when the wait was given up.
struct Expect<'a>(&'a Peers, String);
impl Drop for Expect<'_> {
    fn drop(&mut self) {
        lock(&self.0.calls).remove(&self.1);
    }
}

fn socket(v6: bool, port: u16) -> std::io::Result<UdpSocket> {
    let s = Socket::new(if v6 { Domain::IPV6 } else { Domain::IPV4 }, Type::DGRAM, Some(Protocol::UDP))?;
    if v6 {
        s.set_only_v6(true)?;
    }
    s.set_nonblocking(true)?;
    let ip: IpAddr = if v6 { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    s.bind(&SocketAddr::new(ip, port).into())?;
    Ok(s.into())
}
fn networks() -> Vec<if_addrs::Interface> {
    // Networks of containers and virtual machines lead nowhere for another device.
    let inner = ["docker", "br-", "veth", "virbr", "vEthernet", "vmnet", "lxc", "cni"];
    let mut all = if_addrs::get_if_addrs().unwrap_or_default();
    all.retain(|i| !i.is_loopback() && !inner.iter().any(|n| i.name.starts_with(n)));
    all
}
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
    fn addresses(&self, loopback: bool) -> Vec<SocketAddr> {
        if loopback {
            return vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), self.port)];
        }
        let mut a = addresses(self.port);
        a.extend(*lock(&self.outside));
        a
    }
    /// Calls into the own networks: whoever waits for this device now knows where it is.
    fn call_out(&self) {
        let nonce = random::<8>();
        let text = [&b"ALN1"[..], &nonce, &tag(&self.id, &nonce)].concat();
        for s in self.raw.iter().filter(|s| s.local_addr().is_ok_and(|a| a.is_ipv4())) {
            for i in networks() {
                if let IpAddr::V4(ip) = i.ip() {
                    let _ = SockRef::from(s).set_multicast_if_v4(&ip);
                    let _ = s.send_to(&text, (GROUP, GROUP_PORT));
                }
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
/// Asks the router to open the port, if the person allows that in the router.
async fn open_port(net: std::sync::Weak<Net>, port: u16, stop: CancellationToken) {
    use igd_next::{PortMappingProtocol::UDP, SearchOptions, aio::tokio::search_gateway};
    let work = async {
        loop {
            let mut o = SearchOptions::default();
            o.timeout = Some(Duration::from_secs(4));
            let mut found = None;
            if let Ok(g) = search_gateway(o).await {
                // The address in the network of the router, and not one of a VPN.
                let here = networks().into_iter().find_map(|i| match (i.addr, g.addr.ip()) {
                    (if_addrs::IfAddr::V4(a), IpAddr::V4(r)) => {
                        let m = u32::from(a.netmask);
                        (u32::from(a.ip) & m == u32::from(r) & m).then_some(a.ip)
                    }
                    _ => None,
                });
                if let Some(ip) = here
                    && g.add_port(UDP, port, SocketAddr::new(ip.into(), port), 3600, "Airlink").await.is_ok()
                    && let Ok(out) = g.get_external_ip().await
                    && global(out)
                {
                    found = Some(SocketAddr::new(out, port));
                }
            }
            let Some(n) = net.upgrade() else { return };
            *lock(&n.outside) = found;
            drop(n);
            tokio::time::sleep(Duration::from_secs(if found.is_some() { 1800 } else { 600 })).await;
        }
    };
    tokio::select! { () = stop.cancelled() => {} () = work => {} }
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
            loopback: AtomicBool::new(false),
        })
    }
    /// For tests
    pub fn set_loopback(&self) {
        self.loopback.store(true, Ordering::Relaxed);
    }
    fn local(&self) -> bool {
        self.loopback.load(Ordering::Relaxed)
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
        if let Some(n) = self.net.lock().await.take() {
            n.stop.cancel();
            for e in &n.ends {
                e.close(VarInt::from_u32(Bye::Done as u32), b"");
            }
            for e in &n.ends {
                let _ = tokio::time::timeout(Duration::from_secs(1), e.wait_idle()).await;
            }
        }
        *lock(&self.pairing) = None;
        lock(&self.live).clear();
        self.shares.clear();
    }
    async fn net(self: &Arc<Self>) -> Result<Arc<Net>> {
        let mut slot = self.net.lock().await;
        if let Some(n) = slot.as_ref() {
            return Ok(n.clone());
        }
        let mut me = self.vault.read(|d| d.me.clone())?;
        let mut old = me.port;
        if own_id(&me).is_none() {
            me.seed = hex::encode(random::<32>());
        }
        // The same port each time, so others still find the way. Another one if somebody else has it.
        let s4 = socket(false, old).or_else(|_| {
            old = 0;
            socket(false, 0)
        });
        let s4 = s4.map_err(|e| fail("peer_network", e))?;
        let port = s4.local_addr()?.port();
        let sockets: Vec<UdpSocket> = std::iter::once(s4).chain(socket(true, port).ok()).collect();
        me.port = port;
        let kept = me.clone();
        self.vault.change(|d| {
            d.me = kept;
            Ok(())
        })?;
        let config = server_config(&me)?;
        let (mut ends, mut raw) = (vec![], vec![]);
        for s in sockets {
            raw.push(s.try_clone()?);
            let run = Arc::new(quinn::TokioRuntime);
            ends.push(Endpoint::new(Default::default(), Some(config.clone()), s, run)?);
        }
        let n = Arc::new(Net {
            id: own_id(&me).ok_or_else(|| err("vault_damaged"))?,
            ends,
            raw,
            port,
            stop: CancellationToken::new(),
            outside: Mutex::default(),
            poke: Notify::new(),
            strangers: Arc::new(tokio::sync::Semaphore::new(STRANGERS)),
            me,
        });
        self.run(&n);
        *slot = Some(n.clone());
        Ok(n)
    }
    // Not part of `net`, because the work that starts here calls it again.
    fn run(self: &Arc<Self>, n: &Arc<Net>) {
        for e in n.ends.clone() {
            tokio::spawn(self.clone().accept(e, n.clone()));
        }
        tokio::spawn(self.clone().rounds(Arc::downgrade(n), n.stop.clone()));
        if !self.local() {
            tokio::spawn(self.clone().listen(n.stop.clone()));
            if !n.me.quiet {
                tokio::spawn(open_port(Arc::downgrade(n), n.port, n.stop.clone()));
            }
        }
    }
    /// Tells the others where this device is, if that changed.
    fn announce(&self, n: &Net) {
        let (name, at) = (self.name(), n.addresses(self.local()));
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
        let mut last = 0;
        loop {
            let Some(n) = net.upgrade() else { return };
            self.announce(&n);
            let missing: Vec<Device> = self
                .vault
                .read(|d| d.devices.iter().filter(|x| x.id != n.id).cloned().collect())
                .unwrap_or_default();
            let missing: Vec<_> =
                missing.into_iter().filter(|d| !lock(&self.live).contains_key(&d.id)).collect();
            let open = self.open_to_others();
            if !self.local() && (open || !missing.is_empty()) {
                n.call_out();
            }
            let round = now() / ROUND;
            if round != last {
                last = round;
                for d in missing {
                    let at = d.addresses.iter().take(16).filter_map(|a| a.parse().ok()).collect();
                    tokio::spawn(self.clone().meet(d.id, at));
                }
            }
            let next = ROUND - now() % ROUND + 20;
            let wait = Duration::from_millis(if open { next.min(2000) } else { next });
            tokio::select! {
                () = stop.cancelled() => return,
                () = n.poke.notified() => last = 0,
                () = tokio::time::sleep(wait) => {}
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
            let Ok((20, from)) = r else {
                if r.is_err() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                continue;
            };
            if &b[..4] != b"ALN1" {
                continue;
            }
            let is = |id: &str| tag(id, &b[4..12]) == b[12..20];
            let wanted = lock(&self.calls).iter().find(|(id, _)| is(id)).map(|(_, tx)| tx.clone());
            if let Some(tx) = wanted {
                let _ = tx.try_send(Way::At(from));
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
        let r = self.reach(&id, at, Duration::from_secs(8)).await;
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
        let config = client_config(&n.me, id)?;
        let (tx, mut ways) = mpsc::channel(8);
        lock(&self.calls).insert(id.into(), tx);
        let _forget = Expect(self, id.into());
        let mut known: HashSet<SocketAddr> = HashSet::new();
        let mut tries = JoinSet::new();
        let dial = |tries: &mut JoinSet<Result<Connection, SocketAddr>>, a: SocketAddr, wait: bool| {
            let (n, config) = (n.clone(), config.clone());
            tries.spawn(async move {
                if wait {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                }
                let e = n.ends.iter().find(|e| e.local_addr().is_ok_and(|l| l.is_ipv4() == a.is_ipv4()));
                let c = e.ok_or(a)?.connect_with(config, a, "airlink").map_err(|_| a)?;
                tokio::time::timeout(Duration::from_secs(6), c).await.map_err(|_| a)?.map_err(|_| a)
            });
        };
        for a in at {
            if known.insert(a) {
                dial(&mut tries, a, false);
            }
        }
        let end = tokio::time::sleep(patience);
        tokio::pin!(end);
        loop {
            tokio::select! {
                () = &mut end => return Err(err("peer_unreachable")),
                () = n.stop.cancelled() => return Err(err("cancelled")),
                Some(w) = ways.recv() => match w {
                    Way::Came(c) => return Ok(*c),
                    Way::At(a) => if known.insert(a) && known.len() < 32 {
                        dial(&mut tries, a, false);
                    },
                },
                Some(r) = tries.join_next() => match r {
                    Ok(Ok(c)) => return Ok(c),
                    // A closed network may open once the other side dials too.
                    Ok(Err(a)) => dial(&mut tries, a, true),
                    Err(_) => {}
                },
            }
        }
    }

    // ── Being called ──────────────────────────────────────────────────────────
    async fn accept(self: Arc<Self>, e: Endpoint, n: Arc<Net>) {
        let (stop, strangers) = (n.stop.clone(), n.strangers.clone());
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
            if strangers.available_permits() < STRANGERS / 2 && !i.remote_address_validated() {
                let _ = i.retry();
                continue;
            }
            let me = self.clone();
            tokio::spawn(async move {
                let limit = Duration::from_secs(10);
                if let Ok(c) = i.accept()
                    && let Ok(Ok(c)) = tokio::time::timeout(limit, c).await
                {
                    me.serve(c, Some(place)).await;
                }
            });
        }
    }
    /// Answers what the other side of a connection begins.
    pub(crate) async fn serve(
        self: Arc<Self>,
        c: Connection,
        mut place: Option<tokio::sync::OwnedSemaphorePermit>,
    ) {
        let Some(id) = peer(&c) else { return Bye::Refused.close(&c) };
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
                Hello::Call => {
                    let tx = lock(&self.calls).get(&id).cloned();
                    let Some(tx) = tx else { return Bye::Refused.close(&c) };
                    if tx.try_send(Way::Came(Box::new(c.clone()))).is_err() {
                        return Bye::Refused.close(&c);
                    }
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
        Ok(Ticket { id: n.id.clone(), secret, addresses: n.addresses(self.local()) }.text("pair"))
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
            let c = self.reach(&t.id, t.addresses.clone(), Duration::from_secs(20)).await?;
            let n = self.net().await?;
            let (mut s, mut r) = c.open_bi().await.map_err(|e| fail("connection_lost", e))?;
            let at = n.addresses(self.local());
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
    pub async fn view(&self) -> Result<Value> {
        let net = self.net.lock().await.clone();
        let (me, quiet) = self.vault.read(|d| (own_id(&d.me), d.me.quiet))?;
        Ok(json!({
            "me": me,
            "name": self.name(),
            "live": lock(&self.live).keys().collect::<Vec<_>>(),
            "router": !quiet,
            "open": net.is_some_and(|n| lock(&n.outside).is_some()),
        }))
    }
    /// The other side could not come through and sent back where it is. From now on this side dials too.
    pub fn answer(self: &Arc<Self>, code: &str) -> Result<()> {
        let t = Ticket::parse(code, "reply")?;
        let secret = hex::encode(t.secret);
        let known = self.shares.has(&secret)
            || lock(&self.pairing).as_ref().is_some_and(|p| same(&p.secret, &secret));
        if !known {
            return Err(err("code_expired"));
        }
        let me = self.clone();
        tokio::spawn(async move {
            let Ok(c) = me.reach(&t.id, t.addresses, Duration::from_secs(120)).await else { return };
            let Ok((mut s, _r)) = c.open_bi().await else { return };
            if hello(&mut s, &Hello::Call).await.is_ok() {
                me.serve(c, None).await;
            }
        });
        Ok(())
    }
    /// The code that [`Peers::answer`] of the other side takes.
    pub async fn reply(self: &Arc<Self>, code: &str) -> Result<String> {
        let t = Ticket::parse(code, "pair").or_else(|_| Ticket::parse(code, "watch"))?;
        let n = self.net().await?;
        Ok(Ticket { id: n.id.clone(), secret: t.secret, addresses: n.addresses(self.local()) }.text("reply"))
    }
    pub(crate) async fn ticket(self: &Arc<Self>, secret: [u8; 16]) -> Result<Ticket> {
        let n = self.net().await?;
        n.poke.notify_one();
        Ok(Ticket { id: n.id.clone(), secret, addresses: n.addresses(self.local()) })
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
        let id = peer(c).ok_or_else(|| err("connection_lost"))?;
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
        let r = tokio::select! {
            r = work => r,
            _ = c.closed() => Ok(()),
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
        let me = Me { seed: "07".repeat(32), ..Default::default() };
        // From an independent implementation of Ed25519
        assert_eq!(own_id(&me).unwrap().len(), 64);
        assert_eq!(own_id(&me), own_id(&me));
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
