//! SSH connections. Every host has one, shared by its terminals, files and forwarded ports.

use crate::ask::{Asker, Field, Kind};
use crate::error::{Error, Result, err, fail};
use crate::fido::{self, Fido};
use crate::keys;
use crate::util::{lock, now};
use crate::vault::{Host, Known, Vault};
use russh::client::{self, AuthResult, ChannelOpenHandle, KeyboardInteractiveAuthResponse, Msg, Session};
use russh::keys::agent::client::AgentClient;
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{Channel, MethodKind, MethodSet};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

const CONNECT: Duration = Duration::from_secs(15);
const HOPS: usize = 8;

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Ports of the server that lead back here: the port there, and where its connections go.
type Remote = Arc<Mutex<HashMap<u32, (String, u16)>>>;
pub struct Conn {
    pub handle: client::Handle<Client>,
    pub remote: Remote,
    alive: Arc<AtomicBool>,
    /// The connection that this one runs through.
    _via: Option<Arc<Conn>>,
}
impl Conn {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed) && !self.handle.is_closed()
    }
}
/// What of a connection must not outlive a lock of the vault or a change of its host.
type Slot = Arc<tokio::sync::Mutex<Option<Arc<Conn>>>>;
pub struct Ssh {
    pub vault: Arc<Vault>,
    pub asker: Arc<Asker>,
    pub fido: Arc<Fido>,
    slots: Mutex<HashMap<String, Slot>>,
    /// The `~/.ssh` of the person, read only.
    pub home: Option<PathBuf>,
}

/// The name under which the key of a host is remembered. Virtual machines share addresses, so they have their own.
pub fn known_name(h: &Host) -> String {
    match &h.link {
        Some(l) => format!("vm:{}", l.vm),
        None => format!("{}:{}", h.address.to_lowercase(), h.port),
    }
}

pub struct Client {
    vault: Arc<Vault>,
    asker: Arc<Asker>,
    home: Option<PathBuf>,
    host: Host,
    alive: Arc<AtomicBool>,
    remote: Remote,
    /// The reason why the key was refused, which the library does not carry.
    reason: Arc<Mutex<Option<Error>>>,
}
impl Drop for Client {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}
impl Client {
    async fn trust(&self, key: &PublicKey) -> Result<()> {
        let name = known_name(&self.host);
        let text = key.to_openssh().map_err(|e| fail("ssh", e))?;
        let text = text.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        let known: Vec<Known> =
            self.vault.read(|d| d.known.iter().filter(|k| k.host == name).cloned().collect())?;
        if known.iter().any(|k| k.key == text) {
            return Ok(());
        }
        // What OpenSSH already trusts on this computer needs no second question.
        let openssh = self.home.as_ref().map(|h| h.join("known_hosts")).filter(|_| self.host.link.is_none());
        let trusted = known.is_empty()
            && openssh.is_some_and(|p| {
                matches!(
                    russh::keys::check_known_hosts_path(&self.host.address, self.host.port, key, p),
                    Ok(true)
                )
            });
        let print = keys::fingerprint(key);
        if !trusted {
            let kind = if known.is_empty() { Kind::HostNew } else { Kind::HostChanged };
            self.asker
                .ask(
                    kind,
                    &label(&self.host),
                    json!({
                        "address": format!("{}:{}", self.host.address, self.host.port),
                        "algorithm": keys::kind(&key.algorithm()),
                        "fingerprint": print,
                        "before": known.iter().map(|k| &k.fingerprint).collect::<Vec<_>>(),
                    }),
                    vec![],
                    false,
                )
                .await
                .map_err(|_| err("host_key_rejected"))?;
        }
        let new = Known {
            host: name.clone(),
            kind: keys::kind(&key.algorithm()),
            key: text,
            fingerprint: print,
            added: now(),
        };
        self.vault.change(|d| {
            d.known.retain(|k| k.host != name);
            d.known.push(new);
            Ok(())
        })
    }
}
impl client::Handler for Client {
    type Error = russh::Error;
    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(c) => PublicKey::from(c.public_key().clone()),
        };
        match self.trust(&key).await {
            Ok(()) => Ok(true),
            Err(e) => {
                *lock(&self.reason) = Some(e);
                Ok(false)
            }
        }
    }
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _address: &str,
        port: u32,
        _from: &str,
        _from_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        // Only for ports that were asked for. Dropping `reply` refuses.
        let Some((host, to)) = lock(&self.remote).get(&port).cloned() else { return Ok(()) };
        tokio::spawn(async move {
            let Ok(Ok(mut tcp)) =
                tokio::time::timeout(CONNECT, tokio::net::TcpStream::connect((host.as_str(), to))).await
            else {
                return;
            };
            let _ = tcp.set_nodelay(true);
            reply.accept().await;
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut channel.into_stream()).await;
        });
        Ok(())
    }
}
pub fn label(h: &Host) -> String {
    if h.name.is_empty() { h.address.clone() } else { h.name.clone() }
}

impl Ssh {
    pub fn new(vault: Arc<Vault>, asker: Arc<Asker>, home: Option<PathBuf>) -> Self {
        let fido = Arc::new(Fido::new(asker.clone()));
        Self { vault, asker, fido, slots: Mutex::default(), home }
    }
    /// The open connection of a host, or a new one. Two callers at once share the same attempt.
    pub async fn get(&self, host: &Host) -> Result<Arc<Conn>> {
        self.get_via(host, 0).await
    }
    fn get_via<'a>(
        &'a self,
        host: &'a Host,
        depth: usize,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Arc<Conn>>> + Send + 'a>> {
        Box::pin(async move {
            if depth >= HOPS {
                return Err(err("jump_loop"));
            }
            let slot = lock(&self.slots).entry(host.id.clone()).or_default().clone();
            // A loop would wait for its own slot forever, so it is looked for before.
            self.no_loop(host)?;
            let mut slot = slot.lock().await;
            if let Some(c) = slot.as_ref().filter(|c| c.alive()) {
                return Ok(c.clone());
            }
            let c = Arc::new(self.connect(host, depth).await?);
            *slot = Some(c.clone());
            Ok(c)
        })
    }
    fn no_loop(&self, host: &Host) -> Result<()> {
        let mut at = host.jump.clone();
        for _ in 0..HOPS {
            match at {
                None => return Ok(()),
                Some(j) if j == host.id => break,
                Some(j) => at = self.vault.host(&j)?.jump,
            }
        }
        Err(err("jump_loop"))
    }
    /// Ends the connection of a host with everything that uses it.
    pub async fn close(&self, id: &str) {
        let slot = lock(&self.slots).remove(id);
        if let Some(s) = slot
            && let Ok(mut s) = s.try_lock()
            && let Some(c) = s.take()
        {
            let _ = c.handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        }
    }
    pub async fn close_all(&self) {
        let ids: Vec<_> = lock(&self.slots).keys().cloned().collect();
        for i in ids {
            self.close(&i).await;
        }
    }
    async fn connect(&self, host: &Host, depth: usize) -> Result<Conn> {
        if host.address.is_empty() {
            return Err(err("address_missing"));
        }
        let (stream, via): (Box<dyn Stream>, _) = match &host.jump {
            None => {
                let to = (host.address.trim_matches(['[', ']']), host.port);
                let tcp = tokio::time::timeout(CONNECT, tokio::net::TcpStream::connect(to))
                    .await
                    .map_err(|_| err("timeout"))?
                    .map_err(|e| {
                        if e.to_string().contains("lookup") { fail("name_unknown", e) } else { e.into() }
                    })?;
                tcp.set_nodelay(true)?;
                (Box::new(tcp), None)
            }
            Some(j) => {
                let via = self.get_via(&self.vault.host(j)?, depth + 1).await?;
                let ch = via
                    .handle
                    .channel_open_direct_tcpip(host.address.clone(), host.port.into(), "127.0.0.1", 0)
                    .await
                    .map_err(|e| fail("jump_failed", e))?;
                (Box::new(ch.into_stream()), Some(via))
            }
        };
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(20));
        config.nodelay = true;
        // More data on the way at once, for lines with a long delay.
        config.window_size = 16 << 20;
        config.channel_buffer_size = 1024;
        self.prefer_known(host, &mut config)?;
        let (alive, remote) = (Arc::new(AtomicBool::new(true)), Remote::default());
        let reason = Arc::new(Mutex::new(None));
        let client = Client {
            vault: self.vault.clone(),
            asker: self.asker.clone(),
            home: self.home.clone(),
            host: host.clone(),
            alive: alive.clone(),
            remote: remote.clone(),
            reason: reason.clone(),
        };
        // The person may take a while to compare the fingerprint, so only a silent server runs out of time.
        let mut handle = client::connect_stream(Arc::new(config), stream, client)
            .await
            .map_err(|e| lock(&reason).take().unwrap_or_else(|| e.into()))?;
        self.sign_in(host, &mut handle).await?;
        Ok(Conn { handle, remote, alive, _via: via })
    }
    /// Asks for the kind of key that is already known. Otherwise a server with several looks like a changed one.
    fn prefer_known(&self, host: &Host, c: &mut client::Config) -> Result<()> {
        let name = known_name(host);
        let kinds: Vec<String> = self
            .vault
            .read(|d| d.known.iter().filter(|k| k.host == name).map(|k| k.kind.clone()).collect())?;
        let mut list = c.preferred.key.to_vec();
        list.sort_by_key(|a| !kinds.contains(&keys::kind(a)));
        c.preferred.key = list.into();
        Ok(())
    }

    async fn sign_in(&self, host: &Host, h: &mut client::Handle<Client>) -> Result<()> {
        let user = host.user.clone();
        if user.is_empty() {
            return Err(err("user_missing"));
        }
        let mut left = match h.authenticate_none(&user).await? {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure { remaining_methods, .. } => remaining_methods,
        };
        let can = |m: &MethodSet, k: MethodKind| m.contains(&k);
        let (mut keys_done, mut stored, mut asked, mut partial) = (false, host.password.clone(), 0, false);
        // Every round either tries something new or ends.
        for _ in 0..12 {
            if can(&left, MethodKind::PublicKey) && !keys_done {
                keys_done = true;
                match self.with_keys(host, &user, h).await? {
                    Some(AuthResult::Success) => return Ok(()),
                    // The key was right, but the server wants a second factor.
                    Some(AuthResult::Failure { remaining_methods, partial_success: true }) => {
                        left = remaining_methods;
                        partial = true;
                    }
                    _ => {}
                }
                continue;
            }
            if asked >= 3 {
                break;
            }
            let interactive = can(&left, MethodKind::KeyboardInteractive);
            if can(&left, MethodKind::Password) && (stored.is_some() || !interactive) {
                let (password, remember) = match stored.take() {
                    Some(p) => (p, false),
                    None => {
                        asked += 1;
                        let a = self.password(host, asked > 1).await?;
                        (a.values.into_iter().next().unwrap_or_default(), a.remember)
                    }
                };
                match h.authenticate_password(&user, &password).await? {
                    AuthResult::Success => {
                        self.remember(host, remember, &password);
                        return Ok(());
                    }
                    AuthResult::Failure { remaining_methods, partial_success } => {
                        if partial_success {
                            self.remember(host, remember, &password);
                            (partial, asked) = (true, 0);
                            left = remaining_methods;
                        }
                    }
                }
                continue;
            }
            if interactive {
                asked += 1;
                match self.interactive(host, &user, h, &mut stored, asked > 1, partial).await? {
                    (true, _) => return Ok(()),
                    (false, Some(m)) => {
                        left = m;
                        (partial, asked) = (true, 0);
                    }
                    _ => {}
                }
                continue;
            }
            break;
        }
        Err(err(if keys_done && !can(&left, MethodKind::Password) { "key_refused" } else { "login_failed" }))
    }
    async fn password(&self, host: &Host, again: bool) -> Result<crate::ask::Answer> {
        let field = Field { label: String::new(), echo: false };
        let detail = json!({ "user": host.user, "again": again });
        self.asker.ask(Kind::Password, &label(host), detail, vec![field], true).await
    }
    fn remember(&self, host: &Host, wanted: bool, password: &str) {
        if !wanted {
            return;
        }
        let r = self.vault.change(|d| {
            if let Some(h) = d.hosts.iter_mut().find(|h| h.id == host.id) {
                h.password = Some(password.into());
            }
            Ok(())
        });
        if r.is_ok() {
            (self.asker.emit)(crate::ask::Event::Changed);
        }
    }
    /// Returns whether the login is complete, or the methods left after a partial success.
    async fn interactive(
        &self,
        host: &Host,
        user: &str,
        h: &mut client::Handle<Client>,
        stored: &mut Option<String>,
        again: bool,
        partial: bool,
    ) -> Result<(bool, Option<MethodSet>)> {
        let mut r = h.authenticate_keyboard_interactive_start(user, None).await?;
        let mut keep: Option<String> = None;
        let mut first = true;
        for _ in 0..10 {
            match r {
                KeyboardInteractiveAuthResponse::Success => {
                    if let Some(p) = keep {
                        self.remember(host, true, &p);
                    }
                    return Ok((true, None));
                }
                KeyboardInteractiveAuthResponse::Failure { partial_success: true, remaining_methods } => {
                    return Ok((false, Some(remaining_methods)));
                }
                KeyboardInteractiveAuthResponse::Failure { .. } => return Ok((false, None)),
                KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                    // The first hidden question is the password, unless something else was accepted before.
                    let password = first && !partial && prompts.len() == 1 && !prompts[0].echo;
                    let values = if prompts.is_empty() {
                        vec![]
                    } else if let Some(p) = stored.take_if(|_| password) {
                        vec![p]
                    } else if password {
                        let a = self.password(host, again).await?;
                        let v = a.values.into_iter().next().unwrap_or_default();
                        keep = a.remember.then(|| v.clone());
                        vec![v]
                    } else {
                        let fields: Vec<_> = prompts
                            .iter()
                            .map(|p| Field {
                                label: p.prompt.trim().trim_end_matches(':').into(),
                                echo: p.echo,
                            })
                            .collect();
                        let n = fields.len();
                        let detail = json!({ "name": name, "instructions": instructions });
                        let mut a =
                            self.asker.ask(Kind::Interactive, &label(host), detail, fields, false).await?;
                        a.values.resize(n, String::new());
                        a.values
                    };
                    first = first && prompts.is_empty();
                    r = h.authenticate_keyboard_interactive_respond(values).await?;
                }
            }
        }
        Ok((false, None))
    }
    /// The chosen key, or without one the agent and the usual files. Servers allow few attempts, so not all are tried.
    async fn with_keys(
        &self,
        host: &Host,
        user: &str,
        h: &mut client::Handle<Client>,
    ) -> Result<Option<AuthResult>> {
        if let Some(id) = &host.key {
            let k = self.vault.read(|d| d.keys.iter().find(|k| &k.id == id).cloned())?;
            let k = k.ok_or_else(|| err("key_missing"))?;
            let private = match keys::unlock(&k.private, k.passphrase.as_deref()) {
                Err(e) if e.is("key_encrypted") || e.is("wrong_passphrase") => self.passphrase(&k).await?,
                r => r?,
            };
            return self.one_key(user, &k.name, private, h).await.map(Some);
        }
        if let Some(r) = with_agent(user, h).await {
            return Ok(Some(r));
        }
        for name in ["id_ed25519", "id_ecdsa", "id_rsa", "id_ed25519_sk", "id_ecdsa_sk"] {
            let Some(p) = self.home.as_ref().map(|h| h.join(name)) else { break };
            let Ok(text) = std::fs::read_to_string(p) else { continue };
            // Encrypted ones belong into the vault or the agent. Asking for each would be tiresome.
            let Ok(k) = keys::unlock(&text, None) else { continue };
            match self.one_key(user, name, k, h).await? {
                AuthResult::Failure { partial_success: false, .. } => {}
                r => return Ok(Some(r)),
            }
        }
        Ok(None)
    }
    async fn one_key(
        &self,
        user: &str,
        name: &str,
        k: PrivateKey,
        h: &mut client::Handle<Client>,
    ) -> Result<AuthResult> {
        if fido::is_token(&k) {
            let mut s = fido::Signer { fido: &self.fido, name, key: &k };
            return h.authenticate_publickey_with(user, k.public_key().clone(), None, &mut s).await;
        }
        let hash = if k.algorithm().is_rsa() { rsa_hash(h).await } else { None };
        Ok(h.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(k), hash)).await?)
    }
    async fn passphrase(&self, k: &crate::vault::Key) -> Result<PrivateKey> {
        for again in [false, true, true] {
            let field = Field { label: String::new(), echo: false };
            let a = self
                .asker
                .ask(Kind::Passphrase, &k.name, json!({ "again": again }), vec![field], true)
                .await?;
            let p = a.values.first().map(String::as_str).unwrap_or_default();
            if let Ok(key) = keys::unlock(&k.private, Some(p)) {
                if a.remember {
                    self.vault.change(|d| {
                        if let Some(x) = d.keys.iter_mut().find(|x| x.id == k.id) {
                            x.passphrase = Some(p.into());
                        }
                        Ok(())
                    })?;
                }
                return Ok(key);
            }
        }
        Err(err("wrong_passphrase"))
    }
}
async fn rsa_hash(h: &client::Handle<Client>) -> Option<HashAlg> {
    // Without an answer of the server SHA-256 is right for all that still accept RSA.
    h.best_supported_rsa_hash().await.ok().flatten().unwrap_or(Some(HashAlg::Sha256))
}
/// An agent that is missing or does not answer is no reason to give up.
async fn with_agent(user: &str, h: &mut client::Handle<Client>) -> Option<AuthResult> {
    #[cfg(unix)]
    let agents = [AgentClient::connect_env().await.ok().map(AgentClient::dynamic)];
    #[cfg(windows)]
    let agents = [
        AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await.ok().map(AgentClient::dynamic),
        AgentClient::connect_pageant().await.ok().map(AgentClient::dynamic),
    ];
    for mut a in agents.into_iter().flatten() {
        let list = tokio::time::timeout(Duration::from_secs(3), a.request_identities()).await.ok()?.ok()?;
        for i in list.into_iter().take(5) {
            let key = i.public_key().into_owned();
            let hash = if key.algorithm().is_rsa() { rsa_hash(h).await } else { None };
            match h.authenticate_publickey_with(user, key, hash, &mut a).await {
                Ok(AuthResult::Failure { partial_success: false, .. }) | Err(_) => {}
                Ok(r) => return Some(r),
            }
        }
    }
    None
}
