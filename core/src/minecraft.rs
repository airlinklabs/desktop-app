//! Minecraft in Airlink Desktop: a local bridge for the mod, and a launcher that installs and starts the game
//! with the mod and joins one of the Minecraft servers of a connected panel.

pub mod launcher;

pub use launcher::McProgress;

use crate::app::App;
use crate::error::{Result, err, fail};
use crate::util::{lock, random};
use crate::vault::Panel;
use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// The mod jar that ships inside the desktop app. `scripts/minecraft-mod.sh` copies it here after a build.
pub const MOD_VERSION: &str = "1.0.0";
pub const MOD_FILE: &str = "airlink-mod-1.0.0.jar";
const MOD_JAR: &[u8] = include_bytes!("../resources/airlink-mod.jar");
const SETTINGS_FILE: &str = "minecraft.json";
const BRIDGE_FILE: &str = "bridge.json";
const LAUNCH_LOG: &str = "minecraft-launch.log";
const BRIDGE_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McSettings {
    pub enabled: bool,
    /// Empty means the usual place of the Minecraft launcher on this computer.
    pub game_dir: String,
    /// Name for offline play. Servers with online mode need a real Microsoft account and will refuse it.
    pub username: String,
    pub memory_mb: u32,
    /// Empty means the newest installed profile.
    pub version_id: String,
    /// Empty uses the Java runtime that the launcher downloads.
    pub java: String,
}
impl Default for McSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            game_dir: String::new(),
            username: "Player".into(),
            memory_mb: 2048,
            version_id: String::new(),
            java: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McProfile {
    pub id: String,
    pub game_version: String,
    pub loader: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingJoin {
    pub panel: String,
    pub server: String,
    pub name: String,
    pub address: String,
}

/// One already-built command line, split into program and arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct McCommand {
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub profile: String,
    pub game_version: String,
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

fn clean_settings(mut s: McSettings) -> McSettings {
    s.game_dir = s.game_dir.trim().to_owned();
    s.version_id = s.version_id.trim().to_owned();
    s.java = s.java.trim().to_owned();
    s.username = s.username.trim().to_owned();
    if s.username.len() < 3
        || s.username.len() > 16
        || !s.username.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        s.username = "Player".into();
    }
    s.memory_mb = s.memory_mb.clamp(512, 65536);
    s
}

fn save_settings(app: &App, s: &McSettings) -> Result<()> {
    std::fs::create_dir_all(&app.data)?;
    std::fs::write(settings_path(app), serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

/// The folder where the Airlink launcher keeps the game, libraries, assets and Java.
pub fn default_game_dir(app: &App) -> PathBuf {
    app.data.join("minecraft")
}

pub fn game_dir(app: &App, s: &McSettings) -> Option<PathBuf> {
    if !s.game_dir.is_empty() {
        return Some(PathBuf::from(&s.game_dir));
    }
    Some(default_game_dir(app))
}

pub fn mod_destination(game: &Path) -> PathBuf {
    game.join("mods").join(MOD_FILE)
}

/// Copies the mod that this app carries into the mods folder of the game. Does nothing when it is already there.
pub fn install_mod(game: &Path) -> Result<PathBuf> {
    if !game.exists() {
        return Err(err("mc_no_game"));
    }
    let dest = mod_destination(game);
    if std::fs::read(&dest).is_ok_and(|b| b == MOD_JAR) {
        return Ok(dest);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&dest, MOD_JAR)?;
    Ok(dest)
}

/// Fabric profiles that the official launcher already has in this game folder.
pub fn profiles(game: &Path) -> Vec<McProfile> {
    let dir = game.join("versions");
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut found: Vec<(std::time::SystemTime, McProfile)> = vec![];
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_version_id(&id) {
            continue;
        }
        let json = entry.path().join(format!("{id}.json"));
        let Ok(text) = std::fs::read_to_string(&json) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let main = v["mainClass"].as_str().unwrap_or_default();
        let inherits = v["inheritsFrom"].as_str().unwrap_or_default();
        if inherits.is_empty()
            || !(main.to_ascii_lowercase().contains("fabric") || id.to_ascii_lowercase().contains("fabric"))
        {
            continue;
        }
        let rest = id.strip_prefix("fabric-loader-").unwrap_or(&id);
        let (loader, game_version) = match rest.split_once('-') {
            Some((loader, version)) if loader.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
                (loader.to_owned(), version.to_owned())
            }
            _ => (String::new(), inherits.to_owned()),
        };
        let modified = std::fs::metadata(&json).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        found.push((modified, McProfile { id, game_version, loader }));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    found.into_iter().map(|(_, p)| p).collect()
}

fn valid_version_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        && s != "."
        && s != ".."
}

fn check_id(s: &str) -> Result<&str> {
    if s.is_empty() || s.len() > 80 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(err("not_found"));
    }
    Ok(s)
}

// ── Version files and command line ──────────────────────────────────────────

fn os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

fn os_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "",
    }
}

/// Rules of a version file. All features (demo, custom resolution, quick play) are off.
fn allowed(rules: Option<&Value>) -> bool {
    let Some(Value::Array(list)) = rules else { return true };
    let mut allow = false;
    for rule in list {
        let mut fits = true;
        if let Some(os) = rule.get("os").filter(|v| v.is_object()) {
            if let Some(name) = os["name"].as_str()
                && name != os_name()
            {
                fits = false;
            }
            if let Some(arch) = os["arch"].as_str()
                && arch != os_arch()
            {
                fits = false;
            }
            if let Some(version) = os["version"].as_str()
                && !version.is_empty()
            {
                // Rules with a version pattern are rare and only matter on old systems. Fail closed.
                fits = false;
            }
        }
        if let Some(features) = rule.get("features").and_then(Value::as_object)
            && features.values().any(|v| v.as_bool() == Some(true))
        {
            fits = false;
        }
        if fits {
            allow = rule["action"].as_str() == Some("allow");
        }
    }
    allow
}

/// `group:artifact:version[:classifier][@ext]` as a path below `libraries/`.
pub fn maven_path(name: &str) -> Option<String> {
    let (coords, ext) = match name.split_once('@') {
        Some((c, e)) => (c, e),
        None => (name, "jar"),
    };
    let parts: Vec<&str> = coords.split(':').collect();
    if parts.len() < 3 || parts.len() > 4 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    if !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))) {
        return None;
    }
    let (group, artifact, version) = (parts[0].replace('.', "/"), parts[1], parts[2]);
    let classifier = parts.get(3).map_or(String::new(), |c| format!("-{c}"));
    if !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("{group}/{artifact}/{version}/{artifact}-{version}{classifier}.{ext}"))
}

fn lib_path(lib: &Value) -> Option<String> {
    if !allowed(lib.get("rules")) {
        return None;
    }
    let name = lib["name"].as_str()?;
    if let Some(path) = lib["downloads"]["artifact"]["path"].as_str()
        && !path.contains("..")
        && !path.starts_with('/')
    {
        return Some(path.to_owned());
    }
    // Fabric profiles carry only a name and a repository; the usual Maven layout gives the path.
    maven_path(name)
}

fn substitute(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        let Some(end) = tail.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = &tail[..end];
        match vars.get(key) {
            Some(value) => out.push_str(value),
            None => {
                out.push_str("${");
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn add_arguments(list: &Value, args: &mut Vec<String>, vars: &HashMap<&str, String>) {
    match list {
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => args.push(substitute(s, vars)),
                    Value::Object(o) => {
                        if !allowed(o.get("rules")) {
                            continue;
                        }
                        match &o["value"] {
                            Value::String(s) => args.push(substitute(s, vars)),
                            Value::Array(values) => {
                                for v in values.iter().filter_map(Value::as_str) {
                                    args.push(substitute(v, vars));
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
        Value::String(s) => {
            for part in s.split_whitespace() {
                args.push(substitute(part, vars));
            }
        }
        _ => {}
    }
}

fn offline_uuid(name: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("OfflinePlayer:{name}").as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0f) | 0x30;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// Who the game logs in as: for now always an offline profile with the name from the settings.
#[derive(Clone, Debug)]
pub struct LaunchAuth {
    pub name: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
    pub xuid: String,
    pub client_id: String,
}

/// A profile with the name from the settings. Servers with online mode refuse it.
pub fn offline_auth(name: &str) -> LaunchAuth {
    LaunchAuth {
        name: name.to_owned(),
        uuid: offline_uuid(name),
        access_token: "0".into(),
        user_type: "legacy".into(),
        xuid: String::new(),
        client_id: String::new(),
    }
}

/// Builds the Java command for an installed profile.
pub fn build_command(
    game: &Path,
    settings: &McSettings,
    profile_id: Option<&str>,
    address: &str,
    java: &str,
    auth: &LaunchAuth,
) -> Result<McCommand> {
    let list = profiles(game);
    if list.is_empty() {
        return Err(err("mc_no_fabric"));
    }
    let chosen = match profile_id.filter(|p| !p.is_empty()) {
        Some(wanted) => {
            list.iter().find(|p| p.id == wanted).cloned().ok_or_else(|| err("mc_profile_missing"))?
        }
        None => list[0].clone(),
    };
    let profile_path = game.join("versions").join(&chosen.id).join(format!("{}.json", chosen.id));
    let profile: Value = serde_json::from_str(&std::fs::read_to_string(&profile_path)?)?;
    let base_id = profile["inheritsFrom"].as_str().unwrap_or(&chosen.id);
    if !valid_version_id(base_id) {
        return Err(err("mc_version_missing"));
    }
    let base_path = game.join("versions").join(base_id).join(format!("{base_id}.json"));
    let base: Value =
        serde_json::from_str(&std::fs::read_to_string(&base_path).map_err(|_| err("mc_version_missing"))?)?;
    let main_class = profile["mainClass"]
        .as_str()
        .or(base["mainClass"].as_str())
        .ok_or_else(|| err("mc_version_missing"))?;
    let libs_dir = game.join("libraries");
    let mut classpath: Vec<String> = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut missing: Vec<String> = vec![];
    for source in [&base, &profile] {
        if let Some(libs) = source["libraries"].as_array() {
            for lib in libs {
                let Some(rel) = lib_path(lib) else { continue };
                let full = libs_dir.join(&rel);
                if !seen.insert(full.clone()) {
                    continue;
                }
                if !full.is_file() {
                    missing.push(rel);
                    continue;
                }
                classpath.push(full.to_string_lossy().into_owned());
            }
        }
    }
    if !missing.is_empty() {
        return Err(fail("mc_library_missing", missing.join(", ")));
    }
    let client_jar = game.join("versions").join(base_id).join(format!("{base_id}.jar"));
    if !client_jar.is_file() {
        return Err(err("mc_version_jar_missing"));
    }
    classpath.push(client_jar.to_string_lossy().into_owned());

    let natives = game.join("versions").join(base_id).join("natives");
    std::fs::create_dir_all(&natives)?;
    let assets = game.join("assets");
    let asset_index = base["assetIndex"]["id"].as_str().or(base["assets"].as_str()).unwrap_or("legacy");
    let path_sep = if cfg!(windows) { ";" } else { ":" };
    let mut vars: HashMap<&str, String> = HashMap::new();
    let game_string = game.to_string_lossy().into_owned();
    for (k, v) in [
        ("auth_player_name", auth.name.clone()),
        ("version_name", chosen.id.clone()),
        ("game_directory", game_string.clone()),
        ("assets_root", assets.to_string_lossy().into_owned()),
        ("assets_index_name", asset_index.to_owned()),
        ("auth_uuid", auth.uuid.clone()),
        ("auth_access_token", auth.access_token.clone()),
        ("clientid", auth.client_id.clone()),
        ("auth_xuid", auth.xuid.clone()),
        ("user_type", auth.user_type.clone()),
        ("version_type", "Airlink".to_owned()),
        ("user_properties", "{}".to_owned()),
        ("launcher_name", "AirlinkDesktop".to_owned()),
        ("launcher_version", env!("CARGO_PKG_VERSION").to_owned()),
        ("natives_directory", natives.to_string_lossy().into_owned()),
        ("library_directory", libs_dir.to_string_lossy().into_owned()),
        ("classpath", classpath.join(path_sep)),
        ("classpath_separator", path_sep.to_owned()),
        ("quickPlayMultiplayer", address.to_owned()),
    ] {
        vars.insert(k, v);
    }

    let mut args: Vec<String> = vec![];
    let min_mem = settings.memory_mb.min(512);
    args.push(format!("-Xms{min_mem}m"));
    args.push(format!("-Xmx{}m", settings.memory_mb));
    if let Some(jvm) = base["arguments"].get("jvm") {
        add_arguments(jvm, &mut args, &vars);
    }
    if let Some(jvm) = profile["arguments"].get("jvm") {
        add_arguments(jvm, &mut args, &vars);
    }
    args.push(format!("-Djava.library.path={}", natives.to_string_lossy()));
    args.push("-Dminecraft.launcher.brand=AirlinkDesktop".into());
    args.push(format!("-Dminecraft.launcher.version={}", env!("CARGO_PKG_VERSION")));
    args.push("-cp".into());
    args.push(classpath.join(path_sep));
    args.push(main_class.to_owned());

    let mut game_args: Vec<String> = vec![];
    let mut legacy: Vec<String> = vec![];
    if let Some(arguments) = base["arguments"].get("game") {
        add_arguments(arguments, &mut game_args, &vars);
    } else if let Some(line) = base["minecraftArguments"].as_str() {
        add_arguments(&Value::String(line.to_owned()), &mut legacy, &vars);
    }
    if let Some(arguments) = profile["arguments"].get("game") {
        add_arguments(arguments, &mut game_args, &vars);
    }
    let mut joined = game_args;
    joined.extend(legacy);
    // Old argument sets have no version flags; new ones already carry them.
    if !joined.iter().any(|a| a == "--version") {
        joined.push("--version".into());
        joined.push(chosen.id.clone());
    }
    if !joined.iter().any(|a| a == "--gameDir") {
        joined.push("--gameDir".into());
        joined.push(game_string.clone());
    }
    if !joined.iter().any(|a| a == "--assetsDir") {
        joined.push("--assetsDir".into());
        joined.push(assets.to_string_lossy().into_owned());
    }
    if !joined.iter().any(|a| a == "--assetIndex") {
        joined.push("--assetIndex".into());
        joined.push(asset_index.to_owned());
    }
    if !joined.iter().any(|a| a == "--username") {
        joined.push("--username".into());
        joined.push(auth.name.clone());
    }
    if !joined.iter().any(|a| a == "--uuid") {
        joined.push("--uuid".into());
        joined.push(auth.uuid.clone());
    }
    if !joined.iter().any(|a| a == "--accessToken") {
        joined.push("--accessToken".into());
        joined.push(auth.access_token.clone());
    }
    if !joined.iter().any(|a| a == "--userType") {
        joined.push("--userType".into());
        joined.push(auth.user_type.clone());
    }
    args.extend(joined);

    Ok(McCommand {
        program: java.to_owned(),
        args,
        dir: game.to_path_buf(),
        profile: chosen.id,
        game_version: chosen.game_version,
    })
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
        let settings = self.mc_settings();
        let dir = game_dir(self, &settings);
        let found = dir.as_ref().map(|d| profiles(d)).unwrap_or_default();
        let mod_path = dir.as_ref().map(|d| mod_destination(d));
        json!({
            "settings": settings,
            "gameDir": dir.as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
            "gameDirExists": dir.as_ref().is_some_and(|d| d.is_dir()),
            "profiles": found,
            "modInstalled": mod_path.as_ref().is_some_and(|p| p.is_file()),
            "modPath": mod_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            "modVersion": MOD_VERSION,
            "bridgeRunning": lock(&self.bridge).as_ref().map(|b| b.url.clone()),
            "bridgeFile": bridge_path(self).to_string_lossy(),
            "gameRunning": self.mc_game_running(),
            "logFile": launch_log(self).to_string_lossy(),
            "progress": lock(&self.mc_progress).clone(),
            "supportedGame": launcher::SUPPORTED_GAME,
        })
    }

    pub async fn mc_versions(&self) -> Result<Value> {
        #[cfg(target_os = "android")]
        {
            return Err(err("mc_desktop_only"));
        }
        #[cfg(not(target_os = "android"))]
        launcher::versions().await
    }

    /// Downloads and installs one Minecraft version with Fabric, Java and all game files.
    pub async fn mc_install(self: &Arc<Self>, version: &str) -> Result<Value> {
        #[cfg(target_os = "android")]
        {
            let _ = version;
            return Err(err("mc_desktop_only"));
        }
        #[cfg(not(target_os = "android"))]
        {
            let mut settings = self.mc_settings();
            if !settings.enabled {
                return Err(err("mc_off"));
            }
            *lock(&self.mc_progress) = None;
            let built = launcher::install(self, version).await;
            *lock(&self.mc_progress) = None;
            let profile = built?;
            settings.version_id = profile.id;
            save_settings(self, &settings)?;
            Ok(self.mc_status().await)
        }
    }

    /// Starts the installed version without a server to join.
    pub async fn mc_play(self: &Arc<Self>) -> Result<Value> {
        #[cfg(target_os = "android")]
        {
            return Err(err("mc_desktop_only"));
        }
        #[cfg(not(target_os = "android"))]
        {
            let settings = self.mc_settings();
            if !settings.enabled {
                return Err(err("mc_off"));
            }
            if self.mc_game_running() {
                return Ok(json!({ "launched": false, "running": true }));
            }
            lock(&self.pending_join).take();
            let chosen = (!settings.version_id.is_empty()).then_some(settings.version_id.as_str());
            launcher::play(self, chosen).await
        }
    }

    pub async fn mc_save_settings(self: &Arc<Self>, settings: McSettings) -> Result<Value> {
        let settings = clean_settings(settings);
        save_settings(self, &settings)?;
        if settings.enabled {
            if let Err(e) = self.mc_start_bridge().await {
                eprintln!("Minecraft bridge did not start: {e}");
                return Err(e);
            }
        } else {
            self.mc_stop_bridge();
        }
        Ok(self.mc_status().await)
    }

    /// Starts the bridge when the integration is on, and does nothing otherwise. Called when the vault opens.
    pub async fn mc_ensure_bridge(self: &Arc<Self>) -> Result<()> {
        if self.mc_settings().enabled {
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

    pub fn mc_game_running(&self) -> bool {
        let mut guard = lock(&self.mc_child);
        let Some(child) = guard.as_mut() else { return false };
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                *guard = None;
                false
            }
            Ok(None) => true,
        }
    }

    pub fn mc_install_mod(self: &Arc<Self>) -> Result<Value> {
        let settings = self.mc_settings();
        let Some(game) = game_dir(self, &settings) else { return Err(err("mc_no_game")) };
        std::fs::create_dir_all(&game)?;
        let path = install_mod(&game)?;
        Ok(json!({ "path": path.to_string_lossy() }))
    }

    // ── Joining from the desktop app ──────────────────────────────────────
    /// Tells a running game, or the next start, to join this server. Also returns the address.
    pub async fn mc_join(self: &Arc<Self>, panel: &str, server: &str) -> Result<Value> {
        let target = self.mc_find_server(panel, server).await?;
        lock(&self.pending_join).replace(target.clone());
        Ok(json!({ "address": target.address, "running": self.mc_game_running(), "launched": false }))
    }

    async fn mc_find_server(&self, panel: &str, server: &str) -> Result<PendingJoin> {
        let list = self.mc_server_list().await?;
        for s in &list {
            if s["id"].as_str() == Some(server) && s["panel"].as_str() == Some(panel) {
                let address = s["address"].as_str().unwrap_or_default();
                if address.is_empty() {
                    return Err(err("mc_no_address"));
                }
                return Ok(PendingJoin {
                    panel: panel.to_owned(),
                    server: server.to_owned(),
                    name: s["name"].as_str().unwrap_or("Airlink server").to_owned(),
                    address: address.to_owned(),
                });
            }
        }
        Err(err("not_minecraft"))
    }

    /// Starts Minecraft with the bundled mod and joins the server, or asks a running game to join it.
    pub async fn mc_launch(self: &Arc<Self>, panel: &str, server: &str) -> Result<Value> {
        #[cfg(target_os = "android")]
        {
            let _ = (panel, server);
            return Err(err("mc_desktop_only"));
        }
        #[cfg(not(target_os = "android"))]
        {
            let settings = self.mc_settings();
            if !settings.enabled {
                return Err(err("mc_off"));
            }
            let target = self.mc_find_server(panel, server).await?;
            self.mc_start_bridge().await?;
            if self.mc_game_running() {
                lock(&self.pending_join).replace(target);
                return Ok(json!({ "launched": false, "running": true, "sent": true }));
            }
            let chosen = (!settings.version_id.is_empty()).then_some(settings.version_id.as_str());
            let mut out = launcher::launch(self, chosen, Some(&target.address), true).await?;
            lock(&self.pending_join).replace(target);
            if let Some(o) = out.as_object_mut() {
                o.insert("sent".into(), Value::Bool(true));
            }
            Ok(out)
        }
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

    #[test]
    fn maven_names() {
        assert_eq!(maven_path("org.ow2.asm:asm:9.7.1").unwrap(), "org/ow2/asm/asm/9.7.1/asm-9.7.1.jar");
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.3:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
        );
        assert_eq!(
            maven_path("net.fabricmc:intermediary:1.21.4@zip").unwrap(),
            "net/fabricmc/intermediary/1.21.4/intermediary-1.21.4.zip"
        );
        assert!(maven_path("a:b").is_none());
        assert!(maven_path("a:../b:1").is_none());
    }

    #[test]
    fn rules_follow_the_system() {
        let this_os = os_name();
        let mut rule = json!([{ "action": "allow", "os": { "name": "windows" } }]);
        assert_eq!(allowed(Some(&rule)), this_os == "windows");
        rule = json!([{ "action": "allow" }, { "action": "disallow", "os": { "name": this_os } }]);
        assert!(!allowed(Some(&rule)));
        let feature = json!([{ "action": "allow", "features": { "is_demo_user": true } }]);
        assert!(!allowed(Some(&feature)));
        assert!(allowed(None));
    }

    #[test]
    fn arguments_are_filled() {
        let mut vars = HashMap::new();
        vars.insert("auth_player_name", "Noah".to_owned());
        vars.insert("version_name", "fabric".to_owned());
        let mut args = vec![];
        add_arguments(
            &json!([
                "--username", "${auth_player_name}",
                { "rules": [{ "action": "allow", "features": { "is_demo_user": true } }], "value": "--demo" },
                { "rules": [{ "action": "allow" }], "value": ["--version", "${version_name}"] }
            ]),
            &mut args,
            &vars,
        );
        assert_eq!(args, ["--username", "Noah", "--version", "fabric"]);
    }

    fn fake_game() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path();
        let fabric = game.join("versions/fabric-loader-0.16.0-1.21.4");
        let vanilla = game.join("versions/1.21.4");
        std::fs::create_dir_all(fabric.join("natives")).unwrap();
        std::fs::create_dir_all(&vanilla).unwrap();
        std::fs::create_dir_all(game.join("libraries/com/example/lib/1.0")).unwrap();
        std::fs::write(game.join("libraries/com/example/lib/1.0/lib-1.0.jar"), b"x").unwrap();
        std::fs::write(vanilla.join("1.21.4.jar"), b"jar").unwrap();
        std::fs::write(
            vanilla.join("1.21.4.json"),
            json!({
                "mainClass": "net.minecraft.client.main.Main",
                "assets": "19",
                "assetIndex": { "id": "19" },
                "arguments": {
                    "jvm": ["-Djava.library.path=${natives_directory}", { "rules": [{"action":"allow","os":{"name":"osx"}}], "value": "-XstartOnFirstThread" }],
                    "game": ["--username", "${auth_player_name}", "--version", "${version_name}", "--gameDir", "${game_directory}", "--assetsDir", "${assets_root}", "--assetIndex", "${assets_index_name}", "--uuid", "${auth_uuid}", "--accessToken", "${auth_access_token}", "--userType", "${user_type}", "--versionType", "${version_type}"]
                },
                "libraries": [
                    { "name": "com.example:lib:1.0" },
                    { "name": "com.example:other:1.0", "rules": [{ "action": "disallow", "os": { "name": os_name() } }] }
                ]
            }).to_string(),
        )
        .unwrap();
        std::fs::write(
            fabric.join("fabric-loader-0.16.0-1.21.4.json"),
            json!({
                "id": "fabric-loader-0.16.0-1.21.4",
                "inheritsFrom": "1.21.4",
                "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
                "arguments": { "jvm": ["-DFabricMcEmu= net.minecraft.client.main.Main "], "game": [] },
                "libraries": []
            })
            .to_string(),
        )
        .unwrap();
        dir
    }

    #[test]
    fn launch_command_for_a_fabric_profile() {
        let dir = fake_game();
        let mut s =
            McSettings { enabled: true, username: "Noah_1".into(), memory_mb: 3072, ..Default::default() };
        let auth = offline_auth(&s.username);
        let cmd = build_command(dir.path(), &s, None, "mc.example.com:25565", "java", &auth).unwrap();
        assert_eq!(cmd.program, "java");
        assert_eq!(cmd.profile, "fabric-loader-0.16.0-1.21.4");
        assert_eq!(cmd.game_version, "1.21.4");
        assert!(cmd.args.contains(&"-Xmx3072m".to_owned()));
        assert!(cmd.args.iter().any(|a| a == "net.fabricmc.loader.impl.launch.knot.KnotClient"));
        let user = cmd.args.windows(2).find(|w| w[0] == "--username").unwrap();
        assert_eq!(user[1], "Noah_1");
        let cp = cmd.args.iter().position(|a| a == "-cp").unwrap();
        assert!(cmd.args[cp + 1].contains("lib-1.0.jar") && cmd.args[cp + 1].contains("1.21.4.jar"));
        assert!(!cmd.args[cp + 1].contains("other-1.0.jar"));
        // No fake Microsoft login: offline account.
        assert!(cmd.args.windows(2).any(|w| w[0] == "--accessToken" && w[1] == "0"));
        // A missing profile is an error, not a silent other version.
        s.version_id = "nope".into();
        assert!(
            build_command(dir.path(), &s, Some(&s.version_id), "x:1", "java", &auth)
                .unwrap_err()
                .is("mc_profile_missing")
        );
        let empty = tempfile::tempdir().unwrap();
        assert!(build_command(empty.path(), &s, None, "x:1", "java", &auth).unwrap_err().is("mc_no_fabric"));
        assert!(profiles(empty.path()).is_empty());
        // A Microsoft account puts its own token and user type on the command line.
        let microsoft = LaunchAuth {
            name: "Alex".into(),
            uuid: "0123456789abcdef0123456789abcdef".into(),
            access_token: "mc-token".into(),
            user_type: "msa".into(),
            xuid: String::new(),
            client_id: String::new(),
        };
        s.version_id.clear();
        let cmd = build_command(dir.path(), &s, None, "", "/opt/java", &microsoft).unwrap();
        assert_eq!(cmd.program, "/opt/java");
        assert!(cmd.args.windows(2).any(|w| w[0] == "--username" && w[1] == "Alex"));
        assert!(cmd.args.windows(2).any(|w| w[0] == "--accessToken" && w[1] == "mc-token"));
        assert!(cmd.args.windows(2).any(|w| w[0] == "--userType" && w[1] == "msa"));
        assert!(cmd.args.windows(2).any(|w| w[0] == "--uuid" && w[1] == microsoft.uuid));
    }

    #[test]
    fn bundled_mod_is_a_fabric_jar_and_is_copied_once() {
        assert!(MOD_JAR.len() > 10_000 && MOD_JAR.starts_with(b"PK"));
        let dir = tempfile::tempdir().unwrap();
        let dest = install_mod(dir.path()).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), MOD_JAR);
        // A second call keeps the file and reports success.
        assert_eq!(install_mod(dir.path()).unwrap(), dest);
        assert!(install_mod(&dir.path().join("missing")).unwrap_err().is("mc_no_game"));
    }

    #[test]
    fn settings_are_cleaned() {
        let s = clean_settings(McSettings {
            username: "bad name!".into(),
            memory_mb: 1,
            game_dir: "  /games/mc  ".into(),
            ..Default::default()
        });
        assert_eq!(s.username, "Player");
        assert_eq!(s.memory_mb, 512);
        assert_eq!(s.game_dir, "/games/mc");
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
