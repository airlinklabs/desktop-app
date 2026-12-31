//! Everything the interface can ask for, in one place.

use crate::ask::{Asker, Emit, Event, Kind as Ask};
use crate::config;
use crate::error::{Result, err, fail};
use crate::files::airlink::Airlink;
use crate::files::local::Local;
use crate::files::sftp::{Sftp, SftpFiles};
use crate::files::{Entry, Fs, Meta, Place};
use crate::forward::Forwards;
use crate::panel::{self, Client, Linking};
use crate::ssh::{Conn, Ssh};
use crate::term::{self, Sessions, Sink};
use crate::transfer::{Request, State, Transfers, View};
use crate::util::{base, id, join, lock, now};
use crate::vault::{Forward, Host, KeyStore, Link, Snippet, Vault};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

type SftpSlot = Arc<tokio::sync::Mutex<Option<Arc<Sftp>>>>;
/// Largest file for the built-in editor.
const TEXT_MAX: u64 = 5 << 20;

pub struct App {
    pub vault: Arc<Vault>,
    pub asker: Arc<Asker>,
    pub ssh: Arc<Ssh>,
    pub sessions: Arc<Sessions>,
    pub transfers: Arc<Transfers>,
    pub forwards: Arc<Forwards>,
    /// Copies of remote files that are open in other programs.
    cache: PathBuf,
    /// Data folder of this profile, also used for the Minecraft settings and the bridge file.
    pub(crate) data: PathBuf,
    /// Local bridge for the Minecraft mod, while the integration is on.
    pub(crate) bridge: Mutex<Option<crate::minecraft::Bridge>>,
    /// A server that the game should join next, from the launcher or a right click on Connect.
    pub(crate) pending_join: Mutex<Option<crate::minecraft::PendingJoin>>,
    /// The game that runs, so a second click joins with it instead of starting another.
    pub(crate) mc_game: Mutex<Option<crate::minecraft::Game>>,
    pub(crate) mc_work: Mutex<Option<Arc<crate::launcher::Work>>>,
    pub(crate) mc_signing: Mutex<Option<CancellationToken>>,
    sftp: Mutex<HashMap<String, SftpSlot>>,
    panels: Mutex<HashMap<String, Arc<Client>>>,
    linking: Mutex<Option<CancellationToken>>,
    /// Links of the panel that the interface did not take yet
    links: Mutex<Vec<crate::links::AppLink>>,
    /// The other devices of the person, and guests
    pub peers: Arc<crate::peers::Peers>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInput {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    /// Nothing keeps the saved one, an empty text removes it.
    pub password: Option<String>,
    pub key: Option<String>,
    pub jump: Option<String>,
    #[serde(default)]
    pub startup: String,
    #[serde(default)]
    pub favorite: bool,
}
#[derive(Serialize)]
pub struct Text {
    pub text: String,
    /// Changes with the file, so nobody overwrites the work of others.
    pub etag: String,
}
fn etag(e: &Entry) -> String {
    format!("{}-{}", e.size, e.modified)
}
type Seen = (u64, std::time::SystemTime);
fn here(p: &str) -> Option<Seen> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}
/// Whether a program of this computer may open a file that came from elsewhere. Only kinds that show something
/// are on the list: a script or program would run with the rights of this person.
pub fn harmless(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        "txt"
            | "log"
            | "md"
            | "csv"
            | "json"
            | "yml"
            | "yaml"
            | "toml"
            | "ini"
            | "properties"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "avif"
            | "tif"
            | "tiff"
            | "mp3"
            | "ogg"
            | "wav"
            | "flac"
            | "m4a"
            | "mp4"
            | "webm"
            | "mkv"
            | "mov"
            | "avi"
            | "pdf"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "epub"
            | "css"
            | "xml"
            | "conf"
            | "cfg"
            | "sql"
            | "tsv"
            | "zip"
            | "tar"
            | "gz"
            | "tgz"
            | "xz"
            | "zst"
            | "bz2"
            | "7z"
            | "rar"
    )
}

impl App {
    pub fn new(data: PathBuf, cache: PathBuf, store: Box<dyn KeyStore>, emit: Emit) -> Arc<Self> {
        let vault = Arc::new(Vault::new(data.join("vault.json"), store));
        let data_dir = data.clone();
        // Left behind by an app that was ended the hard way
        let _ = std::fs::remove_dir_all(&cache);
        Arc::new_cyclic(|app: &std::sync::Weak<Self>| {
            let app = app.clone();
            let emit: Emit = Arc::new(move |e| match e {
                Event::Merged(keys) => {
                    if let Some(a) = app.upgrade() {
                        a.merged(&keys);
                    }
                }
                e => emit(e),
            });
            let asker = Arc::new(Asker::new(emit.clone()));
            let home = dirs::home_dir().map(|h| h.join(".ssh"));
            let ssh = Arc::new(Ssh::new(vault.clone(), asker.clone(), home));
            Self {
                peers: crate::peers::Peers::new(vault.clone(), asker.clone(), device()),
                forwards: Arc::new(Forwards::new(ssh.clone(), emit)),
                transfers: Arc::new(Transfers::new(asker.clone())),
                sessions: Arc::default(),
                sftp: Mutex::default(),
                panels: Mutex::default(),
                linking: Mutex::default(),
                links: Mutex::default(),
                cache,
                data: data_dir,
                bridge: Mutex::default(),
                pending_join: Mutex::default(),
                mc_game: Mutex::default(),
                mc_work: Mutex::default(),
                mc_signing: Mutex::default(),
                vault,
                asker,
                ssh,
            }
        })
    }
    /// Another device changed these things. What still runs with the old state ends.
    fn merged(&self, keys: &[String]) {
        for k in keys {
            match k.split_once(':') {
                Some(("panel", _)) => lock(&self.panels).clear(),
                Some(("forward", id))
                    if !self.vault.read(|d| d.forwards.iter().any(|f| f.id == id)).unwrap_or(true) =>
                {
                    self.forwards.stop(id);
                }
                _ => {}
            }
        }
    }

    // ── Vault ─────────────────────────────────────────────────────────────────
    /// Everything saved, without a single secret.
    pub fn saved(&self) -> Result<Value> {
        let (password, tokens) = (self.vault.has_password(), self.vault.tokens());
        self.vault.read(|d| {
            json!({
                "masterPassword": password,
                "tokens": tokens,
                "hosts": d.hosts.iter().map(|h| json!({
                    "id": h.id, "name": h.name, "group": h.group, "address": h.address, "port": h.port,
                    "user": h.user, "hasPassword": h.password.is_some(), "key": h.key, "jump": h.jump,
                    "startup": h.startup, "favorite": h.favorite, "used": h.used, "link": h.link,
                })).collect::<Vec<_>>(),
                "keys": d.keys.iter().map(|k| json!({
                    "id": k.id, "name": k.name, "kind": k.kind, "public": k.public,
                    "fingerprint": k.fingerprint,
                })).collect::<Vec<_>>(),
                "snippets": d.snippets,
                "forwards": d.forwards,
                "known": d.known.iter().map(|k| json!({
                    "host": k.host, "kind": k.kind, "fingerprint": k.fingerprint, "added": k.added,
                })).collect::<Vec<_>>(),
                "devices": d.devices.iter().map(|x| json!({
                    "id": x.id, "name": x.name, "os": x.os, "added": x.added,
                })).collect::<Vec<_>>(),
                "panels": d.panels.iter().map(|p| json!({
                    "id": p.id, "name": p.name, "url": p.url, "user": p.user,
                })).collect::<Vec<_>>(),
            })
        })
    }
    /// Closes everything that was opened with the vault, then the vault.
    pub async fn lock_vault(&self) -> Result<()> {
        self.mc_shutdown();
        self.vault.close()?;
        self.disconnect().await;
        Ok(())
    }
    pub async fn disconnect(&self) {
        self.mc_shutdown();
        self.peers.stop().await;
        self.forwards.stop_all();
        self.sessions.close_all();
        for v in self.transfers.list() {
            self.transfers.cancel(&v.id);
        }
        lock(&self.sftp).clear();
        lock(&self.panels).clear();
        self.ssh.close_all().await;
    }
    pub async fn save_host(&self, i: HostInput) -> Result<String> {
        let trim = |s: &str| s.trim().to_owned();
        let new = i.id.clone().unwrap_or_else(id);
        if i.jump.as_ref() == Some(&new) {
            return Err(err("jump_loop"));
        }
        self.vault.change(|d| {
            let old = d.hosts.iter().position(|h| h.id == new);
            if old.is_none() && i.id.is_some() {
                return Err(err("host_missing"));
            }
            let mut h = old.map(|n| d.hosts[n].clone()).unwrap_or_default();
            h.id = new.clone();
            h.name = trim(&i.name);
            h.group = trim(&i.group);
            h.address = trim(&i.address);
            h.port = i.port;
            h.user = trim(&i.user);
            h.key = i.key;
            h.jump = i.jump;
            h.startup = i.startup;
            h.favorite = i.favorite;
            if let Some(p) = i.password {
                h.password = Some(p).filter(|p| !p.is_empty());
            }
            match old {
                Some(n) => d.hosts[n] = h,
                None => d.hosts.push(h),
            }
            Ok(())
        })?;
        // New settings count from the next connection on. Open terminals keep the old one.
        Ok(new)
    }
    /// Deletes one saved thing of any kind.
    pub async fn delete(&self, kind: &str, id: &str) -> Result<()> {
        if kind == "panel" {
            // The key of this app should not stay valid. Without a connection it can be deleted in the panel.
            if let Ok(c) = self.panel(id)
                && let Some(k) = &c.panel.key_id
            {
                let path = format!("/account/api-keys/{k}");
                let r = c.api("DELETE", &path, None);
                let _ = tokio::time::timeout(Duration::from_secs(5), r).await;
            }
            lock(&self.panels).remove(id);
        }
        if kind == "forward" {
            self.forwards.stop(id);
        }
        self.vault.change(|d| {
            match kind {
                "host" => {
                    d.hosts.retain(|h| h.id != id);
                    d.hosts.iter_mut().filter(|h| h.jump.as_deref() == Some(id)).for_each(|h| h.jump = None);
                    d.forwards.retain(|f| f.host != id);
                }
                "key" => {
                    d.keys.retain(|k| k.id != id);
                    d.hosts.iter_mut().filter(|h| h.key.as_deref() == Some(id)).for_each(|h| h.key = None);
                }
                "snippet" => d.snippets.retain(|s| s.id != id),
                "forward" => d.forwards.retain(|f| f.id != id),
                "known" => d.known.retain(|k| k.host != id),
                "panel" => {
                    d.hosts.retain(|h| h.link.as_ref().is_none_or(|l| l.panel != id));
                    d.panels.retain(|p| p.id != id);
                }
                _ => return Err(err("unsupported")),
            }
            Ok(())
        })?;
        if kind == "host" {
            self.close_host(id).await;
        }
        Ok(())
    }
    pub async fn close_host(&self, id: &str) {
        lock(&self.sftp).remove(id);
        self.ssh.close(id).await;
    }
    pub fn save_snippet(&self, mut s: Snippet) -> Result<()> {
        self.vault.change(|d| {
            match d.snippets.iter_mut().find(|x| x.id == s.id) {
                Some(x) => *x = s,
                None => {
                    s.id = id();
                    d.snippets.push(s);
                }
            }
            Ok(())
        })
    }
    pub fn save_forward(&self, mut f: Forward) -> Result<()> {
        f.name = f.name.trim().into();
        self.forwards.stop(&f.id);
        self.vault.change(|d| {
            match d.forwards.iter_mut().find(|x| x.id == f.id) {
                Some(x) => *x = f,
                None => {
                    f.id = id();
                    d.forwards.push(f);
                }
            }
            Ok(())
        })
    }
    pub fn start_forward(&self, id: &str) -> Result<()> {
        let f = self.vault.read(|d| d.forwards.iter().find(|f| f.id == id).cloned())?;
        self.forwards.start(f.ok_or_else(|| err("forward_missing"))?);
        Ok(())
    }
    pub fn generate_key(&self, name: &str) -> Result<()> {
        let k = crate::keys::generate(name)?;
        self.vault.change(|d| {
            d.keys.push(k);
            Ok(())
        })
    }
    /// A key that only works together with a security key, for example a YubiKey
    pub async fn token_key(&self, name: &str, verify: bool) -> Result<()> {
        self.vault.read(|_| ())?;
        let k = self.ssh.fido.ssh_key(name, verify).await?;
        self.vault.change(|d| {
            d.keys.push(k);
            Ok(())
        })
    }
    /// From now on this security key opens the vault, as well as the master password.
    pub async fn add_token(&self, name: &str) -> Result<()> {
        let (salt, not) = self.vault.token_salt()?;
        let (credential, secret) = self.ssh.fido.new_secret(name, not, salt).await?;
        self.vault.add_token(name, credential, salt, secret)
    }
    pub async fn unlock_with_token(&self) -> Result<()> {
        let (salt, ids) = self.vault.tokens_there()?;
        let (id, secret) = self.ssh.fido.secret(ids, salt).await?;
        self.vault.unlock_with_token(&id, &secret)
    }
    pub fn import_key(&self, name: &str, text: &str, passphrase: Option<&str>, keep: bool) -> Result<()> {
        let k = crate::keys::import(name, text, passphrase, keep)?;
        self.vault.change(|d| {
            if d.keys.iter().any(|x| x.fingerprint == k.fingerprint) {
                return Err(err("key_exists"));
            }
            d.keys.push(k);
            Ok(())
        })
    }
    /// Takes over hosts and unencrypted keys of OpenSSH. Returns how many hosts are new.
    /// Whether there are hosts of OpenSSH to import, to suggest it on a fresh install.
    pub fn openssh_there(&self) -> bool {
        self.ssh
            .home
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("config")).ok())
            .is_some_and(|t| !config::parse(&t, "").is_empty())
    }
    pub fn import_openssh(&self) -> Result<usize> {
        let dir = self.ssh.home.clone().ok_or_else(|| err("file_not_found"))?;
        let text = std::fs::read_to_string(dir.join("config"))?;
        let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let found = config::parse(&text, &user);
        self.vault.change(|d| {
            let mut added = vec![];
            for f in &found {
                if d.hosts.iter().any(|h| h.name == f.name && h.address == f.address && h.port == f.port) {
                    continue;
                }
                let key = f.key.as_ref().and_then(|k| {
                    let p = k
                        .strip_prefix("~/")
                        .map_or_else(|| PathBuf::from(k), |r| dir.parent().unwrap_or(&dir).join(r));
                    let text = std::fs::read_to_string(p).ok()?;
                    let k = crate::keys::import(&f.name, &text, None, false).ok()?;
                    if let Some(x) = d.keys.iter().find(|x| x.fingerprint == k.fingerprint) {
                        return Some(x.id.clone());
                    }
                    d.keys.push(k);
                    d.keys.last().map(|k| k.id.clone())
                });
                let h = Host {
                    id: id(),
                    name: f.name.clone(),
                    address: f.address.clone(),
                    port: f.port,
                    user: f.user.clone(),
                    key,
                    ..Default::default()
                };
                added.push((h.id.clone(), f.jump.clone()));
                d.hosts.push(h);
            }
            // Only after all hosts are there. A jump over something else than a named host stays out.
            for (id, jump) in &added {
                let to =
                    jump.as_ref().and_then(|j| d.hosts.iter().find(|h| &h.name == j)).map(|h| h.id.clone());
                if let Some(h) = d.hosts.iter_mut().find(|h| &h.id == id) {
                    h.jump = to;
                }
            }
            Ok(added.len())
        })
    }

    // ── Panels ────────────────────────────────────────────────────────────────
    pub fn panel(&self, id: &str) -> Result<Arc<Client>> {
        if let Some(c) = lock(&self.panels).get(id) {
            return Ok(c.clone());
        }
        let c = Arc::new(Client::new(self.vault.panel(id)?)?);
        lock(&self.panels).insert(id.into(), c.clone());
        Ok(c)
    }
    /// Begins to connect a panel. Fails with `panel_certificate` and the fingerprint if nobody vouches for it.
    pub async fn link(self: &Arc<Self>, url: &str, pin: Option<String>) -> Result<Linking> {
        self.vault.read(|_| ())?;
        let url = panel::address(url)?;
        let l = match panel::link(&url, pin, &device()).await {
            Err(e) if e.is("panel_certificate") => {
                let mut e = e;
                e.params = json!({ "fingerprint": panel::certificate(&url).await? });
                return Err(e);
            }
            r => r?,
        };
        let stop = CancellationToken::new();
        if let Some(old) = lock(&self.linking).replace(stop.clone()) {
            old.cancel();
        }
        Ok(l)
    }
    /// Waits for the answer of the person in the browser and saves the panel.
    pub async fn linked(&self, l: Linking) -> Result<String> {
        let stop = lock(&self.linking).clone().ok_or_else(|| err("cancelled"))?;
        let p = tokio::select! {
            () = stop.cancelled() => return Err(err("cancelled")),
            p = l.wait() => p?,
        };
        self.keep(p).await
    }
    async fn keep(&self, p: crate::vault::Panel) -> Result<String> {
        // Its old key is not needed any more. A panel that no longer knows it only refuses.
        let old =
            self.vault.read(|d| d.panels.iter().find(|x| x.url == p.url && x.user == p.user).cloned())?;
        let id = self.vault.change(|d| {
            // The same panel again: hosts of its machines stay connected to it.
            match d.panels.iter_mut().find(|x| x.url == p.url && x.user == p.user) {
                Some(x) => {
                    *x = crate::vault::Panel { id: x.id.clone(), ..p };
                    Ok(x.id.clone())
                }
                None => {
                    let id = p.id.clone();
                    d.panels.push(p);
                    Ok(id)
                }
            }
        })?;
        lock(&self.panels).clear();
        if let Some(o) = old
            && let Some(k) = o.key_id.clone()
            && let Ok(c) = Client::new(o)
        {
            tokio::spawn(async move { c.api("DELETE", &format!("/account/api-keys/{k}"), None).await });
        }
        Ok(id)
    }
    /// Connects a panel with a ticket that the person made there. Fails like [`App::link`] without a certificate.
    pub async fn claim(&self, host: &str, ticket: &str, pin: Option<String>) -> Result<String> {
        self.vault.read(|_| ())?;
        let url = panel::address(host)?;
        let mut r = panel::claim(&url, ticket, pin.clone(), &device()).await;
        // A panel at home may have no certificate at all. The ticket did not leave this computer yet.
        if r.as_ref().is_err_and(|e| e.is("panel_unreachable") || e.is("panel_certificate"))
            && let Ok(plain) = panel::address(&format!("http://{host}"))
            && panel::speaks(&plain).await
        {
            r = panel::claim(&plain, ticket, pin, &device()).await;
        }
        match r {
            Err(mut e) if e.is("panel_certificate") => {
                e.params = json!({ "fingerprint": panel::certificate(&url).await? });
                Err(e)
            }
            r => self.keep(r?).await,
        }
    }
    /// What a link of a panel is about. The ticket works once.
    pub async fn ticket(&self, panel: &str, ticket: &str) -> Result<Value> {
        // The version only tells old programs that there is a newer one. This app needs no key, it has its own.
        let body = json!({ "ticket": ticket, "version": 1_000_000, "keyless": true });
        let mut v = self.panel(panel)?.api("POST", "/desktop/open", Some(&body)).await?;
        if let Some(o) = v.as_object_mut() {
            o.remove("key");
        }
        Ok(v)
    }
    /// What a game server understands, for command suggestions: its software, the commands of its plugins,
    /// and who is online. Nothing of this is needed to run a command, so a failure only means fewer suggestions.
    pub async fn mc(&self, panel: &str, server: &str) -> Result<Value> {
        let c = self.panel(panel)?;
        let info = c.api("GET", &format!("/servers/{server}/minecraft"), None).await?;
        if info["supported"] != Value::Bool(true) {
            return Ok(json!({ "supported": false }));
        }
        let software = info["info"]["software"].clone();
        // Both may be refused by permissions. Suggestions work without them.
        let cmd_path = format!("/servers/{server}/minecraft/commands");
        let player_path = format!("/servers/{server}/minecraft/players");
        let (plugins, players) =
            tokio::join!(c.api("GET", &cmd_path, None), c.api("GET", &player_path, None));
        Ok(json!({
            "supported": true,
            "software": software,
            "plugins": plugins.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default(),
            "players": players.ok().and_then(|v| v["online"].as_array().cloned()).unwrap_or_default(),
        }))
    }
    /// The picture of a game server as an address of data, if it has one.
    pub async fn picture(&self, panel: &str, server: &str) -> Result<Option<String>> {
        let b = self.panel(panel)?.bytes(&format!("/servers/{server}/minecraft/icon"), 300_000).await?;
        use base64::Engine;
        Ok(b.starts_with(b"\x89PNG").then(|| {
            format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&b))
        }))
    }

    pub fn arrived(&self, link: &str) {
        let Some(l) = crate::links::parse(link) else { return };
        lock(&self.links).push(l);
        (self.asker.emit)(Event::Link);
    }
    pub fn take_links(&self) -> Vec<crate::links::AppLink> {
        std::mem::take(&mut *lock(&self.links))
    }
    pub fn unlink(&self) {
        if let Some(s) = lock(&self.linking).take() {
            s.cancel();
        }
    }
    /// Servers, websites and virtual machines of a panel.
    pub async fn overview(&self, panel: &str) -> Result<Value> {
        let c = self.panel(panel)?;
        let servers = async {
            let mut all: Vec<Value> = vec![];
            let mut cursor = String::new();
            for _ in 0..20 {
                let page =
                    c.api("GET", &format!("/servers?scope=mine&kind=all&limit=100{cursor}"), None).await?;
                all.extend(page["items"].as_array().cloned().unwrap_or_default());
                match page["nextCursor"].as_str() {
                    Some(n) if n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) => {
                        cursor = format!("&cursor={n}");
                    }
                    _ => break,
                }
            }
            Ok::<_, crate::error::Error>(all)
        };
        let (servers, vms) = tokio::join!(servers, c.api("GET", "/vms", None));
        // Older panels have no virtual machines.
        Ok(json!({ "servers": servers?, "vms": vms.unwrap_or_else(|_| json!([])) }))
    }
    /// The saved host of a virtual machine, with the address it has now.
    pub async fn vm_host(&self, panel: &str, vm: &str) -> Result<String> {
        let c = self.panel(panel)?;
        let v = c.api("GET", &format!("/vms/{vm}"), None).await?;
        let (address, port) = vm_address(&v, &c.panel.url)?;
        let link = Link { panel: panel.into(), vm: vm.into() };
        self.vault.change(|d| {
            let at = d.hosts.iter().position(|h| h.link.as_ref() == Some(&link));
            let at = at.unwrap_or_else(|| {
                d.hosts.push(Host { id: id(), link: Some(link), ..Default::default() });
                d.hosts.len() - 1
            });
            let h = &mut d.hosts[at];
            h.name = v["name"].as_str().unwrap_or(vm).into();
            (h.address, h.port) = (address, port);
            if h.user.is_empty() {
                h.user = v["username"].as_str().filter(|u| !u.is_empty()).unwrap_or("root").into();
            }
            Ok(h.id.clone())
        })
    }

    // ── Connections ───────────────────────────────────────────────────────────
    pub async fn conn(&self, host: &str) -> Result<Arc<Conn>> {
        let mut h = self.vault.host(host)?;
        if let Some(l) = &h.link {
            // Without the panel the last address may still be right.
            match self.vm_host(&l.panel, &l.vm).await {
                Ok(_) => h = self.vault.host(host)?,
                Err(e) if e.is("vm_no_ssh") || h.address.is_empty() => return Err(e),
                Err(_) => {}
            }
        }
        let c = self.ssh.get(&h).await?;
        let _ = self.vault.change(|d| {
            d.hosts.iter_mut().filter(|x| x.id == h.id).for_each(|x| x.used = now());
            Ok(())
        });
        Ok(c)
    }
    pub async fn open_shell(&self, host: &str, size: (u16, u16), sink: Sink) -> Result<String> {
        let c = self.conn(host).await?;
        let startup = self.vault.host(host)?.startup;
        let w = self.sessions.add(sink);
        Ok(self.sessions.run(w, |rx, out| term::shell(c, size, startup, rx, out)))
    }
    pub fn open_local(&self, size: (u16, u16), sink: Sink) -> Result<String> {
        term::local(&self.sessions, size, sink)
    }
    pub fn open_serial(&self, panel: &str, vm: String, sink: Sink) -> Result<String> {
        let c = self.panel(panel)?;
        let w = self.sessions.add(sink);
        Ok(self.sessions.run(w, |rx, out| async move { c.serial(&vm, rx, out).await }))
    }
    /// Whether a machine is used by its screen. Ready images have a login for SSH, everything else was installed
    /// from an ISO and shows its picture, like Windows or a desktop.
    pub async fn vm_graphic(&self, panel: &str, vm: &str) -> Result<bool> {
        let v = self.panel(panel)?.api("GET", &format!("/vms/{vm}"), None).await?;
        Ok(v["username"].is_null() || v["os"].as_str().is_some_and(|o| o.to_lowercase().contains("windows")))
    }
    pub fn open_screen(&self, panel: &str, vm: String, sink: Sink) -> Result<String> {
        let c = self.panel(panel)?;
        let w = self.sessions.add(sink);
        Ok(self.sessions.run(w, |rx, out| async move { c.screen(&vm, rx, out).await }))
    }
    pub fn open_console(&self, panel: &str, server: String, sink: Sink) -> Result<String> {
        let c = self.panel(panel)?;
        let w = self.sessions.add(sink);
        Ok(self.sessions.run(w, |rx, out| async move { c.console(&server, rx, out).await }))
    }

    /// A terminal that somebody else shares
    pub fn open_guest(&self, code: String, sink: Sink) -> Result<String> {
        crate::peers::Ticket::parse(&code, "watch")?;
        let w = self.sessions.add(sink);
        let peers = self.peers.clone();
        Ok(self.sessions.run(w, |rx, out| peers.watch(code, rx, out)))
    }
    /// A host with its login for somebody else. A machine of a panel gets the address it has now.
    pub async fn pass_make(&self, host: &str) -> Result<crate::pass::Made> {
        if let Some(l) = self.vault.host(host)?.link {
            match self.vm_host(&l.panel, &l.vm).await {
                Err(e) if self.vault.host(host)?.address.is_empty() => return Err(e),
                _ => {}
            }
        }
        self.vault.read(|d| crate::pass::make(d, host))?
    }
    pub fn pass_take(&self, code: &str, password: &str) -> Result<String> {
        self.vault.change(|d| crate::pass::take(d, code, password))
    }

    // ── Files ─────────────────────────────────────────────────────────────────
    pub async fn fs(&self, p: &Place) -> Result<Fs> {
        Ok(match p {
            Place::Local => Arc::new(Local),
            Place::Server { panel, id } => {
                Arc::new(Airlink { client: self.panel(panel)?, server: id.clone() })
            }
            Place::Host { id } => {
                let slot = lock(&self.sftp).entry(id.clone()).or_default().clone();
                let mut slot = slot.lock().await;
                if let Some(s) = slot.as_ref().filter(|s| s.alive()) {
                    return Ok(Arc::new(SftpFiles(s.clone())));
                }
                let s = Arc::new(Sftp::open(self.conn(id).await?).await?);
                *slot = Some(s.clone());
                Arc::new(SftpFiles(s))
            }
        })
    }
    pub async fn copy(
        &self,
        from: Place,
        paths: Vec<String>,
        to: Place,
        dir: String,
        cut: bool,
    ) -> Result<View> {
        let (a, b) = (self.fs(&from).await?, self.fs(&to).await?);
        let r = Request { from: (from, a), paths, to: (to, b), dir, cut, quiet: false };
        Ok(self.transfers.start(r).0)
    }
    /// Removes the copies of remote files when the app ends.
    pub fn clean(&self) {
        self.mc_shutdown();
        let _ = std::fs::remove_dir_all(&self.cache);
    }
    fn scratch(&self) -> Result<String> {
        let dir = self.cache.join(id());
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        std::fs::set_permissions(&self.cache, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(dir.to_str().ok_or_else(|| err("io"))?.replace('\\', if cfg!(windows) { "/" } else { "\\" }))
    }
    /// Writes a shortcut into a folder of its own, from where it is dragged to the desktop.
    pub fn shortcut(&self, name: &str, key: &str, exe: &str) -> Result<String> {
        let (file, text) =
            crate::shortcut::make(name, key, exe, std::env::consts::OS).ok_or_else(|| err("io"))?;
        let path = crate::util::join(&self.scratch()?, &file);
        std::fs::write(&path, text)?;
        // Desktops of Linux start only what may be run.
        #[cfg(target_os = "linux")]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        Ok(path)
    }
    /// Files of this computer go to the recycle bin of the system unless they should be gone for good.
    pub async fn remove(&self, place: &Place, paths: Vec<String>, forever: bool) -> Result<Vec<String>> {
        if forever || *place != Place::Local {
            return self.fs(place).await?.remove(&paths).await;
        }
        #[cfg(target_os = "android")]
        return Err(err("no_trash"));
        #[cfg(not(target_os = "android"))]
        {
            tokio::task::spawn_blocking(move || trash::delete_all(&paths))
                .await
                .map_err(|e| fail("io", e))?
                .map_err(|e| fail("no_trash", e))?;
            Ok(vec![])
        }
    }
    /// Copies files here, so they can be dragged into another program. Returns their paths.
    pub async fn stage(&self, from: Place, paths: Vec<String>) -> Result<Vec<String>> {
        if from == Place::Local {
            return Ok(paths);
        }
        let dir = self.scratch()?;
        let out: Vec<_> = paths.iter().map(|p| join(&dir, base(p))).collect();
        let to: Fs = Arc::new(Local);
        let r = Request {
            from: (from.clone(), self.fs(&from).await?),
            paths,
            to: (Place::Local, to),
            dir,
            cut: false,
            quiet: false,
        };
        let v = self.transfers.start(r).1.await.map_err(|e| fail("io", e))?;
        match v.state {
            State::Done => Ok(out),
            State::Cancelled => Err(err("cancelled")),
            _ => Err(v
                .error
                .or_else(|| v.problems.into_iter().next().map(|p| p.error))
                .unwrap_or_else(|| err("io"))),
        }
    }
    /// Copies a file here for a program of this computer and sends every saved change back. An editor may show
    /// anything, but the program that the system chooses only gets files that cannot run.
    pub async fn edit(self: &Arc<Self>, place: Place, path: String, editor: bool) -> Result<String> {
        if !editor && !harmless(base(&path)) {
            return Err(err("not_opened"));
        }
        if place == Place::Local {
            return Ok(path);
        }
        let fs = self.fs(&place).await?;
        let before = etag(&fs.stat(&path).await?);
        let copy = self.stage(place.clone(), vec![path.clone()]).await?.into_iter().next();
        let copy = copy.ok_or_else(|| err("io"))?;
        // Taken now, so that a change right after opening counts.
        let sent = here(&copy).ok_or_else(|| err("io"))?;
        tokio::spawn(self.clone().watch(place, path, copy.clone(), before, sent));
        Ok(copy)
    }
    async fn watch(
        self: Arc<Self>,
        place: Place,
        path: String,
        copy: String,
        mut there: String,
        mut sent: Seen,
    ) {
        let mut seen = sent;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // Some programs replace the file, so it may be missing for a moment.
            let Some(now) = here(&copy) else {
                if !self.cache.exists() {
                    return;
                }
                continue;
            };
            // Unchanged, or still being written
            if now == sent || std::mem::replace(&mut seen, now) != now {
                continue;
            }
            sent = now;
            let r = self.send_back(&place, &path, &copy, &mut there).await;
            if r.as_ref().is_err_and(|e| e.is("cancelled")) {
                continue;
            }
            (self.asker.emit)(Event::Edited { name: base(&path).into(), error: r.err() });
        }
    }
    async fn send_back(&self, place: &Place, path: &str, copy: &str, there: &mut String) -> Result<()> {
        let fs = self.fs(place).await?;
        if fs.stat(path).await.is_ok_and(|e| etag(&e) != *there) {
            let detail = json!({ "names": [base(path)], "count": 1, "folder": crate::util::parent(path), "edited": true });
            let a = self.asker.ask(Ask::Conflict, base(path), detail, vec![], false).await?;
            if a.values.first().map(String::as_str) != Some("replace") {
                return Err(err("cancelled"));
            }
        }
        let (size, body) = crate::files::Files::read(&Local, copy).await?;
        fs.write(path, size, Meta::default(), body, Arc::new(|_| {})).await?;
        *there = etag(&fs.stat(path).await?);
        Ok(())
    }
    pub async fn read_text(&self, place: &Place, path: &str) -> Result<Text> {
        let fs = self.fs(place).await?;
        let e = fs.stat(path).await?;
        if e.size > TEXT_MAX {
            return Err(err("too_large_for_editor"));
        }
        let (_, mut body) = fs.read(path).await?;
        let mut all = vec![];
        while let Some(b) = body.next().await {
            all.extend_from_slice(&b?);
            if all.len() as u64 > TEXT_MAX {
                return Err(err("too_large_for_editor"));
            }
        }
        if all.contains(&0) {
            return Err(err("not_text"));
        }
        let text = String::from_utf8(all).map_err(|_| err("not_text"))?;
        Ok(Text { text, etag: etag(&e) })
    }
    /// `before` is the state that was read. Without it an existing file is replaced.
    pub async fn write_text(
        &self,
        place: &Place,
        path: &str,
        text: String,
        before: Option<&str>,
    ) -> Result<String> {
        let fs = self.fs(place).await?;
        if let Some(b) = before
            && etag(&fs.stat(path).await?) != b
        {
            return Err(err("file_changed_there"));
        }
        let size = text.len() as u64;
        let body = Box::pin(futures_util::stream::iter([Ok(bytes::Bytes::from(text))]));
        fs.write(path, size, Meta::default(), body, Arc::new(|_| {})).await?;
        Ok(etag(&fs.stat(path).await?))
    }
}
/// How this computer is called in the panel.
fn device() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .unwrap_or_default();
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
    let system = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "android") {
        "Android"
    } else {
        "Linux"
    };
    if name.is_empty() { system.into() } else { format!("{name} ({system})") }
}
/// Where SSH of a virtual machine answers: an opened port of its node, or an address of its own.
fn vm_address(v: &Value, panel: &str) -> Result<(String, u16)> {
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    if let Some(p) = list("forwards").iter().find(|f| f["protocol"] == "tcp" && f["target"] == 22)
        && let Some(port) = p["port"].as_u64().and_then(|p| u16::try_from(p).ok())
    {
        let node = v["nodeAddress"].as_str().filter(|a| !a.is_empty()).map(Into::into);
        let node = node.or_else(|| reqwest::Url::parse(panel).ok()?.host_str().map(Into::into));
        return node.map(|n: String| (n, port)).ok_or_else(|| err("vm_no_ssh"));
    }
    let own =
        list("networks").iter().find(|n| n["nat"] == false).and_then(|n| n["ip"].as_str().map(Into::into));
    own.map(|ip: String| (ip, 22)).ok_or_else(|| err("vm_no_ssh"))
}
/// The store that a person's system offers.
#[cfg(not(target_os = "android"))]
pub fn system_store(name: &str) -> Box<dyn KeyStore> {
    Box::new(crate::vault::SystemStore(name.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_of_a_machine() {
        let nat = json!({ "networks": [{ "nat": true, "ip": "10.0.0.2" }], "forwards": [], "nodeAddress": "node.example" });
        assert!(vm_address(&nat, "https://p.example").unwrap_err().is("vm_no_ssh"));
        let mut open = nat.clone();
        open["forwards"] = json!([{ "protocol": "udp", "port": 1, "target": 22 }, { "protocol": "tcp", "port": 30022, "target": 22 }]);
        assert_eq!(vm_address(&open, "https://p.example").unwrap(), ("node.example".into(), 30022));
        open["nodeAddress"] = Value::Null;
        assert_eq!(vm_address(&open, "https://p.example").unwrap(), ("p.example".into(), 30022));
        let own = json!({ "networks": [{ "nat": true, "ip": "10.0.0.2" }, { "nat": false, "ip": "203.0.113.5" }], "forwards": [] });
        assert_eq!(vm_address(&own, "").unwrap(), ("203.0.113.5".into(), 22));
    }
    #[test]
    fn programs_do_not_run() {
        for n in [
            "a.exe",
            "a.txt.lnk",
            "run.sh",
            "x.js",
            "y.bat",
            "z.desktop",
            "noext",
            "m.xlsm",
            "a.html",
            "b.svg",
            ".bashrc",
        ] {
            assert!(!harmless(n), "{n}");
        }
        assert!(harmless("Photo.JPG") && harmless("server.properties"));
    }
}
