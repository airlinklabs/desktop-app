//! What a phone does through its own language, see `PhonePlugin.kt`: a safe place for the key of the vault, access
//! to its files, and staying connected while another app is in front.

use airlink_desktop_core::app::App;
use airlink_desktop_core::error::{Result, fail};
use airlink_desktop_core::vault::KeyStore;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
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
