//! Minecraft in Airlink Desktop: a local bridge for the mod, and a launcher that starts the game with the mod
//! and joins one of the Minecraft servers of a connected panel.

use crate::app::App;
use crate::error::{Result, err, fail};
use crate::files::{Entry, Place};
use crate::launcher::{self, Busy, Launcher, Player, Work};
use crate::microsoft;
use crate::util::{lock, random};
use crate::vault::Panel;
use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const SETTINGS_FILE: &str = "minecraft.json";
const BRIDGE_FILE: &str = "bridge.json";
const LAUNCH_LOG: &str = "minecraft-launch.log";
const BRIDGE_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McSettings {
    pub memory_mb: u32,
}
impl Default for McSettings {
    fn default() -> Self {
        Self { memory_mb: 2048 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingJoin {
    pub panel: String,
    pub server: String,
    pub name: String,
    pub address: String,
}

/// The game that this app started
pub struct Game {
    child: std::process::Child,
    version: String,
}

pub struct Bridge {
    pub url: String,
    pub token: String,
    pub cancel: CancellationToken,
    pub task: JoinHandle<()>,
}

// ── Settings and files ─────────────────────────────────────────────────────

fn settings_path(app: &App) -> PathBuf {
    app.data.join(SETTINGS_FILE)
}

pub fn bridge_path(app: &App) -> PathBuf {
    app.data.join(BRIDGE_FILE)
}

pub fn launch_log(app: &App) -> PathBuf {
    app.data.join(LAUNCH_LOG)
}

pub fn load_settings(app: &App) -> McSettings {
    std::fs::read_to_string(settings_path(app))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings(app: &App, s: &McSettings) -> Result<()> {
    std::fs::create_dir_all(&app.data)?;
    std::fs::write(settings_path(app), serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

fn check_id(s: &str) -> Result<&str> {
    if s.is_empty() || s.len() > 80 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(err("not_found"));
    }
    Ok(s)
}

#[derive(Clone, Debug, Serialize)]
pub struct PhoneServer {
    pub id: String,
    pub panel: String,
    pub name: String,
    pub host: String,
    pub port: u16,
}
/// The port that Geyser opens for players on phones, from its `config.yml`. `java` is the port of the server itself.
fn geyser_port(config: &str, java: Option<u16>) -> Option<u16> {
    let mut inside = false;
    let (mut port, mut clone) = (None, false);
    for line in config.lines() {
        let line = line.split(" #").next().unwrap_or_default().trim_end();
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let (key, value) = text.split_once(':').unwrap_or((text, ""));
        let value = value.trim().trim_matches(['"', '\'']);
        if line.len() == text.len() {
            inside = key == "bedrock";
        } else if inside && key == "port" && port.is_none() {
            port = value.parse().ok().filter(|p| *p > 0);
        } else if inside && key == "clone-remote-port" {
            clone = value == "true";
        }
    }
    if clone { java } else { port }
}
/// Whether a server is made for the Minecraft of phones. The panel only tells the name of its egg.
fn is_bedrock(server: &Value) -> bool {
    let name = server["image"]["name"].as_str().unwrap_or_default().to_ascii_lowercase();
    ["bedrock", "pocketmine", "nukkit"].iter().any(|x| name.contains(x))
}
/// Whether a server could have Geyser: Minecraft of the Java Edition, or a proxy in front of it
fn maybe_geyser(server: &Value) -> bool {
    let image = &server["image"];
    let name = image["name"].as_str().unwrap_or_default().to_ascii_lowercase();
    image["players"] == true
        || image["features"].as_array().is_some_and(|f| f.iter().any(|x| x == "eula"))
        || ["velocity", "bungee", "waterfall"].iter().any(|x| name.contains(x))
}
/// The address goes into the command line of the game and comes from a panel, so only an address may pass.
fn plain_address(a: &str) -> bool {
    a.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '[')
        && a.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b))
}

// ── The local bridge for the mod ────────────────────────────────────────────

/// What the bridge can do. The app implements it; tests use a small stand-in.
#[async_trait]
pub trait McHost: Send + Sync {
    async fn servers(&self) -> Result<Vec<Value>>;
    async fn console(&self, panel: &str, server: &str, lines: usize) -> Result<Value>;
    async fn command(&self, panel: &str, server: &str, command: &str) -> Result<Value>;
    async fn power(&self, panel: &str, server: &str, action: &str) -> Result<Value>;
    async fn players(&self, panel: &str, server: &str) -> Result<Value>;
    async fn take_join(&self) -> Result<Option<Value>>;
}

struct HttpRequest {
    method: String,
    target: String,
    body: Vec<u8>,
    authorization: Option<String>,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn read_http(stream: &mut tokio::net::TcpStream) -> Option<HttpRequest> {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(p) = find_header_end(&buf) {
            break p;
        }
        if buf.len() > 32 << 10 {
            return None;
        }
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    if first.next().is_none_or(|v| !v.starts_with("HTTP/1.")) {
        return None;
    }
    let mut length = 0usize;
    let mut authorization = None;
    for line in lines {
        let Some((k, v)) = line.split_once(':') else { continue };
        if k.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
        if k.eq_ignore_ascii_case("content-length") {
            length = v.trim().parse().ok()?;
        }
        if k.eq_ignore_ascii_case("authorization") {
            authorization = Some(v.trim().to_owned());
        }
    }
    if length > 64 << 10 {
        return None;
    }
    let start = head_end + 4;
    while buf.len() < start + length {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > (128 << 10) {
            return None;
        }
    }
    Some(HttpRequest { method, target, body: buf[start..start + length].to_vec(), authorization })
}

fn same_token(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn authorized(req: &HttpRequest, token: &str) -> bool {
    req.authorization.as_deref().and_then(|h| h.strip_prefix("Bearer ")).is_some_and(|t| same_token(t, token))
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then_some(v)
    })
}

fn error_value(e: &crate::error::Error) -> Value {
    let message = if e.detail.is_empty() { e.code.clone() } else { format!("{}: {}", e.code, e.detail) };
    let message: String = if message.chars().count() > 300 {
        message.chars().take(300).collect::<String>() + "…"
    } else {
        message
    };
    json!({ "error": { "code": e.code, "message": message } })
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Error",
    }
}

async fn write_http(stream: &mut tokio::net::TcpStream, status: u16, value: &Value) {
    let body =
        serde_json::to_vec(value).unwrap_or_else(|_| b"{\"error\":{\"message\":\"internal\"}}".to_vec());
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status_text(status),
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&body).await;
    let _ = stream.shutdown().await;
}

fn parse_json_body(req: &HttpRequest) -> std::result::Result<Value, (u16, Value)> {
    if req.body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&req.body)
        .map_err(|_| (400, json!({ "error": { "message": "The request is not JSON." } })))
}

/// Handles one request. Every path needs the token that the app wrote to bridge.json.
async fn route(host: &Arc<dyn McHost>, req: &HttpRequest, auth_ok: bool) -> (u16, Value) {
    let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));
    let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
    let method = req.method.as_str();
    if !auth_ok {
        return (401, json!({ "error": { "message": "The bridge token is missing or wrong." } }));
    }
    match (method, seg.as_slice()) {
        ("GET", ["v1", "status"]) => (
            200,
            json!({ "ok": true, "service": "airlink-desktop", "version": env!("CARGO_PKG_VERSION"), "bridge": BRIDGE_VERSION }),
        ),
        ("GET", ["v1", "servers"]) => match host.servers().await {
            Ok(list) => (200, json!({ "servers": list })),
            Err(e) => (500, error_value(&e)),
        },
        ("GET", ["v1", "join"]) => match host.take_join().await {
            Ok(Some(j)) => (200, json!({ "join": j })),
            Ok(None) => (200, json!({ "join": null })),
            Err(e) => (500, error_value(&e)),
        },
        ("GET", ["v1", "panels", p, "servers", s, "console"]) => {
            if check_id(p).is_err() || check_id(s).is_err() {
                return (404, json!({ "error": { "message": "Unknown server." } }));
            }
            let lines = query_value(query, "lines")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(200)
                .clamp(1, 500);
            match host.console(p, s, lines).await {
                Ok(v) => (200, v),
                Err(e) => (500, error_value(&e)),
            }
        }
        ("GET", ["v1", "panels", p, "servers", s, "players"]) => {
            if check_id(p).is_err() || check_id(s).is_err() {
                return (404, json!({ "error": { "message": "Unknown server." } }));
            }
            match host.players(p, s).await {
                Ok(v) => (200, v),
                Err(e) => (500, error_value(&e)),
            }
        }
        ("POST", ["v1", "panels", p, "servers", s, "command"]) => {
            if check_id(p).is_err() || check_id(s).is_err() {
                return (404, json!({ "error": { "message": "Unknown server." } }));
            }
            let body = match parse_json_body(req) {
                Ok(b) => b,
                Err(e) => return e,
            };
            let command = body["command"].as_str().unwrap_or("").trim();
            if command.is_empty() || command.chars().count() > 4000 || command.contains(['\r', '\n']) {
                return (
                    400,
                    json!({ "error": { "message": "A command must be one line of 1 to 4000 characters." } }),
                );
            }
            match host.command(p, s, command).await {
                Ok(v) => (200, v),
                Err(e) => (500, error_value(&e)),
            }
        }
        ("POST", ["v1", "panels", p, "servers", s, "power"]) => {
            if check_id(p).is_err() || check_id(s).is_err() {
                return (404, json!({ "error": { "message": "Unknown server." } }));
            }
            let body = match parse_json_body(req) {
                Ok(b) => b,
                Err(e) => return e,
            };
            let action = body["action"].as_str().unwrap_or("");
            if !["start", "stop", "restart", "kill"].contains(&action) {
                return (400, json!({ "error": { "message": "Unknown power action." } }));
            }
            match host.power(p, s, action).await {
                Ok(v) => (200, v),
                Err(e) => (500, error_value(&e)),
            }
        }
        (_, ["v1", "servers"]) => (405, json!({ "error": { "message": "Method not allowed." } })),
        _ => (404, json!({ "error": { "message": "Unknown bridge path." } })),
    }
}

/// Starts the HTTP listener on a local port for the given host and token. Returns when the token is cancelled.
pub async fn serve(listener: TcpListener, host: Arc<dyn McHost>, token: String, cancel: CancellationToken) {
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((mut stream, _)) => {
                    let host = host.clone();
                    let token = token.clone();
                    tokio::spawn(async move {
                        let req = tokio::time::timeout(Duration::from_secs(15), read_http(&mut stream)).await.ok().flatten();
                        let Some(req) = req else { return };
                        let (status, value) = route(&host, &req, authorized(&req, &token)).await;
                        let _ = tokio::time::timeout(Duration::from_secs(15), write_http(&mut stream, status, &value)).await;
                    });
                }
                Err(_) => break,
            }
        }
    }
}

impl App {
    // ── Settings and status ───────────────────────────────────────────────
    pub fn mc_settings(&self) -> McSettings {
        load_settings(self)
    }

    pub async fn mc_status(self: &Arc<Self>) -> Value {
        let account =
            self.vault.read(|d| d.me.minecraft.as_ref().map(|a| a.name.clone())).unwrap_or_default();
        json!({
            "settings": self.mc_settings(),
            "account": account,
        })
    }

    pub async fn mc_save_settings(self: &Arc<Self>, settings: McSettings) -> Result<Value> {
        let settings = McSettings { memory_mb: settings.memory_mb.clamp(512, 65_536) };
        save_settings(self, &settings)?;
        Ok(self.mc_status().await)
    }

    /// Starts the bridge when somebody is signed in, and does nothing otherwise. Called when the vault opens.
    pub async fn mc_ensure_bridge(self: &Arc<Self>) -> Result<()> {
        launcher::remove_old_mod();
        if self.vault.read(|d| d.me.minecraft.is_some())? {
            self.mc_start_bridge().await?;
        } else {
            self.mc_stop_bridge();
        }
        Ok(())
    }

    pub async fn mc_start_bridge(self: &Arc<Self>) -> Result<()> {
        if lock(&self.bridge).is_some() {
            return Ok(());
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| fail("mc_bridge", e))?;
        let port = listener.local_addr().map_err(|e| fail("mc_bridge", e))?.port();
        let url = format!("http://127.0.0.1:{port}");
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random::<32>());
        let cancel = CancellationToken::new();
        write_bridge_file(self, &url, &token)?;
        let host: Arc<dyn McHost> = Arc::new(AppHost(Arc::downgrade(self)));
        let task = tokio::spawn(serve(listener, host, token.clone(), cancel.clone()));
        let fresh = Bridge { url, token, cancel, task };
        if let Some(old) = lock(&self.bridge).replace(fresh) {
            old.cancel.cancel();
            old.task.abort();
        }
        Ok(())
    }

    pub fn mc_stop_bridge(&self) {
        if let Some(old) = lock(&self.bridge).take() {
            old.cancel.cancel();
            old.task.abort();
        }
        let _ = std::fs::remove_file(bridge_path(self));
    }

    /// Ends the bridge when the vault locks or the app quits. A running game stays open.
    pub fn mc_shutdown(&self) {
        self.mc_stop_bridge();
    }

    /// The version of the game that runs now
    fn mc_running(&self) -> Option<String> {
        let mut guard = lock(&self.mc_game);
        if !matches!(guard.as_mut()?.child.try_wait(), Ok(None)) {
            *guard = None;
        }
        guard.as_ref().map(|g| g.version.clone())
    }

    // ── Microsoft account ─────────────────────────────────────────────────
    pub async fn mc_sign_in(&self) -> Result<microsoft::SignIn> {
        if cfg!(target_os = "android") {
            return Err(err("mc_desktop_only"));
        }
        self.vault.read(|_| ())?;
        let s = microsoft::SignIn::start(Default::default()).await?;
        if let Some(old) = lock(&self.mc_signing).replace(CancellationToken::new()) {
            old.cancel();
        }
        Ok(s)
    }
    pub async fn mc_signed_in(self: &Arc<Self>, s: microsoft::SignIn) -> Result<()> {
        let stop = lock(&self.mc_signing).clone().ok_or_else(|| err("cancelled"))?;
        let a = tokio::select! {
            () = stop.cancelled() => return Err(err("cancelled")),
            a = s.finish() => a?,
        };
        self.vault.change(|d| {
            d.me.minecraft = Some(a);
            Ok(())
        })?;
        self.mc_start_bridge().await
    }
    pub fn mc_sign_out(&self) -> Result<()> {
        self.mc_stop_bridge();
        self.vault.change(|d| {
            d.me.minecraft = None;
            Ok(())
        })
    }
    /// The account that plays. Without one that owns the game, nothing is loaded and nothing starts.
    async fn mc_player(&self) -> Result<Player> {
        let old = self.vault.read(|d| d.me.minecraft.clone())?.ok_or_else(|| err("mc_no_account"))?;
        let a = match microsoft::renew(old.clone(), &Default::default()).await {
            Ok(a) => a,
            // It was confirmed before. Without a network, that is enough for servers without online mode.
            Err(e) if e.is("microsoft_unreachable") => old.clone(),
            Err(e) => return Err(e),
        };
        if a.refresh != old.refresh {
            self.vault.change(|d| {
                d.me.minecraft = Some(a.clone());
                Ok(())
            })?;
        }
        Ok(Player { name: a.name, uuid: a.uuid, token: a.access })
    }

    // ── Starting the game ─────────────────────────────────────────────────
    /// How far the download is, or nothing when none runs
    pub fn mc_progress(&self) -> Value {
        lock(&self.mc_work)
            .as_ref()
            .map_or(Value::Null, |w| json!({ "done": w.done.load(Relaxed), "total": w.total.load(Relaxed) }))
    }
    /// Stops a download and a sign-in.
    pub fn mc_cancel(&self) {
        if let Some(w) = lock(&self.mc_work).as_ref() {
            w.stop.cancel();
        }
        if let Some(s) = lock(&self.mc_signing).take() {
            s.cancel();
        }
    }

    async fn mc_find_server(&self, panel: &str, server: &str) -> Result<(PendingJoin, String)> {
        let list = self.mc_server_list().await?;
        for s in &list {
            if s["id"].as_str() == Some(server) && s["panel"].as_str() == Some(panel) {
                let address = s["address"].as_str().unwrap_or_default();
                if !plain_address(address) {
                    return Err(err("mc_no_address"));
                }
                let join = PendingJoin {
                    panel: panel.to_owned(),
                    server: server.to_owned(),
                    name: s["name"].as_str().unwrap_or("Airlink server").to_owned(),
                    address: address.to_owned(),
                };
                return Ok((join, s["version"].as_str().unwrap_or_default().to_owned()));
            }
        }
        Err(err("not_minecraft"))
    }

    /// Starts the version of the server and joins it, or asks the game that runs already to join.
    pub async fn mc_launch(self: &Arc<Self>, server: Option<(String, String)>) -> Result<Value> {
        if cfg!(target_os = "android") {
            return Err(err("mc_desktop_only"));
        }
        let work = Arc::new(Work::default());
        {
            let mut now = lock(&self.mc_work);
            if now.is_some() {
                return Err(err("mc_busy"));
            }
            *now = Some(work.clone());
        }
        let _busy = Busy(&self.mc_work);
        tokio::select! {
            () = work.stop.cancelled() => Err(err("cancelled")),
            r = self.mc_start(server, &work) => r,
        }
    }
    async fn mc_start(self: &Arc<Self>, server: Option<(String, String)>, work: &Work) -> Result<Value> {
        let player = self.mc_player().await?;
        let (target, version) = match server {
            Some((panel, server)) => {
                let (t, v) = self.mc_find_server(&panel, &server).await?;
                (Some(t), v)
            }
            None => (None, launcher::MOD_GAME.into()),
        };
        self.mc_start_bridge().await?;
        if let Some(running) = self.mc_running() {
            // Only the mod can join from outside, and only a server of the same version.
            if target.is_none() || running != launcher::MOD_GAME || !version.contains(launcher::MOD_GAME) {
                return Err(err("mc_running"));
            }
            *lock(&self.pending_join) = target;
            return Ok(json!({ "launched": false }));
        }
        let memory = self.mc_settings().memory_mb;
        let launcher = Launcher::new(self.data.join("minecraft"))?;
        let bridge = bridge_path(self);
        let (command, version) = launcher
            .prepare(&version, target.as_ref().map(|t| t.address.as_str()), memory, &player, &bridge, work)
            .await?;
        lock(&self.pending_join).take();
        let log = std::fs::File::create(launch_log(self))?;
        let mut process = std::process::Command::new(&command.program);
        process
            .args(&command.args)
            .current_dir(&command.dir)
            .stdin(Stdio::null())
            .stderr(Stdio::from(log.try_clone()?))
            .stdout(Stdio::from(log));
        // Libraries of the AppImage do not fit the game.
        for name in ["LD_LIBRARY_PATH", "LD_PRELOAD"] {
            process.env_remove(name);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            process.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = process.spawn().map_err(|e| fail("mc_java_missing", e))?;
        // Whatever is wrong with the start shows in the first seconds.
        for _ in 0..24 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Some(end) = child.try_wait()? {
                if end.success() {
                    break;
                }
                return Err(fail("mc_crashed", launcher::last_words(&launch_log(self))));
            }
        }
        lock(&self.mc_game).replace(Game { child, version: version.clone() });
        Ok(json!({ "launched": true, "version": version }))
    }

    /// The Minecraft servers of all connected panels. Servers that the panel does not recognize as Minecraft are
    /// left out. This is also the list that the bridge gives to the mod.
    pub async fn mc_server_list(&self) -> Result<Vec<Value>> {
        let panels: Vec<(String, String)> = self
            .vault
            .read(|d| d.panels.iter().map(|p: &Panel| (p.id.clone(), p.name.clone())).collect::<Vec<_>>())?;
        let mut out = vec![];
        for (panel_id, panel_name) in panels {
            let Ok(c) = self.panel(&panel_id) else { continue };
            let Ok(overview) = self.overview(&panel_id).await else { continue };
            let servers = overview["servers"].as_array().cloned().unwrap_or_default();
            for s in servers {
                if s["kind"].as_str() != Some("server") {
                    continue;
                }
                let Some(id) = s["id"].as_str().filter(|id| check_id(id).is_ok()) else { continue };
                let host = s["address"]["host"].as_str().unwrap_or("");
                let port = s["address"]["port"].as_u64().unwrap_or(0);
                if host.is_empty() || port == 0 || port > 65535 {
                    continue;
                }
                let Ok(mc) = c.api("GET", &format!("/servers/{id}/minecraft"), None).await else { continue };
                if mc["supported"] != Value::Bool(true) {
                    continue;
                }
                let software = mc["info"]["software"].as_str().unwrap_or("Minecraft").to_owned();
                let version = mc["info"]["version"].as_str().unwrap_or("").to_owned();
                let mut names: Vec<String> = vec![];
                if let Ok(p) = c.api("GET", &format!("/servers/{id}/minecraft/players"), None).await
                    && let Some(online) = p["online"].as_array()
                {
                    for p in online {
                        if let Some(n) =
                            p.as_str().map(str::to_owned).or_else(|| p["name"].as_str().map(str::to_owned))
                        {
                            names.push(n);
                        }
                    }
                }
                let players = s["usage"]["players"].as_u64().unwrap_or(names.len() as u64) as usize;
                let address = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                };
                out.push(json!({
                    "id": id,
                    "shortId": s["shortId"],
                    "panel": panel_id,
                    "panelName": panel_name,
                    "name": s["name"].as_str().unwrap_or("Airlink server"),
                    "address": address,
                    "status": s["status"].as_str().unwrap_or("offline"),
                    "software": software,
                    "version": version,
                    "players": players,
                    "playerNames": names,
                    "image": s["image"]["name"].as_str().unwrap_or("Minecraft"),
                    "nodeOnline": s["node"]["online"].as_bool().unwrap_or(true),
                }));
            }
        }
        Ok(out)
    }

    // ── Minecraft on a phone ──────────────────────────────────────────────
    /// Servers that the Minecraft of a phone can join: Bedrock servers, and those of the Java Edition with Geyser.
    pub async fn mc_phone_servers(&self) -> Result<Vec<PhoneServer>> {
        let panels = self.vault.read(|d| d.panels.iter().map(|p| p.id.clone()).collect::<Vec<_>>())?;
        let mut out = vec![];
        for panel in panels {
            let Ok(all) = self.overview(&panel).await else { continue };
            for s in all["servers"].as_array().into_iter().flatten() {
                let Some(id) = s["id"].as_str().filter(|id| check_id(id).is_ok()) else { continue };
                let host = s["address"]["host"].as_str().unwrap_or_default();
                let port =
                    s["address"]["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0);
                let port = if is_bedrock(s) {
                    port
                } else if maybe_geyser(s) {
                    let place = Place::Server { panel: panel.clone(), id: id.into() };
                    self.geyser(&place).await.and_then(|c| geyser_port(&c, port))
                } else {
                    None
                };
                if let Some(port) = port.filter(|_| plain_address(host)) {
                    out.push(PhoneServer {
                        id: id.into(),
                        panel: panel.clone(),
                        name: s["name"].as_str().unwrap_or_default().into(),
                        host: host.into(),
                        port,
                    });
                }
            }
        }
        Ok(out)
    }
    /// The settings of Geyser on a server that has it. Read from its files, because the key of this app may do that,
    /// but may not ask the panel for plugins.
    async fn geyser(&self, place: &Place) -> Option<String> {
        let fs = self.fs(place).await.ok()?;
        let is = |e: &Entry| e.name.to_ascii_lowercase().starts_with("geyser");
        for (jars, configs) in [("/plugins", "/plugins"), ("/mods", "/config")] {
            let Ok(all) = fs.list(jars).await else { continue };
            if !all.iter().any(|e| is(e) && e.name.ends_with(".jar")) {
                continue;
            }
            let all = if jars == configs { all } else { fs.list(configs).await.ok()? };
            for e in all.iter().filter(|e| is(e) && e.dir) {
                if let Ok(t) = self.read_text(place, &format!("{configs}/{}/config.yml", e.name)).await {
                    return Some(t.text);
                }
            }
        }
        None
    }

    // ── What the bridge calls ──────────────────────────────────────────────
    async fn mc_console_log(&self, panel: &str, server: &str, lines: usize) -> Result<Value> {
        check_id(panel)?;
        check_id(server)?;
        let c = self.panel(panel)?;
        let lines = lines.clamp(1, 500);
        c.api("GET", &format!("/servers/{server}/console/log?lines={lines}"), None).await
    }

    async fn mc_command(&self, panel: &str, server: &str, command: &str) -> Result<Value> {
        check_id(panel)?;
        check_id(server)?;
        let c = self.panel(panel)?;
        c.api("POST", &format!("/servers/{server}/command"), Some(&json!({ "command": command }))).await?;
        Ok(json!({ "ok": true }))
    }

    async fn mc_power(&self, panel: &str, server: &str, action: &str) -> Result<Value> {
        check_id(panel)?;
        check_id(server)?;
        if !["start", "stop", "restart", "kill"].contains(&action) {
            return Err(err("invalid_action"));
        }
        let c = self.panel(panel)?;
        let r = c
            .api("POST", "/servers/power", Some(&json!({ "serverIds": [server], "action": action })))
            .await?;
        match r[0]["ok"].as_bool() {
            Some(true) => Ok(json!({ "ok": true })),
            _ => Err(err(r[0]["code"].as_str().unwrap_or("panel_error"))),
        }
    }

    async fn mc_online_players(&self, panel: &str, server: &str) -> Result<Value> {
        check_id(panel)?;
        check_id(server)?;
        let c = self.panel(panel)?;
        let p = c.api("GET", &format!("/servers/{server}/minecraft/players"), None).await?;
        let names: Vec<String> = p["online"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| {
                        p.as_str().map(str::to_owned).or_else(|| p["name"].as_str().map(str::to_owned))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "players": names }))
    }
}

struct AppHost(Weak<App>);

impl AppHost {
    fn app(&self) -> Result<Arc<App>> {
        self.0.upgrade().ok_or_else(|| err("vault_locked"))
    }
}

#[async_trait]
impl McHost for AppHost {
    async fn servers(&self) -> Result<Vec<Value>> {
        self.app()?.mc_server_list().await
    }
    async fn console(&self, panel: &str, server: &str, lines: usize) -> Result<Value> {
        self.app()?.mc_console_log(panel, server, lines).await
    }
    async fn command(&self, panel: &str, server: &str, command: &str) -> Result<Value> {
        self.app()?.mc_command(panel, server, command).await
    }
    async fn power(&self, panel: &str, server: &str, action: &str) -> Result<Value> {
        self.app()?.mc_power(panel, server, action).await
    }
    async fn players(&self, panel: &str, server: &str) -> Result<Value> {
        self.app()?.mc_online_players(panel, server).await
    }
    async fn take_join(&self) -> Result<Option<Value>> {
        let app = self.app()?;
        Ok(lock(&app.pending_join).take().and_then(|j| serde_json::to_value(j).ok()))
    }
}

fn write_bridge_file(app: &App, url: &str, token: &str) -> Result<()> {
    std::fs::create_dir_all(&app.data)?;
    let path = bridge_path(app);
    let body = json!({
        "version": BRIDGE_VERSION,
        "url": url,
        "token": token,
        "pid": std::process::id(),
        "app": "Airlink Desktop",
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&body)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nothing_starts_without_an_account_that_owns_the_game() {
        struct None;
        impl crate::vault::KeyStore for None {
            fn get(&self) -> Result<Option<String>> {
                Err(err("no_key_store"))
            }
            fn set(&self, _: &str) -> Result<()> {
                Err(err("no_key_store"))
            }
            fn remove(&self) -> Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let app =
            App::new(dir.path().join("data"), dir.path().join("cache"), Box::new(None), Arc::new(|_| {}));
        app.vault.create("long enough").unwrap();
        assert!(app.mc_launch(Option::None).await.unwrap_err().is("mc_no_account"));
        assert!(!dir.path().join("data/minecraft").exists());
        app.mc_shutdown();
    }
    #[test]
    fn finds_the_port_for_phones() {
        let new = "# Geyser\njava:\n  auth-type: floodgate\nbedrock:\n  # The port\n  address: 0.0.0.0\n  port: 25580 # free\n\nadvanced:\n  bedrock:\n    port: 1\n";
        assert_eq!(geyser_port(new, Some(25565)), Some(25580));
        let old = "bedrock:\n  port: 19132\n  clone-remote-port: true\nremote:\n  port: 25565\n";
        assert_eq!(geyser_port(old, Some(25570)), Some(25570));
        assert_eq!(geyser_port("bedrock:\n  port: 70000\n", Some(1)), None);
        assert_eq!(geyser_port("remote:\n  port: 25565\n", Some(1)), None);
        let server = |name: &str, eula: bool| json!({ "image": { "name": name, "features": if eula { vec!["eula"] } else { vec![] } } });
        assert!(maybe_geyser(&server("Paper", true)) && maybe_geyser(&server("Velocity", false)));
        assert!(!maybe_geyser(&server("Node.js", false)));
        assert!(is_bedrock(&server("Vanilla Bedrock", false)) && is_bedrock(&server("PocketMine-MP", false)));
        assert!(!is_bedrock(&server("Paper", true)));
    }
    #[test]
    fn only_addresses_reach_the_command_line() {
        for ok in ["1.2.3.4:25565", "[2001:db8::1]:25565", "mc.example-1.com:1"] {
            assert!(plain_address(ok), "{ok}");
        }
        for bad in ["", "--demo", "a b:1", "a;b:1", "-x:1"] {
            assert!(!plain_address(bad), "{bad}");
        }
    }

    struct Mock;
    #[async_trait]
    impl McHost for Mock {
        async fn servers(&self) -> Result<Vec<Value>> {
            Ok(vec![json!({ "id": "s1", "name": "SMP", "address": "mc.example:25565" })])
        }
        async fn console(&self, _p: &str, _s: &str, lines: usize) -> Result<Value> {
            Ok(json!({ "lines": [{ "s": 1, "t": 1, "x": format!("hello {lines}") }] }))
        }
        async fn command(&self, _p: &str, _s: &str, command: &str) -> Result<Value> {
            if command == "boom" { Err(fail("panel_error", "nope")) } else { Ok(json!({ "ok": true })) }
        }
        async fn power(&self, _p: &str, _s: &str, action: &str) -> Result<Value> {
            if action == "start" { Ok(json!({ "ok": true })) } else { Err(err("forbidden")) }
        }
        async fn players(&self, _p: &str, _s: &str) -> Result<Value> {
            Ok(json!({ "players": ["Alex"] }))
        }
        async fn take_join(&self) -> Result<Option<Value>> {
            Ok(Some(json!({ "address": "mc.example:25565", "name": "SMP" })))
        }
    }

    async fn raw(port: u16, request: &str) -> (u16, Value) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut all = String::new();
        s.read_to_string(&mut all).await.unwrap();
        let (head, body) = all.split_once("\r\n\r\n").unwrap();
        let code = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (code, serde_json::from_str(body).unwrap())
    }

    #[tokio::test]
    async fn bridge_speaks_to_the_mod_and_needs_the_token() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = CancellationToken::new();
        let task = tokio::spawn(serve(listener, Arc::new(Mock), "secret".into(), cancel.clone()));
        let get = |path: &str| {
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret\r\n\r\n")
        };
        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let (code, _) = raw(port, "GET /v1/servers HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
        assert_eq!(code, 401, "no token must be refused");
        let (code, v) = raw(port, &get("/v1/servers")).await;
        assert_eq!((code, v["servers"][0]["name"].as_str()), (200, Some("SMP")));
        let (code, v) = raw(port, &get("/v1/panels/p1/servers/s1/console?lines=7")).await;
        assert_eq!((code, v["lines"][0]["x"].as_str()), (200, Some("hello 7")));
        let (code, v) = raw(port, &get("/v1/join")).await;
        assert_eq!((code, v["join"]["address"].as_str()), (200, Some("mc.example:25565")));
        let (code, v) = raw(port, &post("/v1/panels/p1/servers/s1/command", r#"{"command":"list"}"#)).await;
        assert_eq!((code, v["ok"].as_bool()), (200, Some(true)));
        let (code, v) = raw(port, &post("/v1/panels/p1/servers/s1/command", r#"{"command":"boom"}"#)).await;
        assert_eq!((code, v["error"]["code"].as_str()), (500, Some("panel_error")));
        let (code, _) = raw(port, &post("/v1/panels/p1/servers/s1/command", r#"{"command":"a\nb"}"#)).await;
        assert_eq!(code, 400);
        let (code, v) = raw(port, &post("/v1/panels/p1/servers/s1/power", r#"{"action":"start"}"#)).await;
        assert_eq!((code, v["ok"].as_bool()), (200, Some(true)));
        let (code, _) = raw(port, &post("/v1/panels/p1/servers/s1/power", r#"{"action":"explode"}"#)).await;
        assert_eq!(code, 400);
        let (code, v) = raw(port, &get("/v1/panels/p1/servers/s1/players")).await;
        assert_eq!((code, v["players"][0].as_str()), (200, Some("Alex")));
        let (code, _) = raw(port, &get("/v1/panels/../servers/s1/console")).await;
        assert_eq!(code, 404);
        cancel.cancel();
        let _ = task.await;
    }
}
