//! The built-in Minecraft launcher: it installs the game, Fabric and Java itself and starts the game with the
//! mod. For now the game always plays with the offline player name from the settings.

use super::{
    McProfile, allowed, build_command, game_dir, load_settings, maven_path, offline_auth, os_arch, os_name,
    valid_version_id,
};
use crate::app::App;
use crate::error::{Result, err, fail};
use crate::util::lock;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// The game version that the app's Fabric mod is built for.
pub const SUPPORTED_GAME: &str = "1.21.4";
const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const FABRIC: &str = "https://meta.fabricmc.net/v2";
const RESOURCES: &str = "https://resources.download.minecraft.net";
const ADOPTIUM: &str = "https://api.adoptium.net/v3/binary/latest";

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McProgress {
    pub stage: String,
    pub detail: String,
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub released: String,
}

struct Job {
    url: String,
    path: PathBuf,
    sha1: Option<String>,
}

fn progress(app: &App, p: Option<McProgress>) {
    *lock(&app.mc_progress) = p;
}

fn step(app: &App, stage: &str, detail: &str, done: u64, total: u64) {
    progress(app, Some(McProgress { stage: stage.into(), detail: detail.into(), done, total }));
}

pub fn web() -> Result<reqwest::Client> {
    Ok(crate::panel::web()?
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()?)
}

async fn fetch_json(http: &reqwest::Client, url: &str) -> Result<Value> {
    let r = http
        .get(url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| fail("mc_download", format!("{url}: {e}")))?;
    if !r.status().is_success() {
        return Err(fail("mc_download", format!("{url}: HTTP {}", r.status())));
    }
    r.json::<Value>().await.map_err(|e| fail("mc_download", format!("{url}: {e}")))
}

fn safe_rel(path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    let p = Path::new(path);
    if p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(p.to_path_buf())
}

fn file_sha1(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Downloads one file unless it is already there with the right content.
async fn download(http: &reqwest::Client, url: &str, path: &Path, sha1: Option<&str>) -> Result<()> {
    if path.is_file() {
        let good = match sha1 {
            Some(want) => file_sha1(path).is_ok_and(|got| got.eq_ignore_ascii_case(want)),
            None => std::fs::metadata(path).is_ok_and(|m| m.len() > 0),
        };
        if good {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut r = http
        .get(url)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| fail("mc_download", format!("{url}: {e}")))?;
    if !r.status().is_success() {
        return Err(fail("mc_download", format!("{url}: HTTP {}", r.status())));
    }
    let tmp = PathBuf::from(format!("{}.part", path.display()));
    let mut file = tokio::fs::File::create(&tmp).await?;
    let mut hasher = Sha1::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| fail("mc_download", format!("{url}: {e}")))? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    if let Some(want) = sha1 {
        let got = hex::encode(hasher.finalize());
        if !got.eq_ignore_ascii_case(want) {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(fail("mc_download", format!("Checksum mismatch for {url}")));
        }
    }
    tokio::fs::rename(&tmp, path).await?;
    Ok(())
}

async fn run_jobs(app: &App, http: &reqwest::Client, stage: &str, jobs: Vec<Job>) -> Result<()> {
    let total = jobs.len() as u64;
    step(app, stage, "", 0, total);
    let mut done = 0u64;
    let mut stream = futures_util::stream::iter(jobs)
        .map(|j| {
            let http = http.clone();
            async move { download(&http, &j.url, &j.path, j.sha1.as_deref()).await }
        })
        .buffer_unordered(16);
    while let Some(r) = stream.next().await {
        r?;
        done += 1;
        step(app, stage, "", done, total);
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = PathBuf::from(format!("{}.part", path.display()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The Minecraft versions that can be installed, newest first.
pub async fn versions() -> Result<Value> {
    let http = web()?;
    let manifest = fetch_json(&http, MANIFEST).await?;
    let mut list = vec![];
    for v in manifest["versions"].as_array().into_iter().flatten() {
        let Some(id) = v["id"].as_str().filter(|id| valid_version_id(id)) else { continue };
        let kind = v["type"].as_str().unwrap_or("release");
        if kind != "release" {
            continue;
        }
        list.push(McVersion {
            id: id.to_owned(),
            kind: kind.to_owned(),
            released: v["releaseTime"].as_str().unwrap_or("").to_owned(),
        });
    }
    if let Some(pos) = list.iter().position(|v| v.id == SUPPORTED_GAME) {
        let supported = list.remove(pos);
        list.insert(0, supported);
    }
    Ok(json!({ "versions": list, "supported": SUPPORTED_GAME }))
}

async fn version_url(http: &reqwest::Client, version: &str) -> Result<String> {
    let manifest = fetch_json(http, MANIFEST).await?;
    let found = manifest["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| v["id"].as_str() == Some(version))
        .ok_or_else(|| fail("mc_download", format!("Minecraft {version} is not in the version list.")))?;
    found["url"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| fail("mc_download", "The version list has no address for this version."))
}

async fn latest_loader(http: &reqwest::Client, version: &str) -> Result<String> {
    let list = fetch_json(http, &format!("{FABRIC}/versions/loader/{version}")).await?;
    let entries =
        list.as_array().ok_or_else(|| fail("mc_download", "Fabric sent an unexpected loader list."))?;
    let pick = entries
        .iter()
        .find(|e| e["loader"]["stable"].as_bool() == Some(true))
        .or_else(|| entries.first())
        .and_then(|e| e["loader"]["version"].as_str())
        .filter(|v| valid_version_id(v))
        .ok_or_else(|| fail("mc_download", format!("Fabric has no loader for Minecraft {version}.")))?;
    Ok(pick.to_owned())
}

fn copy_zip_into_dir(src: &Path, dest: &Path) -> Result<()> {
    use std::io::Read;
    let f = std::fs::File::open(src)?;
    let mut zip = zip::ZipArchive::new(f)
        .map_err(|e| fail("mc_download", format!("Bad zip {}: {e}", src.display())))?;
    std::fs::create_dir_all(dest)?;
    for i in 0..zip.len() {
        let mut file =
            zip.by_index(i).map_err(|e| fail("mc_download", format!("Bad zip {}: {e}", src.display())))?;
        if file.is_dir() {
            continue;
        }
        let Some(rel) = file.enclosed_name() else { continue };
        if rel.components().next().is_some_and(|c| c.as_os_str() == "META-INF") {
            continue;
        }
        let out = dest.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut data = vec![];
        file.read_to_end(&mut data).map_err(|e| fail("mc_download", e))?;
        std::fs::write(&out, data)?;
    }
    Ok(())
}

/// Installs one Minecraft version with Fabric, all libraries, assets and a Java runtime into the launcher folder.
pub async fn install(app: &App, version: &str) -> Result<McProfile> {
    if !valid_version_id(version) {
        return Err(err("invalid_action"));
    }
    let http = web()?;
    let settings = load_settings(app);
    let root = game_dir(app, &settings).ok_or_else(|| err("mc_no_game"))?;
    std::fs::create_dir_all(&root)?;
    let libs_dir = root.join("libraries");
    let versions_dir = root.join("versions");
    let assets_dir = root.join("assets");
    let base_natives = versions_dir.join(version).join("natives");
    for d in [&libs_dir, &versions_dir, &assets_dir, &base_natives] {
        std::fs::create_dir_all(d)?;
    }

    step(app, "version", version, 0, 1);
    let url = version_url(&http, version).await?;
    let base = fetch_json(&http, &url).await?;
    if base["id"].as_str() != Some(version) {
        return Err(fail("mc_download", "The version file does not match the chosen version."));
    }
    write_json(&versions_dir.join(version).join(format!("{version}.json")), &base)?;

    let client = &base["downloads"]["client"];
    let client_url =
        client["url"].as_str().ok_or_else(|| fail("mc_download", "The version has no client download."))?;
    let client_jar = versions_dir.join(version).join(format!("{version}.jar"));

    let mut jobs: Vec<Job> = vec![Job {
        url: client_url.to_owned(),
        path: client_jar,
        sha1: client["sha1"].as_str().map(str::to_owned),
    }];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut native_jars: Vec<PathBuf> = vec![];
    for lib in base["libraries"].as_array().into_iter().flatten() {
        if !allowed(lib.get("rules")) {
            continue;
        }
        if let Some(art) = lib["downloads"]["artifact"].as_object() {
            let (Some(path), Some(url)) =
                (art.get("path").and_then(Value::as_str), art.get("url").and_then(Value::as_str))
            else {
                continue;
            };
            let Some(rel) = safe_rel(path) else { continue };
            let full = libs_dir.join(&rel);
            if seen.insert(full.clone()) {
                jobs.push(Job {
                    url: url.to_owned(),
                    path: full,
                    sha1: art.get("sha1").and_then(Value::as_str).map(str::to_owned),
                });
            }
        }
        // Old versions carry their native files in classifiers instead of the normal library list.
        if let Some(classifier) = lib["natives"][os_name()].as_str() {
            let arch = if os_arch().contains("64") { "64" } else { "32" };
            let key = classifier.replace("${arch}", arch);
            if let Some(nat) = lib["downloads"]["classifiers"][&key].as_object() {
                let (Some(path), Some(url)) =
                    (nat.get("path").and_then(Value::as_str), nat.get("url").and_then(Value::as_str))
                else {
                    continue;
                };
                let Some(rel) = safe_rel(path) else { continue };
                let full = libs_dir.join(&rel);
                if seen.insert(full.clone()) {
                    jobs.push(Job {
                        url: url.to_owned(),
                        path: full.clone(),
                        sha1: nat.get("sha1").and_then(Value::as_str).map(str::to_owned),
                    });
                }
                if !native_jars.contains(&full) {
                    native_jars.push(full);
                }
            }
        }
    }
    run_jobs(app, &http, "libraries", jobs).await?;
    for jar in native_jars {
        copy_zip_into_dir(&jar, &base_natives)?;
    }

    // Assets: the index and then every object in it, in parallel.
    let index = &base["assetIndex"];
    let index_id = index["id"]
        .as_str()
        .filter(|id| valid_version_id(id))
        .or_else(|| base["assets"].as_str().filter(|id| valid_version_id(id)))
        .unwrap_or("legacy");
    let index_url =
        index["url"].as_str().ok_or_else(|| fail("mc_download", "The version has no asset index."))?;
    let index_path = assets_dir.join("indexes").join(format!("{index_id}.json"));
    let index_sha = index["sha1"].as_str();
    download(&http, index_url, &index_path, index_sha).await?;
    let objects: Value = serde_json::from_str(&std::fs::read_to_string(&index_path)?)?;
    let mut jobs = vec![];
    let mut seen_assets = HashSet::new();
    for obj in objects["objects"].as_object().into_iter().flat_map(|o| o.values()) {
        let Some(hash) =
            obj["hash"].as_str().filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        if !seen_assets.insert(hash.to_owned()) {
            continue;
        }
        let path = assets_dir.join("objects").join(&hash[..2]).join(hash);
        jobs.push(Job {
            url: format!("{RESOURCES}/{}/{}", &hash[..2], hash),
            path,
            sha1: Some(hash.to_owned()),
        });
    }
    run_jobs(app, &http, "assets", jobs).await?;

    // Fabric loader for this game version.
    step(app, "fabric", version, 0, 1);
    let loader = latest_loader(&http, version).await?;
    let profile_url = format!("{FABRIC}/versions/loader/{version}/{loader}/profile/json");
    let fabric = fetch_json(&http, &profile_url).await?;
    let profile_id = format!("fabric-loader-{loader}-{version}");
    if !valid_version_id(&profile_id) || fabric["inheritsFrom"].as_str() != Some(version) {
        return Err(fail("mc_download", "Fabric sent an unexpected profile."));
    }
    write_json(&versions_dir.join(&profile_id).join(format!("{profile_id}.json")), &fabric)?;
    let mut jobs = vec![];
    let mut seen = HashSet::new();
    for lib in fabric["libraries"].as_array().into_iter().flatten() {
        if !allowed(lib.get("rules")) {
            continue;
        }
        let Some(name) = lib["name"].as_str() else { continue };
        let Some(rel) = maven_path(name).and_then(|p| safe_rel(&p)) else { continue };
        let base = lib["url"].as_str().unwrap_or("https://maven.fabricmc.net/");
        let url = format!("{}/{}", base.trim_end_matches('/'), rel.to_string_lossy().replace('\\', "/"));
        let path = libs_dir.join(&rel);
        if !seen.insert(path.clone()) {
            continue;
        }
        jobs.push(Job { url, path, sha1: lib["sha1"].as_str().map(str::to_owned) });
    }
    run_jobs(app, &http, "fabric", jobs).await?;

    // Java runtime for this version. A Java program from the settings wins.
    step(app, "java", version, 0, 1);
    let major = base["javaVersion"]["majorVersion"].as_u64().unwrap_or(21) as u16;
    ensure_java(app, &http, &root, major, &settings.java).await?;

    progress(app, None);
    Ok(McProfile { id: profile_id, game_version: version.to_owned(), loader })
}

fn java_exe(dir: &Path) -> PathBuf {
    dir.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// The Java that the launcher downloaded for a major version, if it is complete.
pub fn managed_java(root: &Path, major: u16) -> Option<PathBuf> {
    let base = root.join("runtime").join(format!("java-{major}"));
    for dir in [base.clone()].into_iter().chain(
        std::fs::read_dir(&base)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path()),
    ) {
        let exe = java_exe(&dir);
        if exe.is_file() {
            return Some(exe);
        }
    }
    None
}

fn system_java() -> Option<String> {
    if let Ok(home) = std::env::var("JAVA_HOME")
        && !home.is_empty()
    {
        let exe = java_exe(Path::new(&home));
        if exe.is_file() {
            return Some(exe.to_string_lossy().into_owned());
        }
    }
    let name = if cfg!(windows) { "java.exe" } else { "java" };
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        let exe = dir.join(name);
        if exe.is_file() {
            return Some(exe.to_string_lossy().into_owned());
        }
    }
    None
}

/// Returns the Java program to use. Downloads a Java runtime into the launcher folder when needed.
pub async fn ensure_java(
    app: &App,
    http: &reqwest::Client,
    root: &Path,
    major: u16,
    configured: &str,
) -> Result<String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        return Ok(configured.to_owned());
    }
    if let Some(exe) = managed_java(root, major) {
        return Ok(exe.to_string_lossy().into_owned());
    }
    match download_java(app, http, root, major).await {
        Ok(exe) => Ok(exe.to_string_lossy().into_owned()),
        Err(e) => {
            if let Some(sys) = system_java() {
                eprintln!(
                    "The launcher Java could not be downloaded ({e}); using the Java on this computer."
                );
                Ok(sys)
            } else {
                Err(e)
            }
        }
    }
}

async fn download_java(app: &App, http: &reqwest::Client, root: &Path, major: u16) -> Result<PathBuf> {
    let runtime = root.join("runtime");
    std::fs::create_dir_all(&runtime)?;
    let target = runtime.join(format!("java-{major}"));
    let os = match os_name() {
        "osx" => "mac",
        other => other,
    };
    let arch = match os_arch() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        other => other,
    };
    let url = format!("{ADOPTIUM}/{major}/ga/{os}/{arch}/jre/hotspot/normal/eclipse");
    let (archive, tmp, is_zip) = if cfg!(windows) {
        (runtime.join(format!("java-{major}.zip")), runtime.join(format!("tmp-java-{major}")), true)
    } else {
        (runtime.join(format!("java-{major}.tar.gz")), runtime.join(format!("tmp-java-{major}")), false)
    };
    step(app, "java", &format!("Java {major}"), 0, 1);
    download(http, &url, &archive, None).await?;
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir_all(&tmp)?;
    if is_zip {
        let f = std::fs::File::open(&archive)?;
        let mut zip =
            zip::ZipArchive::new(f).map_err(|e| fail("mc_download", format!("Bad Java archive: {e}")))?;
        zip.extract(&tmp).map_err(|e| fail("mc_download", format!("Bad Java archive: {e}")))?;
    } else {
        let f = std::fs::File::open(&archive)?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(f));
        tar.unpack(&tmp).map_err(|e| fail("mc_download", format!("Bad Java archive: {e}")))?;
    }
    let inner = std::fs::read_dir(&tmp)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| java_exe(p).is_file())
        .or_else(|| java_exe(&tmp).is_file().then(|| tmp.clone()))
        .ok_or_else(|| fail("mc_download", "The Java archive has no java program."))?;
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    std::fs::rename(&inner, &target)?;
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_file(&archive);
    managed_java(root, major).ok_or_else(|| fail("mc_download", "Java was unpacked but could not be found."))
}

pub fn profile_java_major(root: &Path, profile_id: &str) -> u16 {
    let profile_path = root.join("versions").join(profile_id).join(format!("{profile_id}.json"));
    let Ok(text) = std::fs::read_to_string(profile_path) else { return 21 };
    let Ok(profile) = serde_json::from_str::<Value>(&text) else { return 21 };
    let base = profile["inheritsFrom"].as_str().unwrap_or(profile_id);
    let base_path = root.join("versions").join(base).join(format!("{base}.json"));
    std::fs::read_to_string(base_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["javaVersion"]["majorVersion"].as_u64())
        .map(|m| m as u16)
        .unwrap_or(21)
}

/// Removes the Airlink mod from a mods folder, but only when it is our file. Other versions of Minecraft must not
/// see it, because the mod is built for one game version.
pub fn remove_mod(game: &Path) {
    let dest = super::mod_destination(game);
    if std::fs::read(&dest).is_ok_and(|b| b == super::MOD_JAR) {
        let _ = std::fs::remove_file(dest);
    }
}

/// Starts the game with the chosen installed profile, without a server to join yet.
pub async fn play(app: &App, profile_id: Option<&str>) -> Result<Value> {
    launch(app, profile_id, None, false).await
}

/// Starts the game and leaves the server join request for the mod. Only works with the supported game version.
pub async fn launch(
    app: &App,
    profile_id: Option<&str>,
    address: Option<&str>,
    require_mod: bool,
) -> Result<Value> {
    let settings = load_settings(app);
    let root = game_dir(app, &settings).ok_or_else(|| err("mc_no_game"))?;
    let profiles = super::profiles(&root);
    let profile = match profile_id.filter(|p| !p.is_empty()) {
        Some(wanted) => {
            profiles.iter().find(|p| p.id == wanted).cloned().ok_or_else(|| err("mc_profile_missing"))?
        }
        None => profiles.first().cloned().ok_or_else(|| err("mc_no_fabric"))?,
    };
    let supported = profile.game_version == SUPPORTED_GAME;
    if require_mod && !supported {
        return Err(err("mc_mod_version"));
    }
    std::fs::create_dir_all(&root)?;
    if supported {
        super::install_mod(&root)?;
    } else {
        remove_mod(&root);
    }

    let http = web()?;
    let major = profile_java_major(&root, &profile.id);
    let java = ensure_java(app, &http, &root, major, &settings.java).await?;
    let auth = offline_auth(&settings.username);
    let command = build_command(&root, &settings, Some(&profile.id), address.unwrap_or(""), &java, &auth)?;
    if let Some(parent) = super::launch_log(app).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let log = std::fs::File::create(super::launch_log(app))?;
    let log_err = log.try_clone()?;
    let mut process = std::process::Command::new(&command.program);
    process
        .args(&command.args)
        .current_dir(&command.dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(log_err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    let child = process.spawn().map_err(|e| fail("mc_java_missing", e))?;
    lock(&app.mc_child).replace(child);
    Ok(json!({
        "launched": true,
        "running": true,
        "profile": command.profile,
        "gameVersion": command.game_version,
        "withMod": supported,
        "log": super::launch_log(app).to_string_lossy(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minecraft::McSettings;
    use crate::vault::KeyStore;
    use std::sync::Arc;

    struct NoStore;
    impl KeyStore for NoStore {
        fn get(&self) -> Result<Option<String>> {
            Ok(None)
        }
        fn set(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn remove(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    #[ignore = "downloads Minecraft, Fabric and Java from the internet (about 600 MB)"]
    async fn real_install_downloads_everything() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(
            dir.path().to_path_buf(),
            dir.path().join("cache"),
            Box::new(NoStore),
            Arc::new(|_| {}) as crate::ask::Emit,
        );
        let settings = McSettings {
            enabled: true,
            game_dir: dir.path().join("game").to_string_lossy().into_owned(),
            ..Default::default()
        };
        crate::minecraft::save_settings(&app, &settings).unwrap();
        let profile = install(&app, SUPPORTED_GAME).await.unwrap();
        let root = game_dir(&app, &settings).unwrap();
        assert!(root.join("versions").join(&profile.id).join(format!("{}.json", profile.id)).is_file());
        let java = managed_java(&root, 21).expect("Java 21 runtime");
        assert!(java.is_file());
        assert!(crate::minecraft::profiles(&root).iter().any(|p| p.id == profile.id));
        assert!(root.join("assets/indexes/19.json").is_file());
        let cmd = build_command(
            &root,
            &settings,
            Some(&profile.id),
            "",
            &java.to_string_lossy(),
            &offline_auth("Tester"),
        )
        .unwrap();
        assert!(cmd.args.iter().any(|a| a.contains("net.fabricmc.loader")));
        // Every classpath entry must be on disk, or the game cannot start.
        let cp = cmd.args.iter().position(|a| a == "-cp").unwrap();
        let sep = if cfg!(windows) { ';' } else { ':' };
        for p in cmd.args[cp + 1].split(sep) {
            assert!(Path::new(p).is_file(), "missing on classpath: {p}");
        }
    }

    #[test]
    fn paths_cannot_leave_the_folder() {
        assert_eq!(safe_rel("a/b.jar"), Some(PathBuf::from("a/b.jar")));
        for bad in ["", "../x", "a/../../b", "/abs", "C:\\x"] {
            assert!(safe_rel(bad).is_none(), "{bad}");
        }
    }
}
