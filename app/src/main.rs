// No extra console window on Windows
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The window. Everything that matters happens in `airlink-desktop-core`; here it only becomes callable.

use airlink_desktop_core::app::{App, HostInput, Text, harmless, system_store};
use airlink_desktop_core::ask::{Answer, Event};
use airlink_desktop_core::error::{Result, err, fail};
use airlink_desktop_core::files::{Entry, Files, Place, local::Local};
use airlink_desktop_core::term::{In, Out, Sink};
use airlink_desktop_core::vault::{Forward, Snippet, Status};
use airlink_desktop_core::{forward, transfer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_opener::OpenerExt;

type Core<'a> = State<'a, Arc<App>>;
/// Set once the person agreed to end everything that still runs.
#[derive(Default)]
struct Leaving(AtomicBool);
/// The interface was asked whether to close. If it never answers, the next try closes the window.
#[derive(Default)]
struct Asked(AtomicBool);

/// Work with a slow hash or with the key store of the system, away from the threads that move data.
async fn slow<T: Send + 'static>(
    app: &Core<'_>,
    f: impl FnOnce(&App) -> Result<T> + Send + 'static,
) -> Result<T> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(&app)).await.map_err(|e| fail("io", e))?
}

// ── Vault ─────────────────────────────────────────────────────────────────────
#[tauri::command]
async fn start(app: Core<'_>, window: WebviewWindow) -> Result<Value> {
    let _ = window.show();
    let _ = window.set_focus();
    let status = slow(&app, |a| a.vault.start()).await?;
    Ok(json!({ "status": status, "os": std::env::consts::OS, "version": env!("CARGO_PKG_VERSION") }))
}
#[tauri::command]
async fn vault_create(app: Core<'_>, password: String) -> Result<()> {
    slow(&app, move |a| a.vault.create(&password)).await
}
#[tauri::command]
async fn vault_unlock(app: Core<'_>, password: String) -> Result<()> {
    slow(&app, move |a| a.vault.unlock(&password)).await
}
#[tauri::command]
async fn vault_password(app: Core<'_>, password: Option<String>) -> Result<()> {
    slow(&app, move |a| a.vault.set_password(password.as_deref())).await
}
#[tauri::command]
async fn vault_lock(app: Core<'_>) -> Result<()> {
    app.lock_vault().await
}
#[tauri::command]
async fn vault_reset(app: Core<'_>) -> Result<Status> {
    slow(&app, |a| a.vault.reset()).await
}
#[tauri::command]
fn saved(app: Core<'_>) -> Result<Value> {
    app.saved()
}
#[tauri::command]
fn answer(app: Core<'_>, id: String, answer: Option<Answer>) {
    app.asker.answer(&id, answer);
}
#[tauri::command]
async fn host_save(app: Core<'_>, host: HostInput) -> Result<String> {
    app.save_host(host).await
}
#[tauri::command]
async fn host_close(app: Core<'_>, id: String) -> Result<()> {
    app.close_host(&id).await;
    Ok(())
}
#[tauri::command]
async fn delete(app: Core<'_>, kind: String, id: String) -> Result<()> {
    app.delete(&kind, &id).await
}
#[tauri::command]
fn snippet_save(app: Core<'_>, snippet: Snippet) -> Result<()> {
    app.save_snippet(snippet)
}
#[tauri::command]
async fn key_generate(app: Core<'_>, name: String) -> Result<()> {
    slow(&app, move |a| a.generate_key(&name)).await
}
#[tauri::command]
async fn key_import(
    app: Core<'_>,
    name: String,
    text: String,
    passphrase: Option<String>,
    keep: bool,
) -> Result<()> {
    slow(&app, move |a| a.import_key(&name, &text, passphrase.as_deref(), keep)).await
}
#[tauri::command]
async fn openssh_import(app: Core<'_>) -> Result<usize> {
    slow(&app, |a| a.import_openssh()).await
}

// ── Port forwarding ───────────────────────────────────────────────────────────
#[tauri::command]
fn forward_save(app: Core<'_>, forward: Forward) -> Result<()> {
    app.save_forward(forward)
}
#[tauri::command]
async fn forward_set(app: Core<'_>, id: String, on: bool) -> Result<()> {
    if on {
        return app.start_forward(&id);
    }
    app.forwards.stop(&id);
    Ok(())
}
#[tauri::command]
fn forwards(app: Core<'_>) -> Vec<forward::View> {
    app.forwards.list()
}

// ── Panels ────────────────────────────────────────────────────────────────────
/// Opens the browser, tells the code to compare, and answers when the person decided there.
#[tauri::command]
async fn link(
    app: Core<'_>,
    handle: AppHandle,
    url: String,
    pin: Option<String>,
    code: Channel<Value>,
) -> Result<String> {
    let l = app.link(&url, pin).await?;
    let _ = code.send(json!({ "code": l.code, "url": l.url }));
    let _ = handle.opener().open_url(&l.url, None::<&str>);
    let r = app.linked(l).await;
    if r.is_ok()
        && let Some(w) = handle.get_webview_window("main")
    {
        let _ = w.set_focus();
    }
    r
}
#[tauri::command]
fn unlink(app: Core<'_>) {
    app.unlink();
}
#[tauri::command]
async fn overview(app: Core<'_>, panel: String) -> Result<Value> {
    app.overview(&panel).await
}
#[tauri::command]
async fn vm_host(app: Core<'_>, panel: String, vm: String) -> Result<String> {
    app.vm_host(&panel, &vm).await
}
/// Opens a port of the node that leads to SSH of a machine behind its address.
#[tauri::command]
async fn vm_open_ssh(app: Core<'_>, panel: String, vm: String) -> Result<()> {
    let body = json!({ "protocol": "tcp", "target": 22 });
    app.panel(&panel)?.api("POST", &format!("/vms/{}/forwards", id(&vm)?), Some(&body)).await?;
    Ok(())
}
#[tauri::command]
async fn power(app: Core<'_>, panel: String, vm: bool, id: String, action: String) -> Result<()> {
    let c = app.panel(&panel)?;
    if vm {
        let path = format!("/vms/{}/power", self::id(&id)?);
        c.api("POST", &path, Some(&json!({ "action": action }))).await?;
        return Ok(());
    }
    let r = c.api("POST", "/servers/power", Some(&json!({ "serverIds": [id], "action": action }))).await?;
    match r[0]["ok"].as_bool() {
        Some(true) => Ok(()),
        _ => Err(err(r[0]["code"].as_str().unwrap_or("panel_error"))),
    }
}
/// Ids become part of an address, so nothing else may be in them.
fn id(s: &str) -> Result<&str> {
    let ok = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok { Ok(s) } else { Err(err("not_found")) }
}

// ── Terminals ─────────────────────────────────────────────────────────────────
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Target {
    Local,
    Host { id: String },
    Serial { panel: String, vm: String },
    Console { panel: String, id: String },
}
#[tauri::command]
async fn term_open(
    app: Core<'_>,
    target: Target,
    cols: u16,
    rows: u16,
    out: Channel<InvokeResponseBody>,
) -> Result<String> {
    // Output goes over as raw bytes, everything else as JSON.
    let sink: Sink = Arc::new(move |o| {
        let _ = out.send(match o {
            Out::Data(b) => InvokeResponseBody::Raw(b.into()),
            Out::Note(n) => InvokeResponseBody::Json(serde_json::to_string(&n).unwrap_or_default()),
        });
    });
    match target {
        Target::Local => app.open_local((cols, rows), sink),
        Target::Host { id } => app.open_shell(&id, (cols, rows), sink).await,
        Target::Serial { panel, vm } => app.open_serial(&panel, id(&vm)?.into(), sink),
        Target::Console { panel, id: s } => app.open_console(&panel, id(&s)?.into(), sink),
    }
}
#[tauri::command]
async fn term_send(app: Core<'_>, id: String, data: String) -> Result<()> {
    app.sessions.send(&id, In::Data(data.into())).await
}
#[tauri::command]
async fn term_size(app: Core<'_>, id: String, cols: u16, rows: u16) -> Result<()> {
    app.sessions.send(&id, In::Size(cols, rows)).await
}
#[tauri::command]
fn term_drawn(app: Core<'_>, id: String, bytes: usize) {
    app.sessions.drawn(&id, bytes);
}
#[tauri::command]
async fn term_close(app: Core<'_>, id: String) -> Result<()> {
    app.sessions.close(&id);
    Ok(())
}

// ── Files ─────────────────────────────────────────────────────────────────────
#[tauri::command]
async fn fs_home(app: Core<'_>, place: Place) -> Result<String> {
    app.fs(&place).await?.home().await
}
#[tauri::command]
async fn fs_list(app: Core<'_>, place: Place, path: String) -> Result<Vec<Entry>> {
    app.fs(&place).await?.list(&path).await
}
#[tauri::command]
async fn fs_stat(app: Core<'_>, place: Place, path: String) -> Result<Entry> {
    app.fs(&place).await?.stat(&path).await
}
#[tauri::command]
async fn fs_mkdir(app: Core<'_>, place: Place, path: String) -> Result<()> {
    let fs = app.fs(&place).await?;
    // `mkdir` does not mind an existing one, but whoever asks for a new folder does.
    if fs.stat(&path).await.is_ok() {
        return Err(err("file_exists"));
    }
    fs.mkdir(&path).await
}
#[tauri::command]
async fn fs_touch(app: Core<'_>, place: Place, path: String) -> Result<()> {
    if app.fs(&place).await?.stat(&path).await.is_ok() {
        return Err(err("file_exists"));
    }
    app.write_text(&place, &path, String::new(), None).await?;
    Ok(())
}
#[tauri::command]
async fn fs_rename(app: Core<'_>, place: Place, from: String, to: String) -> Result<()> {
    app.fs(&place).await?.rename(&from, &to).await
}
#[tauri::command]
async fn fs_remove(app: Core<'_>, place: Place, paths: Vec<String>, forever: bool) -> Result<Vec<String>> {
    app.remove(&place, paths, forever).await
}
#[tauri::command]
async fn fs_restore(app: Core<'_>, place: Place, ids: Vec<String>) -> Result<()> {
    app.fs(&place).await?.restore(&ids).await
}
#[tauri::command]
async fn fs_chmod(app: Core<'_>, place: Place, path: String, mode: u32) -> Result<()> {
    app.fs(&place).await?.chmod(&path, mode & 0o7777).await
}
#[tauri::command]
async fn fs_archive(
    app: Core<'_>,
    place: Place,
    dir: String,
    names: Vec<String>,
    target: String,
) -> Result<()> {
    app.fs(&place).await?.archive(&dir, &names, &target).await
}
#[tauri::command]
async fn fs_extract(app: Core<'_>, place: Place, path: String, dir: String) -> Result<()> {
    app.fs(&place).await?.extract(&path, &dir).await
}
#[tauri::command]
async fn fs_search(app: Core<'_>, place: Place, dir: String, text: String) -> Result<Vec<String>> {
    app.fs(&place).await?.search(&dir, &text).await
}
#[tauri::command]
async fn text_read(app: Core<'_>, place: Place, path: String) -> Result<Text> {
    app.read_text(&place, &path).await
}
#[tauri::command]
async fn text_write(
    app: Core<'_>,
    place: Place,
    path: String,
    text: String,
    etag: Option<String>,
) -> Result<String> {
    app.write_text(&place, &path, text, etag.as_deref()).await
}
#[tauri::command]
async fn copy(
    app: Core<'_>,
    from: Place,
    paths: Vec<String>,
    to: Place,
    dir: String,
    cut: bool,
) -> Result<transfer::View> {
    app.copy(from, paths, to, dir, cut).await
}
#[tauri::command]
fn transfers(app: Core<'_>) -> Vec<transfer::View> {
    app.transfers.list()
}
#[tauri::command]
fn transfer_cancel(app: Core<'_>, id: String) {
    app.transfers.cancel(&id);
}
#[tauri::command]
fn transfers_clear(app: Core<'_>) {
    app.transfers.clear();
}
/// Copies for dragging into another program, with the separators that it expects.
#[tauri::command]
async fn stage(app: Core<'_>, place: Place, paths: Vec<String>) -> Result<Vec<String>> {
    let p = app.stage(place, paths).await?;
    Ok(if cfg!(windows) { p.iter().map(|p| p.replace('/', "\\")).collect() } else { p })
}
/// Opens a file with the program of this computer. Changes go back to where it came from.
#[tauri::command]
async fn open_file(app: Core<'_>, handle: AppHandle, place: Place, path: String) -> Result<()> {
    let here = app.edit(place, path).await?;
    let here = if cfg!(windows) { here.replace('/', "\\") } else { here };
    handle.opener().open_path(here, None::<&str>).map_err(|e| fail("io", e))
}
/// Shows a local file or folder in the file manager of the system.
#[tauri::command]
async fn reveal(handle: AppHandle, path: String) -> Result<()> {
    handle.opener().reveal_item_in_dir(path).map_err(|e| fail("io", e))
}
/// Paths that were dropped on the window, the way the rest of the app writes them.
#[tauri::command]
fn slashes(paths: Vec<String>) -> Vec<String> {
    if cfg!(windows) { paths.iter().map(|p| p.replace('\\', "/")).collect() } else { paths }
}
#[tauri::command]
fn opens(name: String) -> bool {
    harmless(&name)
}
#[tauri::command]
async fn open_url(handle: AppHandle, url: String) -> Result<()> {
    // Links come out of terminals, so they must not start anything else than a browser.
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_control) {
        return Err(err("invalid_url"));
    }
    handle.opener().open_url(url, None::<&str>).map_err(|e| fail("io", e))
}
/// Text of a small file that the person picked in the dialog of the system, for example a key.
#[tauri::command]
async fn read_picked(path: String) -> Result<String> {
    let path = path.replace('\\', if cfg!(windows) { "/" } else { "\\" });
    if Local.stat(&path).await?.size > 64 << 10 {
        return Err(err("invalid_key"));
    }
    tokio::fs::read_to_string(Path::new(&path)).await.map_err(|_| err("invalid_key"))
}

// ── Window ────────────────────────────────────────────────────────────────────
#[tauri::command]
fn stay(asked: State<'_, Asked>) {
    asked.0.store(false, Ordering::Relaxed);
}
#[tauri::command]
async fn quit(app: Core<'_>, handle: AppHandle) -> Result<()> {
    handle.state::<Leaving>().0.store(true, Ordering::Relaxed);
    app.disconnect().await;
    handle.exit(0);
    Ok(())
}

fn main() {
    let r = tauri::Builder::default()
        // First, so a second start only brings the window to the front
        .plugin(tauri_plugin_single_instance::init(|a, _, _| {
            if let Some(w) = a.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        - tauri_plugin_window_state::StateFlags::VISIBLE,
                )
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|a| {
            let handle = a.handle().clone();
            // Another profile for trying things out, with its own entry in the key store
            let profile = std::env::var("AIRLINK_PROFILE").ok().filter(|p| id(p).is_ok());
            let sub = |p: std::path::PathBuf| profile.as_ref().map_or(p.clone(), |n| p.join(n));
            let data = sub(a.path().app_data_dir()?);
            let cache = sub(a.path().app_cache_dir()?).join("open");
            let store = system_store(profile.as_deref().unwrap_or("vault"));
            a.manage(App::new(
                data,
                cache,
                store,
                Arc::new(move |e: Event| {
                    let _ = handle.emit_to("main", "core", e);
                }),
            ));
            a.manage(Leaving::default());
            a.manage(Asked::default());
            Ok(())
        })
        .on_window_event(|w, e| {
            let WindowEvent::CloseRequested { api, .. } = e else { return };
            let app = w.state::<Arc<App>>();
            if w.state::<Leaving>().0.load(Ordering::Relaxed) {
                return;
            }
            let (transfers, sessions) = (app.transfers.active(), app.sessions.count());
            if transfers + sessions == 0 || w.state::<Asked>().0.swap(true, Ordering::Relaxed) {
                return;
            }
            // The interface asks, and then calls `quit` or `stay`.
            api.prevent_close();
            let busy = json!({ "transfers": transfers, "sessions": sessions });
            let _ = w.emit_to("main", "closing", busy);
        })
        .invoke_handler(tauri::generate_handler![
            start,
            vault_create,
            vault_unlock,
            vault_password,
            vault_lock,
            vault_reset,
            saved,
            answer,
            host_save,
            host_close,
            delete,
            snippet_save,
            key_generate,
            key_import,
            openssh_import,
            forward_save,
            forward_set,
            forwards,
            link,
            unlink,
            overview,
            vm_host,
            vm_open_ssh,
            power,
            term_open,
            term_send,
            term_size,
            term_drawn,
            term_close,
            fs_home,
            fs_list,
            fs_stat,
            fs_mkdir,
            fs_touch,
            fs_rename,
            fs_remove,
            fs_restore,
            fs_chmod,
            fs_archive,
            fs_extract,
            fs_search,
            text_read,
            text_write,
            copy,
            transfers,
            transfer_cancel,
            transfers_clear,
            stage,
            open_file,
            reveal,
            slashes,
            opens,
            open_url,
            read_picked,
            stay,
            quit
        ])
        .build(tauri::generate_context!());
    match r {
        Ok(app) => app.run(|h, e| {
            if let tauri::RunEvent::Exit = e {
                h.state::<Arc<App>>().clean();
            }
        }),
        Err(e) => {
            eprintln!("Airlink cannot start: {e}");
            std::process::exit(1);
        }
    }
}
