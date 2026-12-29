//! New versions of the app, from the releases on GitHub. Computers load them in the background and install them when
//! the app is closed or when the person asks. A phone asks first, because Android lets nobody install silently.

use airlink_desktop_core::app::App;
use airlink_desktop_core::error::{Error, Result, err, fail};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

fn odd(e: impl std::fmt::Display) -> Error {
    fail("update_failed", e)
}

#[cfg(desktop)]
mod here {
    use super::*;
    use tauri::utils::{config::BundleType, platform::bundle_type};
    use tauri_plugin_updater::{Update, UpdaterExt};
    use tauri_plugin_window_state::{AppHandleExt, StateFlags};

    #[derive(Default)]
    pub struct Waiting(Mutex<Option<(Update, Vec<u8>)>>);

    pub async fn find(app: &AppHandle) -> Result<Option<Value>> {
        let Some(u) = app.updater().map_err(odd)?.check().await.map_err(odd)? else { return Ok(None) };
        let found = json!({ "version": u.version, "notes": u.body });
        let waiting = app.state::<Waiting>();
        let have =
            waiting.0.lock().is_ok_and(|w| w.as_ref().is_some_and(|(old, _)| old.version == u.version));
        if !have {
            let bytes = u.download(|_, _| {}, || {}).await.map_err(odd)?;
            *waiting.0.lock().map_err(odd)? = Some((u, bytes));
        }
        Ok(Some(found))
    }
    fn install(app: &AppHandle, again: bool) -> Result<()> {
        let w = app.state::<Waiting>().0.lock().map_err(odd)?.take();
        let (u, bytes) = w.ok_or_else(|| err("update_missing"))?;
        // On Windows the app ends inside of `install`.
        let _ = app.save_window_state(StateFlags::all() - StateFlags::VISIBLE);
        app.state::<Arc<App>>().clean();
        let r = u.clone().restart_after_install(again).install(&bytes).map_err(odd);
        if r.is_err()
            && let Ok(mut w) = app.state::<Waiting>().0.lock()
        {
            *w = Some((u, bytes));
        }
        r
    }
    pub async fn apply(app: AppHandle) -> Result<()> {
        app.state::<Arc<App>>().disconnect().await;
        let a = app.clone();
        tauri::async_runtime::spawn_blocking(move || install(&a, true)).await.map_err(odd)??;
        app.state::<crate::Leaving>().0.store(true, std::sync::atomic::Ordering::Relaxed);
        app.restart()
    }
    /// Only where nobody is asked for a password.
    pub fn at_exit(app: &AppHandle) {
        let quiet = matches!(bundle_type(), Some(BundleType::Nsis | BundleType::App | BundleType::AppImage));
        let wanted = app.state::<Automatic>().0.load(std::sync::atomic::Ordering::Relaxed);
        let waits = app.state::<Waiting>().0.lock().is_ok_and(|w| w.is_some());
        if quiet
            && wanted
            && waits
            && let Err(e) = install(app, false)
        {
            eprintln!("The update was not installed: {e}");
        }
    }
}
#[cfg(mobile)]
mod here {
    use super::*;
    use airlink_desktop_core::update::{Found, fetch, find as look};

    #[derive(Default)]
    pub struct Waiting(Mutex<Option<Found>>);

    /// The list and the key are the same as on computers.
    fn config(app: &AppHandle) -> Result<(String, String)> {
        let c = app.config().plugins.0.get("updater").ok_or_else(|| err("update_failed"))?;
        let text = |v: &Value| v.as_str().map(str::to_owned).ok_or_else(|| err("update_failed"));
        Ok((text(&c["endpoints"][0])?, text(&c["pubkey"])?))
    }
    pub async fn find(app: &AppHandle) -> Result<Option<Value>> {
        let system = if cfg!(target_arch = "aarch64") { "android-aarch64" } else { "android-other" };
        let f = look(&config(app)?.0, system, env!("CARGO_PKG_VERSION")).await?;
        let found = f.as_ref().map(|f| json!({ "version": f.version, "notes": f.notes }));
        *app.state::<Waiting>().0.lock().map_err(odd)? = f;
        Ok(found)
    }
    pub async fn apply(app: AppHandle) -> Result<()> {
        let f = app.state::<Waiting>().0.lock().map_err(odd)?.take().ok_or_else(|| err("update_missing"))?;
        let to = app.path().app_cache_dir().map_err(odd)?.join("update").join("Airlink.apk");
        let r = fetch(&f, &config(&app)?.1, &to).await;
        *app.state::<Waiting>().0.lock().map_err(odd)? = Some(f);
        r?;
        crate::phone::install(to.to_string_lossy().into_owned()).await
    }
}
pub use here::*;

/// Whether the person wants updates without being asked
pub struct Automatic(pub std::sync::atomic::AtomicBool);

#[tauri::command]
pub async fn update_find(app: AppHandle, auto: bool) -> Result<Option<Value>> {
    app.state::<Automatic>().0.store(auto, std::sync::atomic::Ordering::Relaxed);
    if cfg!(dev) { Ok(None) } else { find(&app).await }
}
#[tauri::command]
pub fn update_auto(app: AppHandle, on: bool) {
    app.state::<Automatic>().0.store(on, std::sync::atomic::Ordering::Relaxed);
}
#[tauri::command]
pub async fn update_apply(app: AppHandle) -> Result<()> {
    apply(app).await
}
