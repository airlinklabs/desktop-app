//! What a phone does through its own language, see `PhonePlugin.kt`: a safe place for the key of the vault, access
//! to its files, a YubiKey over NFC or USB, and staying connected while another app is in front.

use airlink_desktop_core::app::App;
use airlink_desktop_core::error::{Result, fail};
use airlink_desktop_core::fido::ctap::{Ctap, Link, Plug};
use airlink_desktop_core::fido::{Reader, Stop};
use airlink_desktop_core::vault::KeyStore;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Wry};

static PLUGIN: OnceLock<PluginHandle<Wry>> = OnceLock::new();

pub fn init() -> TauriPlugin<Wry> {
    Builder::new("phone")
        .setup(|_, api| {
            let h = api.register_android_plugin("dev.airlink.app", "PhonePlugin")?;
            let _ = PLUGIN.set(h);
            Ok(())
        })
        .build()
}
fn run(what: &str, args: Value) -> Result<Value> {
    let p = PLUGIN.get().ok_or_else(|| fail("unsupported", "phone"))?;
    p.run_mobile_plugin::<Value>(what, args).map_err(|e| fail("phone", e))
}
pub async fn call(_: &Arc<App>, what: String, args: Value) -> Result<Value> {
    // The key stays between the vault and the key store.
    if !matches!(
        what.as_str(),
        "files" | "askFiles" | "busy" | "share" | "open" | "look" | "home" | "settings"
    ) {
        return Err(fail("unsupported", what));
    }
    tauri::async_runtime::spawn_blocking(move || run(&what, args)).await.map_err(|e| fail("io", e))?
}
pub async fn name(_: &Arc<App>) -> String {
    let r = tauri::async_runtime::spawn_blocking(|| run("about", json!({}))).await;
    let v = r.ok().and_then(Result::ok).unwrap_or_default();
    v["name"].as_str().unwrap_or("Android").into()
}
/// Not for the interface: it could name any file.
pub async fn install(path: String) -> Result<()> {
    let f = move || run("install", json!({ "text": path }));
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| fail("io", e))?.map(|_| ())
}
/// Opens Minecraft, which joins the server.
pub async fn minecraft(host: &str, port: u16) -> Result<()> {
    let args = json!({ "text": host, "port": port });
    let r = tauri::async_runtime::spawn_blocking(move || run("minecraft", args)).await;
    let r = r.map_err(|e| fail("io", e))?;
    r.map(|_| ())
        .map_err(|e| if e.detail.contains("ActivityNotFound") { fail("mc_not_installed", "") } else { e })
}
struct Store;
impl KeyStore for Store {
    fn get(&self) -> Result<Option<String>> {
        let v = run("keyGet", json!({})).map_err(|e| fail("no_key_store", e))?;
        Ok(v["text"].as_str().map(Into::into))
    }
    fn set(&self, v: &str) -> Result<()> {
        run("keySet", json!({ "text": v })).map(|_| ()).map_err(|e| fail("no_key_store", e))
    }
    fn remove(&self) -> Result<()> {
        run("keyRemove", json!({})).map(|_| ()).map_err(|e| fail("no_key_store", e))
    }
}
pub fn store(_: &AppHandle) -> Box<dyn KeyStore> {
    Box::new(Store)
}

/// A security key at the back of the phone or in its port. `Token.kt` only carries the commands.
struct Near;
struct Held;
impl Plug for Near {
    fn links(&self) -> Result<Vec<Box<dyn Link>>> {
        let v = run("tokenOpen", json!({})).map_err(|e| fail("token_lost", e.detail))?;
        Ok(if v["ok"] == true { vec![Box::new(Held)] } else { vec![] })
    }
    fn stop(&self) {
        let _ = run("tokenClose", json!({}));
    }
    fn held(&self) -> bool {
        true
    }
}
impl Link for Held {
    fn ask(&mut self, command: &[u8], stop: &Stop) -> Result<Vec<u8>> {
        let done = AtomicBool::new(false);
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if stop.is_set() {
                        let _ = run("tokenCancel", json!({}));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
            let r = run("tokenSend", json!({ "text": B64.encode(command) }));
            done.store(true, Ordering::Relaxed);
            r
        });
        // Taken away too early, most of the time
        let v = r.map_err(|e| fail(if stop.is_set() { "cancelled" } else { "token_lost" }, e.detail))?;
        B64.decode(v["text"].as_str().unwrap_or_default()).map_err(|e| fail("token", e))
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        let _ = run("tokenClose", json!({}));
    }
}
pub fn reader() -> Arc<dyn Reader> {
    Arc::new(Ctap(Near))
}
