//! Gets a version of Minecraft ready and builds its command line. Everything it needs comes from the lists of Mojang,
//! Fabric and Modrinth and stays in a folder of its own, so the official launcher and its mods are left alone.

use crate::error::{Error, Result, err, fail};
use crate::util::lock;
use futures_util::{StreamExt, TryStreamExt};
use serde_json::Value;
use sha1::Digest;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The only version that the mod was made for. Every other one starts without it.
pub const MOD_GAME: &str = "1.21.4";
const MOD_JAR: &[u8] = include_bytes!("../resources/airlink-mod.jar");
const VERSIONS: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const JAVA: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
const ASSETS: &str = "https://resources.download.minecraft.net";
const FABRIC: &str = "https://meta.fabricmc.net/v2/versions/loader";
const FABRIC_API: &str = "https://api.modrinth.com/v2/project/P7dR8mSH/version?loaders=%5B%22fabric%22%5D&game_versions=%5B%221.21.4%22%5D";
/// Far above the largest file of the game
const MOST: u64 = 400 << 20;

/// How far a download is, and the way to stop it.
#[derive(Default)]
pub struct Work {
    pub name: String,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub stop: CancellationToken,
}
/// Who plays
pub struct Player {
    pub name: String,
    pub uuid: String,
    pub token: String,
    pub microsoft: bool,
}
#[derive(Debug)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: PathBuf,
}
struct Get {
    url: String,
    /// Below the folder of the launcher
    path: String,
    sha1: Option<String>,
    size: u64,
    program: bool,
}

/// A path from a list, never one that leads out of the folder
fn inside(path: &str) -> Result<&str> {
    let odd = path.is_empty()
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|p| p.is_empty() || p == "." || p == "..");
    if odd { Err(fail("mc_download", path)) } else { Ok(path) }
}
/// Names of versions become names of folders.
fn plain(id: &str) -> Result<&str> {
    let ok = id.len() <= 80
        && !id.starts_with('.')
        && !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b));
    if ok { Ok(id) } else { Err(fail("mc_download", id)) }
}
fn text<'a>(v: &'a Value, what: &str) -> Result<&'a str> {
    v.as_str().ok_or_else(|| fail("mc_download", what))
}
fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "osx",
        _ => "linux",
    }
}
fn os_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        a => a,
    }
}
/// Rules of a version file. Everything that depends on a feature (demo, window size) is off.
fn allowed(rules: Option<&Value>) -> bool {
    let Some(Value::Array(list)) = rules else { return true };
    let mut allow = false;
    for rule in list {
        let os = &rule["os"];
        let fits = os["name"].as_str().is_none_or(|n| n == os_name())
            && os["arch"].as_str().is_none_or(|a| a == os_arch())
            // Only for systems that nobody has any more
            && os["version"].is_null()
            && !rule["features"].as_object().is_some_and(|f| f.values().any(|v| v == &Value::Bool(true)));
        if fits {
            allow = rule["action"] == "allow";
        }
    }
    allow
}
/// `group:artifact:version[:classifier][@ext]` as a path below `libraries/`.
fn maven_path(name: &str) -> Option<String> {
    let (coords, ext) = name.split_once('@').unwrap_or((name, "jar"));
    let parts: Vec<&str> = coords.split(':').collect();
    let plain =
        |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b));
    if !(3..=4).contains(&parts.len()) || !parts.iter().all(plain) || !plain(&ext) {
        return None;
    }
    let (group, artifact, version) = (parts[0].replace('.', "/"), parts[1], parts[2]);
    let classifier = parts.get(3).map_or(String::new(), |c| format!("-{c}"));
    Some(format!("{group}/{artifact}/{version}/{artifact}-{version}{classifier}.{ext}"))
}
/// The same library in another version has the same key. Two versions of one may not be loaded together.
fn library_key(name: &str) -> String {
    let mut parts: Vec<&str> = name.split(':').collect();
    if parts.len() > 2 {
        parts.remove(2);
    }
    parts.join(":")
}
fn fill(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some((before, tail)) = rest.split_once("${") {
        out.push_str(before);
        let Some((key, after)) = tail.split_once('}') else {
            return out + "${" + tail;
        };
        match vars.get(key) {
            Some(v) => out.push_str(v),
            None => out.push_str(&format!("${{{key}}}")),
        }
        rest = after;
    }
    out + rest
}
fn arguments(list: &Value, vars: &HashMap<&str, String>) -> Vec<String> {
    let mut out = vec![];
    for item in list.as_array().into_iter().flatten() {
        let value = if item.is_object() {
            if !allowed(item.get("rules")) {
                continue;
            }
            &item["value"]
        } else {
            item
        };
        match value {
            Value::Array(l) => out.extend(l.iter().filter_map(Value::as_str).map(|s| fill(s, vars))),
            v => out.extend(v.as_str().map(|s| fill(s, vars))),
        }
    }
    out
}

pub struct Launcher {
    root: PathBuf,
    http: reqwest::Client,
}
impl Launcher {
    pub fn new(root: PathBuf) -> Result<Self> {
        let http = crate::panel::web()?.https_only(true).read_timeout(Duration::from_secs(30)).build()?;
        Ok(Self { root, http })
    }
    async fn download(&self, url: &str, size: u64) -> Result<Vec<u8>> {
        let net = |e: reqwest::Error| fail("mc_download", Error::from(e).detail);
        let mut r = self.http.get(url).send().await.map_err(net)?.error_for_status().map_err(net)?;
        let most = if size > 0 { size } else { MOST };
        let mut all = Vec::new();
        while let Some(b) = r.chunk().await.map_err(net)? {
            if (all.len() + b.len()) as u64 > most {
                return Err(fail("mc_download", "size"));
            }
            all.extend_from_slice(&b);
        }
        Ok(all)
    }
    async fn json(&self, url: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&self.download(url, 0).await?)?)
    }
    /// A list that changes. Without a network the last one is good enough.
    async fn list(&self, url: &str, name: &str) -> Result<Value> {
        let file = self.root.join("lists").join(name);
        match self.json(url).await {
            Ok(v) => {
                write(&file, &serde_json::to_vec(&v)?, false)?;
                Ok(v)
            }
            Err(e) => std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(e),
        }
    }
    async fn one(&self, g: &Get, work: &Work) -> Result<()> {
        let to = self.root.join(&g.path);
        let same = |b: &[u8]| {
            g.sha1.as_deref().is_none_or(|s| s.eq_ignore_ascii_case(&hex::encode(sha1::Sha1::digest(b))))
        };
        // What the official launcher has already is not loaded again.
        let official = game_dir().map(|d| d.join(&g.path)).filter(|_| g.sha1.is_some());
        if let Some(b) = official.and_then(|p| std::fs::read(p).ok()).filter(|b| same(b)) {
            work.done.fetch_add(g.size, Relaxed);
            return write(&to, &b, g.program);
        }
        let mut last = err("mc_download");
        for wait in [0, 1, 3] {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            match self.download(&g.url, g.size).await {
                Ok(b) if same(&b) => {
                    work.done.fetch_add(g.size, Relaxed);
                    return write(&to, &b, g.program);
                }
                Ok(_) => last = fail("mc_download", format!("sha1 {}", g.url)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
    async fn all(&self, list: Vec<Get>, work: &Work) -> Result<()> {
        let mut seen = HashSet::new();
        let mut open = vec![];
        for g in list {
            inside(&g.path)?;
            let there = std::fs::metadata(self.root.join(&g.path))
                .is_ok_and(|m| if g.size > 0 { m.len() == g.size } else { m.is_file() });
            if !there && seen.insert(g.path.clone()) {
                work.total.fetch_add(g.size, Relaxed);
                open.push(g);
            }
        }
        futures_util::stream::iter(&open)
            .map(|g| self.one(g, work))
            .buffer_unordered(16)
            .try_collect::<Vec<()>>()
            .await?;
        Ok(())
    }
    fn read(&self, path: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&std::fs::read(self.root.join(path))?)?)
    }

    /// The version to start for a server: its own one, or the newest if it does not say or is a proxy.
    async fn version(&self, server: &str, work: &Work) -> Result<Value> {
        let all = self.list(VERSIONS, "versions.json").await?;
        let list = all["versions"].as_array().ok_or_else(|| fail("mc_download", "versions"))?;
        let own = server
            .split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|p| p.contains('.'))
            .and_then(|v| list.iter().find(|x| x["id"] == v && x["type"] == "release"));
        let v = own.or_else(|| list.iter().find(|x| x["id"] == all["latest"]["release"]));
        let v = v.ok_or_else(|| fail("mc_download", "versions"))?;
        let id = plain(text(&v["id"], "version")?)?;
        let path = format!("lists/{id}-{}.json", plain(text(&v["sha1"], "version")?)?);
        let sha1 = v["sha1"].as_str().map(str::to_owned);
        let url = text(&v["url"], "version")?.to_owned();
        self.all(vec![Get { url, path: path.clone(), sha1, size: 0, program: false }], work).await?;
        self.read(&path)
    }
    /// The Java that Mojang made this version for. Where they have none, the one of the system has to do.
    async fn java(&self, base: &Value) -> Result<(PathBuf, Vec<Get>)> {
        let kind = plain(base["javaVersion"]["component"].as_str().unwrap_or("jre-legacy"))?;
        let all = self.list(JAVA, "java.json").await?;
        let systems: &[&str] = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "aarch64") => &["windows-arm64", "windows-x64"],
            ("windows", _) => &["windows-x64"],
            ("macos", "aarch64") => &["mac-os-arm64", "mac-os"],
            ("macos", _) => &["mac-os"],
            ("linux", "x86_64") => &["linux"],
            _ => &[],
        };
        let Some((system, java)) =
            systems.iter().map(|s| (*s, &all[*s][kind][0])).find(|(_, v)| v["manifest"]["url"].is_string())
        else {
            return Ok(("java".into(), vec![]));
        };
        let sha1 = plain(text(&java["manifest"]["sha1"], "java")?)?;
        let list = self.list(text(&java["manifest"]["url"], "java")?, &format!("java-{sha1}.json")).await?;
        let dir = format!("java/{system}-{kind}");
        let mut files = vec![];
        for (path, f) in list["files"].as_object().into_iter().flatten() {
            let path = format!("{dir}/{}", inside(path)?);
            let raw = &f["downloads"]["raw"];
            if f["type"] == "file" {
                files.push(Get {
                    url: text(&raw["url"], "java")?.into(),
                    path: path.clone(),
                    sha1: raw["sha1"].as_str().map(str::to_owned),
                    size: raw["size"].as_u64().unwrap_or(0),
                    program: f["executable"] == true,
                });
            }
            #[cfg(unix)]
            if f["type"] == "link" {
                let to = self.root.join(path);
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p)?;
                }
                if to.symlink_metadata().is_err() {
                    std::os::unix::fs::symlink(text(&f["target"], "java")?, to)?;
                }
            }
        }
        let program = match std::env::consts::OS {
            "windows" => "bin/java.exe",
            "macos" => "jre.bundle/Contents/Home/bin/java",
            _ => "bin/java",
        };
        Ok((self.root.join(dir).join(program), files))
    }
    /// The loader and its library of functions, for the version that has the mod
    async fn fabric(&self) -> Result<(Value, Vec<PathBuf>, Get)> {
        let loaders = self.list(&format!("{FABRIC}/{MOD_GAME}"), "fabric.json").await?;
        let all = loaders.as_array().into_iter().flatten();
        let loader = all
            .map(|x| &x["loader"])
            .find(|l| l["stable"] == true)
            .ok_or_else(|| fail("mc_download", "fabric"))?;
        let loader = plain(text(&loader["version"], "fabric")?)?;
        let name = format!("fabric-{loader}-{MOD_GAME}.json");
        let profile = self.list(&format!("{FABRIC}/{MOD_GAME}/{loader}/profile/json"), &name).await?;
        let api = self.list(FABRIC_API, "fabric-api.json").await?;
        let file = &api[0]["files"][0];
        let path = format!("mods/fabric-api-{}.jar", plain(text(&file["hashes"]["sha1"], "fabric-api")?)?);
        let own = self.root.join("mods/airlink-mod.jar");
        if std::fs::read(&own).ok().is_none_or(|b| b != MOD_JAR) {
            write(&own, MOD_JAR, false)?;
        }
        let mods = vec![own, self.root.join(&path)];
        let get = Get {
            url: text(&file["url"], "fabric-api")?.into(),
            path,
            sha1: file["hashes"]["sha1"].as_str().map(str::to_owned),
            size: file["size"].as_u64().unwrap_or(0),
            program: false,
        };
        Ok((profile, mods, get))
    }

    /// Loads what is missing for the version of the server. Returns the command line and the version.
    pub async fn prepare(
        &self,
        server: &str,
        address: &str,
        memory: u32,
        player: &Player,
        bridge: &Path,
        work: &Work,
    ) -> Result<(Command, String)> {
        let base = self.version(server, work).await?;
        let id = plain(text(&base["id"], "version")?)?.to_owned();
        let (java, mut files) = self.java(&base).await?;
        let (profile, mods) = if id == MOD_GAME {
            let (p, mods, get) = self.fabric().await?;
            files.push(get);
            (p, mods)
        } else {
            (Value::Null, vec![])
        };

        // ── Libraries. The ones of Fabric win over the same ones of the game.
        let mut classpath: Vec<PathBuf> = vec![];
        let mut natives: Vec<PathBuf> = vec![];
        let mut seen = HashSet::new();
        let libraries = |v: &Value| v["libraries"].as_array().cloned().unwrap_or_default();
        for lib in libraries(&profile).iter().chain(&libraries(&base)) {
            if !allowed(lib.get("rules")) {
                continue;
            }
            let name = text(&lib["name"], "library")?;
            let get = |path: String, url: String, v: &Value| Get {
                url,
                path: format!("libraries/{path}"),
                sha1: v["sha1"].as_str().map(str::to_owned),
                size: v["size"].as_u64().unwrap_or(0),
                program: false,
            };
            let native = lib["natives"][os_name()].as_str().map(|c| c.replace("${arch}", "64"));
            if let Some(c) = native {
                let v = &lib["downloads"]["classifiers"][&c];
                if let (Some(path), Some(url)) = (v["path"].as_str(), v["url"].as_str()) {
                    let g = get(path.into(), url.into(), v);
                    natives.push(self.root.join(&g.path));
                    files.push(g);
                }
            }
            let artifact = &lib["downloads"]["artifact"];
            let g = match (artifact["path"].as_str(), artifact["url"].as_str(), lib["url"].as_str()) {
                (Some(path), Some(url), _) => get(path.into(), url.into(), artifact),
                (_, _, Some(repo)) => {
                    let path = maven_path(name).ok_or_else(|| fail("mc_download", name))?;
                    let url = format!("{}/{path}", repo.trim_end_matches('/'));
                    get(path, url, lib)
                }
                _ => continue,
            };
            if seen.insert(library_key(name)) {
                classpath.push(self.root.join(&g.path));
                files.push(g);
            }
        }
        let client = &base["downloads"]["client"];
        let jar = format!("versions/{id}/{id}.jar");
        classpath.push(self.root.join(&jar));
        files.push(Get {
            url: text(&client["url"], "client")?.into(),
            path: jar,
            sha1: client["sha1"].as_str().map(str::to_owned),
            size: client["size"].as_u64().unwrap_or(0),
            program: false,
        });

        // ── Sounds, languages and so on
        let index = plain(text(&base["assetIndex"]["id"], "assets")?)?.to_owned();
        let path = format!("assets/indexes/{index}.json");
        let get = Get {
            url: text(&base["assetIndex"]["url"], "assets")?.into(),
            path: path.clone(),
            sha1: base["assetIndex"]["sha1"].as_str().map(str::to_owned),
            size: base["assetIndex"]["size"].as_u64().unwrap_or(0),
            program: false,
        };
        self.all(vec![get], work).await?;
        for x in self.read(&path)?["objects"].as_object().into_iter().flatten().map(|(_, v)| v) {
            let hash = plain(text(&x["hash"], "assets")?)?;
            let short = hash.get(..2).ok_or_else(|| fail("mc_download", "assets"))?;
            files.push(Get {
                url: format!("{ASSETS}/{short}/{hash}"),
                path: format!("assets/objects/{short}/{hash}"),
                sha1: Some(hash.into()),
                size: x["size"].as_u64().unwrap_or(0),
                program: false,
            });
        }
        // Old versions need this file: without it a message in the chat can run code (Log4Shell).
        let logging = &base["logging"]["client"];
        let mut log = None;
        if let Some(name) = logging["file"]["id"].as_str() {
            let path = format!("assets/log_configs/{}", plain(name)?);
            log = Some(self.root.join(&path));
            files.push(Get {
                url: text(&logging["file"]["url"], "logging")?.into(),
                path,
                sha1: logging["file"]["sha1"].as_str().map(str::to_owned),
                size: logging["file"]["size"].as_u64().unwrap_or(0),
                program: false,
            });
        }
        self.all(files, work).await?;

        let native_dir = self.root.join(format!("versions/{id}/natives"));
        std::fs::create_dir_all(&native_dir)?;
        for n in natives {
            unpack(&n, &native_dir)?;
        }
        let game = self.root.join("game");
        if !game.exists() {
            std::fs::create_dir_all(&game)?;
            // Keys and volume as the person has them already
            if let Some(o) = game_dir().map(|d| d.join("options.txt")).filter(|o| o.is_file()) {
                let _ = std::fs::copy(o, game.join("options.txt"));
            }
        }

        // ── Command line
        let show = |p: &Path| p.to_string_lossy().into_owned();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let paths = |l: &[PathBuf]| l.iter().map(|p| show(p)).collect::<Vec<_>>().join(sep);
        let vars: HashMap<&str, String> = [
            ("auth_player_name", player.name.clone()),
            ("auth_uuid", player.uuid.clone()),
            ("auth_access_token", player.token.clone()),
            ("auth_session", player.token.clone()),
            ("user_type", if player.microsoft { "msa" } else { "legacy" }.into()),
            ("user_properties", "{}".into()),
            ("clientid", String::new()),
            ("auth_xuid", String::new()),
            ("version_name", id.clone()),
            ("version_type", "Airlink".into()),
            ("game_directory", show(&game)),
            ("assets_root", show(&self.root.join("assets"))),
            ("game_assets", show(&self.root.join("assets"))),
            ("assets_index_name", index),
            ("launcher_name", "AirlinkDesktop".into()),
            ("launcher_version", env!("CARGO_PKG_VERSION").into()),
            ("natives_directory", show(&native_dir)),
            ("library_directory", show(&self.root.join("libraries"))),
            ("classpath", paths(&classpath)),
            ("classpath_separator", sep.into()),
        ]
        .into();
        let mut args = vec![format!("-Xmx{memory}m")];
        if let (Some(file), Some(arg)) = (log, logging["argument"].as_str()) {
            args.push(fill(arg, &HashMap::from([("path", show(&file))])));
        }
        if !mods.is_empty() {
            args.push(format!("-Dfabric.addMods={}", paths(&mods)));
            args.push(format!("-Dairlink.bridge={}", show(bridge)));
        }
        if base["arguments"]["jvm"].is_array() {
            args.extend(arguments(&base["arguments"]["jvm"], &vars));
        } else {
            args.push(format!("-Djava.library.path={}", show(&native_dir)));
            args.extend(["-cp".into(), paths(&classpath)]);
        }
        args.extend(arguments(&profile["arguments"]["jvm"], &vars));
        args.push(text(profile.get("mainClass").unwrap_or(&base["mainClass"]), "mainClass")?.into());
        args.extend(arguments(&base["arguments"]["game"], &vars));
        args.extend(
            base["minecraftArguments"]
                .as_str()
                .into_iter()
                .flat_map(str::split_whitespace)
                .map(|a| fill(a, &vars)),
        );
        args.extend(arguments(&profile["arguments"]["game"], &vars));
        if base["arguments"]["game"].to_string().contains("--quickPlayMultiplayer") {
            args.extend(["--quickPlayMultiplayer".into(), address.into()]);
        } else if let Some((host, port)) = address.rsplit_once(':') {
            args.extend(["--server".into(), host.into(), "--port".into(), port.into()]);
        }
        Ok((Command { program: java, args, dir: game }, id))
    }
}
fn write(to: &Path, bytes: &[u8], program: bool) -> Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    // A file with its real name is always complete.
    let part = to.with_extension(format!("part-{}", crate::util::id()));
    std::fs::write(&part, bytes)?;
    #[cfg(unix)]
    if program {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = program;
    Ok(std::fs::rename(&part, to)?)
}
fn unpack(jar: &Path, to: &Path) -> Result<()> {
    let odd = |e: zip::result::ZipError| fail("mc_download", e);
    let mut z = zip::ZipArchive::new(std::fs::File::open(jar)?).map_err(odd)?;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(odd)?;
        let Some(name) = f.enclosed_name() else { continue };
        if f.is_dir() || name.starts_with("META-INF") {
            continue;
        }
        let to = to.join(name);
        if std::fs::metadata(&to).is_ok_and(|m| m.len() == f.size()) {
            continue;
        }
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::io::copy(&mut f, &mut std::fs::File::create(&to)?)?;
    }
    Ok(())
}
/// The folder of the official launcher
pub fn game_dir() -> Option<PathBuf> {
    match std::env::consts::OS {
        "windows" => dirs::data_dir().map(|d| d.join(".minecraft")),
        "macos" => dirs::data_dir().map(|d| d.join("minecraft")),
        _ => dirs::home_dir().map(|h| h.join(".minecraft")),
    }
}
/// Earlier versions put the mod to the ones of the official launcher, where it stopped every other version of the game.
pub fn remove_old_mod() {
    let Some(old) = game_dir().map(|d| d.join("mods/airlink-mod-1.0.0.jar")) else { return };
    if std::fs::read(&old).is_ok_and(|b| b == MOD_JAR) {
        let _ = std::fs::remove_file(old);
    }
}
/// The end of the log, for the message after a crash
pub fn last_words(log: &Path) -> String {
    let all = String::from_utf8_lossy(&std::fs::read(log).unwrap_or_default()).into_owned();
    let lines: Vec<&str> = all.lines().filter(|l| !l.trim().is_empty()).collect();
    let bad = lines.iter().rfind(|l| l.contains("Exception") || l.contains("Error")).or(lines.last());
    bad.map(|l| l.trim().chars().take(300).collect()).unwrap_or_default()
}
/// One download at a time
pub struct Busy<'a>(pub &'a Mutex<Option<std::sync::Arc<Work>>>);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(self.0).take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_and_paths() {
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.3:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
        );
        for bad in ["a:b", "a:../b:1", "a:b:1@../x"] {
            assert!(maven_path(bad).is_none(), "{bad}");
        }
        for bad in ["", "../a", "a//b", "/a", "C:/a", "a\\b"] {
            assert!(inside(bad).is_err(), "{bad}");
        }
        assert_eq!(library_key("org.ow2.asm:asm:9.6"), library_key("org.ow2.asm:asm:9.8"));
        assert_ne!(library_key("org.lwjgl:lwjgl:3:natives-linux"), library_key("org.lwjgl:lwjgl:3"));
    }
    #[test]
    fn rules_and_arguments() {
        let vars = HashMap::from([("name", "Noah".to_owned())]);
        let list = json!([
            "--username", "${name}", "${unknown}",
            { "rules": [{ "action": "allow", "features": { "is_demo_user": true } }], "value": "--demo" },
            { "rules": [{ "action": "allow", "os": { "name": os_name() } }], "value": ["-a", "-b"] },
            { "rules": [{ "action": "allow" }, { "action": "disallow", "os": { "name": os_name() } }], "value": "-c" }
        ]);
        assert_eq!(arguments(&list, &vars), ["--username", "Noah", "${unknown}", "-a", "-b"]);
    }
    /// Loads and starts the real game. Needs a network, a screen and a few hundred megabytes:
    /// `MC_VERSION=1.21.4 MC_ROOT=/tmp/mc cargo test -p airlink-desktop-core real_game -- --ignored`
    #[tokio::test]
    #[ignore = "loads the real game"]
    async fn real_game() {
        let root = PathBuf::from(std::env::var("MC_ROOT").unwrap());
        let l = Launcher::new(root.clone()).unwrap();
        let player = Player {
            name: "Player".into(),
            uuid: "00000000-0000-3000-8000-000000000000".into(),
            token: "0".into(),
            microsoft: false,
        };
        let server = std::env::var("MC_VERSION").unwrap();
        let address = std::env::var("MC_ADDRESS").unwrap_or_else(|_| "127.0.0.1:25565".into());
        let work = Work::default();
        let (c, id) =
            l.prepare(&server, &address, 2048, &player, &root.join("bridge.json"), &work).await.unwrap();
        println!("{id} {} of {}", work.done.load(Relaxed), work.total.load(Relaxed));
        std::process::Command::new(c.program).args(c.args).current_dir(c.dir).status().unwrap();
    }
}
