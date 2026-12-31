//! The window, on computers and on phones. Everything that matters happens in `airlink-desktop-core`; here it only becomes callable.

use airlink_desktop_core::app::{App, HostInput, Text, harmless};
use airlink_desktop_core::ask::{Answer, Event};
use airlink_desktop_core::error::{Result, err, fail};
use airlink_desktop_core::files::{Entry, Files, Place, local::Local};
use airlink_desktop_core::links::AppLink;
use airlink_desktop_core::term::{In, Out, Sink};
use airlink_desktop_core::vault::{Forward, Snippet, Status};
use airlink_desktop_core::{editor, forward, transfer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;

#[cfg(mobile)]
mod phone;
#[cfg(desktop)]
mod tray;
mod update;

type Core<'a> = State<'a, Arc<App>>;
/// Set once the person agreed to end everything that still runs.
#[derive(Default)]
#[cfg_attr(mobile, allow(dead_code))]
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

/// Looks for the other devices. Without a network the app works all the same.
async fn online(app: &Core<'_>) {
    if let Err(e) = app.peers.resume().await {
        eprintln!("No connection to other devices: {e}");
    }
}

/// What begins once the vault is open
async fn unlocked(app: &Core<'_>) {
    online(app).await;
    if let Err(e) = app.mc_ensure_bridge().await {
        eprintln!("Minecraft bridge did not start: {e}");
    }
}

// ── Vault ─────────────────────────────────────────────────────────────────────
#[tauri::command]
async fn start(app: Core<'_>, window: WebviewWindow) -> Result<Value> {
    #[cfg(desktop)]
    {
        let _ = window.show();
        let _ = window.set_focus();
    }
    #[cfg(mobile)]
    let _ = window;
    let status = slow(&app, |a| a.vault.start()).await?;
    #[cfg(mobile)]
    app.peers.set_name(phone::name(app.inner()).await);
    if status == Status::Open {
        unlocked(&app).await;
    }
    let token = status == Status::Locked && app.vault.has_tokens();
    Ok(
        json!({ "status": status, "token": token, "os": std::env::consts::OS, "version": env!("CARGO_PKG_VERSION") }),
    )
}
#[tauri::command]
async fn vault_create(app: Core<'_>, password: String) -> Result<()> {
    slow(&app, move |a| a.vault.create(&password)).await
}
#[tauri::command]
async fn vault_unlock(app: Core<'_>, password: String) -> Result<()> {
    slow(&app, move |a| a.vault.unlock(&password)).await?;
    unlocked(&app).await;
    Ok(())
}

// ── Minecraft ─────────────────────────────────────────────────────────────────
#[tauri::command]
async fn mc_status(app: Core<'_>) -> Result<Value> {
    Ok(app.mc_status().await)
}
#[tauri::command]
async fn mc_save_settings(
    app: Core<'_>,
    settings: airlink_desktop_core::minecraft::McSettings,
) -> Result<Value> {
    app.mc_save_settings(settings).await
}
#[tauri::command]
async fn mc_servers(app: Core<'_>) -> Result<Value> {
    #[cfg(mobile)]
    return Ok(json!(app.mc_phone_servers().await?));
    #[cfg(desktop)]
    Ok(json!(app.mc_server_list().await?))
}
#[tauri::command]
async fn mc_launch(app: Core<'_>, server: Option<(String, String)>) -> Result<Value> {
    #[cfg(mobile)]
    {
        let all = app.mc_phone_servers().await?;
        let s = all.iter().find(|s| server.as_ref().is_some_and(|(p, id)| *p == s.panel && *id == s.id));
        let s = s.ok_or_else(|| err("mc_no_address"))?;
        phone::minecraft(&s.host, s.port).await?;
        Ok(json!({ "launched": true }))
    }
    #[cfg(desktop)]
    app.mc_launch(server).await
}
#[tauri::command]
fn mc_progress(app: Core<'_>) -> Value {
    app.mc_progress()
}
#[tauri::command]
fn mc_cancel(app: Core<'_>) {
    app.mc_cancel();
}
/// Opens the page of Microsoft in the browser, tells the code for it and waits until the person has signed in.
#[tauri::command]
async fn mc_sign_in(app: Core<'_>, handle: AppHandle, code: Channel<Value>) -> Result<()> {
    let s = app.mc_sign_in().await?;
    let _ = code.send(json!({ "code": s.code, "url": s.url }));
    let _ = handle.opener().open_url(&s.url, None::<&str>);
    app.mc_signed_in(s).await
}
#[tauri::command]
async fn mc_sign_out(app: Core<'_>) -> Result<()> {
    slow(&app, |a| a.mc_sign_out()).await
}
#[tauri::command]
async fn vault_unlock_token(app: Core<'_>) -> Result<()> {
    app.unlock_with_token().await?;
    unlocked(&app).await;
    Ok(())
}
#[tauri::command]
async fn vault_token_add(app: Core<'_>, name: String) -> Result<()> {
    app.add_token(&name).await
}
#[tauri::command]
async fn vault_token_remove(app: Core<'_>, id: String) -> Result<()> {
    slow(&app, move |a| a.vault.remove_token(&id)).await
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
async fn key_token(app: Core<'_>, name: String, verify: bool) -> Result<()> {
    app.token_key(&name, verify).await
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
    if r.is_ok() {
        front(handle);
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
/// Links that came from the browser and wait.
#[tauri::command]
fn links_take(app: Core<'_>) -> Vec<AppLink> {
    app.take_links()
}
#[tauri::command]
async fn link_claim(app: Core<'_>, host: String, ticket: String, pin: Option<String>) -> Result<String> {
    app.claim(&host, &ticket, pin).await
}
#[tauri::command]
async fn link_open(app: Core<'_>, panel: String, ticket: String) -> Result<Value> {
    app.ticket(&panel, &ticket).await
}
#[tauri::command]
async fn picture(app: Core<'_>, panel: String, id: String) -> Result<Option<String>> {
    app.picture(&panel, self::id(&id)?).await
}
#[tauri::command]
async fn mc(app: Core<'_>, panel: String, id: String) -> Result<Value> {
    app.mc(&panel, self::id(&id)?).await
}
/// Whether OpenSSH has hosts on this computer, to suggest taking them over on a fresh install.
#[tauri::command]
fn openssh_there(app: Core<'_>) -> bool {
    app.openssh_there()
}
/// The link that is being dragged over the window, on systems that only tell its place.
#[tauri::command]
fn dragged() -> Option<String> {
    #[cfg(desktop)]
    return airlink_desktop_drop::dragged();
    #[cfg(mobile)]
    None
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
    Host {
        id: String,
    },
    Serial {
        panel: String,
        vm: String,
    },
    Screen {
        panel: String,
        vm: String,
    },
    Console {
        panel: String,
        id: String,
    },
    /// A terminal that somebody shares
    Guest {
        code: String,
    },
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
        Target::Screen { panel, vm } => app.open_screen(&panel, id(&vm)?.into(), sink),
        Target::Console { panel, id: s } => app.open_console(&panel, id(&s)?.into(), sink),
        Target::Guest { code } => app.open_guest(code, sink),
    }
}
#[tauri::command]
async fn term_send(app: Core<'_>, id: String, data: String) -> Result<()> {
    app.sessions.send(&id, In::Data(data.into())).await
}
#[tauri::command]
async fn vm_graphic(app: Core<'_>, panel: String, vm: String) -> Result<bool> {
    app.vm_graphic(&panel, id(&vm)?).await
}
/// Raw input for a VM screen (VNC). It is binary, so it does not go through `term_send`.
#[tauri::command]
async fn screen_send(app: Core<'_>, id: String, data: Vec<u8>) -> Result<()> {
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

// ── Other devices ─────────────────────────────────────────────────────────────
#[tauri::command]
async fn devices(app: Core<'_>) -> Result<Value> {
    app.peers.view()
}
#[tauri::command]
async fn device_invite(app: Core<'_>) -> Result<String> {
    app.peers.invite().await
}
#[tauri::command]
fn device_uninvite(app: Core<'_>) {
    app.peers.uninvite();
}
#[tauri::command]
async fn device_join(app: Core<'_>, code: String) -> Result<String> {
    app.peers.join(&code).await
}
#[tauri::command]
async fn device_remove(app: Core<'_>, id: String) -> Result<()> {
    app.peers.remove(&id).await
}
#[tauri::command]
async fn device_rename(app: Core<'_>, name: String) -> Result<()> {
    app.peers.rename(&name).await
}
#[tauri::command]
async fn device_router(app: Core<'_>, on: bool) -> Result<()> {
    app.peers.set_router(on).await
}
#[tauri::command]
async fn share_open(app: Core<'_>, cols: u16, rows: u16) -> Result<Value> {
    let (id, code) = app.peers.share(cols, rows).await?;
    Ok(json!({ "id": id, "code": code }))
}
#[tauri::command]
fn share_stop(app: Core<'_>, id: String) {
    app.peers.shares.stop(&id);
}
#[tauri::command]
fn share_write(app: Core<'_>, id: String, on: bool) {
    app.peers.shares.set_write(&id, on);
}
#[tauri::command]
fn share_size(app: Core<'_>, id: String, cols: u16, rows: u16) {
    app.peers.shares.resize(&id, cols, rows);
}
#[tauri::command]
fn share_data(app: Core<'_>, id: String, data: String, fresh: bool) {
    app.peers.shares.data(&id, data.as_bytes(), fresh);
}
#[tauri::command]
async fn pass_make(app: Core<'_>, host: String) -> Result<airlink_desktop_core::pass::Made> {
    app.pass_make(&host).await
}
#[tauri::command]
async fn pass_look(app: Core<'_>, code: String, password: String) -> Result<Value> {
    slow(&app, move |_| airlink_desktop_core::pass::look(&code, &password)).await
}
#[tauri::command]
async fn pass_take(app: Core<'_>, code: String, password: String) -> Result<String> {
    slow(&app, move |a| a.pass_take(&code, &password)).await
}
/// What only a phone can do: access to its files, sharing text, staying awake.
#[tauri::command]
async fn phone(app: Core<'_>, what: String, args: Value) -> Result<Value> {
    #[cfg(mobile)]
    return phone::call(app.inner(), what, args).await;
    #[cfg(desktop)]
    {
        let _ = (app, what, args);
        Err(err("unsupported"))
    }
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
    let here = native(app.edit(place, path, false).await?);
    #[cfg(mobile)]
    {
        let _ = handle;
        return phone::call(app.inner(), "open".into(), json!({ "text": here })).await.map(|_| ());
    }
    #[cfg(desktop)]
    handle.opener().open_path(here, None::<&str>).map_err(|e| fail("io", e))
}
fn native(path: String) -> String {
    if cfg!(windows) { path.replace('/', "\\") } else { path }
}
/// Opens a file with the program that the system has for its kind. What could run there, or has no program, goes to
/// a text editor. Changes go back to where it came from.
#[tauri::command]
async fn show_file(app: Core<'_>, handle: AppHandle, place: Place, path: String) -> Result<()> {
    let here = native(app.edit(place, path, true).await?);
    #[cfg(desktop)]
    if harmless(&here) && handle.opener().open_path(&here, None::<&str>).is_ok() {
        return Ok(());
    }
    #[cfg(mobile)]
    let _ = handle;
    editor::show(&here, None)
}
/// A file for the desktop of this computer that opens a host, server, website or machine of this app.
#[cfg(desktop)]
#[tauri::command]
async fn shortcut(app: Core<'_>, name: String, key: String) -> Result<String> {
    // An AppImage runs from a folder that is gone afterwards.
    let exe = std::env::var_os("APPIMAGE").map(Into::into).map_or_else(std::env::current_exe, Ok)?;
    Ok(native(app.shortcut(&name, &key, &exe.to_string_lossy())?))
}
#[cfg(mobile)]
#[tauri::command]
async fn shortcut() -> Result<String> {
    Err(err("unsupported"))
}
/// Opens a text file in an editor of this computer. Changes go back to where it came from.
#[tauri::command]
async fn edit_file(app: Core<'_>, place: Place, path: String, editor: Option<String>) -> Result<()> {
    let here = native(app.edit(place, path, true).await?);
    editor::show(&here, editor.as_deref())
}
#[tauri::command]
async fn editors() -> Vec<editor::Editor> {
    editor::installed()
}
/// Shows a local file or folder in the file manager of the system.
#[tauri::command]
async fn reveal(handle: AppHandle, path: String) -> Result<()> {
    #[cfg(mobile)]
    {
        let _ = (handle, path);
        Err(err("unsupported"))
    }
    #[cfg(desktop)]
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
/// A message of the system, for when the window is not visible.
#[tauri::command]
fn notify(handle: AppHandle, title: String, body: String) -> Result<()> {
    #[cfg(desktop)]
    {
        use tauri_plugin_notification::NotificationExt;
        handle.notification().builder().title(title).body(body).show().map_err(|e| fail("io", e))
    }
    #[cfg(mobile)]
    {
        let _ = (handle, title, body);
        Err(err("unsupported"))
    }
}
#[tauri::command]
fn stay(asked: State<'_, Asked>) {
    asked.0.store(false, Ordering::Relaxed);
}
#[tauri::command]
fn front(handle: AppHandle) {
    if let Some(w) = handle.get_webview_window("main") {
        #[cfg(desktop)]
        {
            let _ = w.unminimize();
            let _ = w.show();
        }
        let _ = w.set_focus();
    }
}
#[tauri::command]
async fn quit(app: Core<'_>, handle: AppHandle) -> Result<()> {
    handle.state::<Leaving>().0.store(true, Ordering::Relaxed);
    app.disconnect().await;
    handle.exit(0);
    Ok(())
}

/// Links from other programs, and on Windows also files, because the web views do not report both.
#[cfg(any(windows, target_os = "linux"))]
fn drops(w: &WebviewWindow) {
    use airlink_desktop_drop::Event;
    let to = w.clone();
    let tell = move |e| {
        // GTK counts in pixels of the page, Windows in those of the screen.
        let scale = if cfg!(windows) { 1.0 } else { to.scale_factor().unwrap_or(1.0) };
        let at = |x: i32, y: i32| json!({ "x": f64::from(x) * scale, "y": f64::from(y) * scale });
        let v = match e {
            Event::Enter { paths, link, x, y } => {
                json!({ "type": "enter", "paths": paths, "link": link, "position": at(x, y) })
            }
            Event::Over { x, y } => json!({ "type": "over", "position": at(x, y) }),
            Event::Drop { x, y } => json!({ "type": "drop", "position": at(x, y) }),
            Event::Leave => json!({ "type": "leave" }),
        };
        let _ = to.emit_to("main", "dragged", v);
    };
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        airlink_desktop_drop::listen(h.0 as isize, tell);
    }
    #[cfg(target_os = "linux")]
    let _ = w.with_webview(move |v| airlink_desktop_drop::listen(&v.inner(), tell));
}
/// Asks before something that still runs is ended with the window.
#[cfg(desktop)]
fn closing(w: &tauri::Window, e: &tauri::WindowEvent) {
    let tauri::WindowEvent::CloseRequested { api, .. } = e else { return };
    if w.state::<Leaving>().0.load(Ordering::Relaxed) {
        return;
    }
    if w.state::<tray::Tray>().on.load(Ordering::Relaxed) {
        api.prevent_close();
        let _ = w.hide();
        let _ = w.emit_to("main", "hidden", ());
        return;
    }
    if let Some(w) = w.get_webview_window("main")
        && sessions_or_transfers(&w)
    {
        api.prevent_close();
    }
}
/// Whether something still runs. Then the interface asks, and calls `quit` or `stay`.
#[cfg(desktop)]
fn sessions_or_transfers(w: &WebviewWindow) -> bool {
    let app = w.state::<Arc<App>>();
    let (transfers, sessions) = (app.transfers.active(), app.sessions.count());
    if transfers + sessions == 0 || w.state::<Asked>().0.swap(true, Ordering::Relaxed) {
        return false;
    }
    let busy = json!({ "transfers": transfers, "sessions": sessions });
    w.emit_to("main", "closing", busy).is_ok()
}
/// The window only ever shows the app itself. Without this, a link that is dropped on it would load that page.
fn stays<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("stays")
        .on_navigation(|_, u| {
            let own = matches!(
                (u.scheme(), u.host_str()),
                ("tauri", _) | ("http" | "https", Some("tauri.localhost"))
            );
            own || (cfg!(dev) && u.host_str() == Some("localhost") && u.port() == Some(5174))
        })
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let b = tauri::Builder::default();
    #[cfg(desktop)]
    let b = b
        // First, so a second start only brings the window to the front. A link that it was started with goes to
        // `on_open_url` below.
        .plugin(tauri_plugin_single_instance::init(|a, args, _| {
            // A file of a link opens in an editor, and this window would only cover it.
            if !args.iter().any(|x| x.starts_with("airlink:")) {
                front(a.clone());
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
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(closing);
    #[cfg(mobile)]
    let b = b.plugin(phone::init());
    let r = b
        .plugin(stays())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|a| {
            let handle = a.handle().clone();
            // Another profile for trying things out, with its own entry in the key store
            let profile = std::env::var("AIRLINK_PROFILE").ok().filter(|p| id(p).is_ok());
            let sub = |p: std::path::PathBuf| profile.as_ref().map_or(p.clone(), |n| p.join(n));
            let data = sub(a.path().app_data_dir()?);
            let cache = sub(a.path().app_cache_dir()?).join("open");
            #[cfg(desktop)]
            let store = airlink_desktop_core::app::system_store(profile.as_deref().unwrap_or("vault"));
            #[cfg(mobile)]
            let store = phone::store(a.handle());
            let app = App::new(
                data,
                cache,
                store,
                Arc::new(move |e: Event| {
                    let _ = handle.emit_to("main", "core", e);
                }),
            );
            #[cfg(mobile)]
            app.ssh.fido.set_reader(phone::reader());
            a.manage(app);
            a.manage(Leaving::default());
            #[cfg(desktop)]
            a.manage(tray::Tray::default());
            a.manage(Asked::default());
            a.manage(update::Waiting::default());
            a.manage(update::Automatic(AtomicBool::new(false)));
            // The installer does this too. Here it is for the case that another program took the links over.
            #[cfg(any(windows, target_os = "linux"))]
            if !cfg!(debug_assertions)
                && let Err(e) = a.deep_link().register_all()
            {
                eprintln!("Links of the panel do not open here: {e}");
            }
            let handle = a.handle().clone();
            let take = move |urls: Vec<tauri::Url>| {
                for u in urls {
                    handle.state::<Arc<App>>().arrived(u.as_str());
                }
            };
            if let Ok(Some(urls)) = a.deep_link().get_current() {
                take(urls);
            }
            a.deep_link().on_open_url(move |e| take(e.urls()));
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(w) = a.get_webview_window("main") {
                drops(&w);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start,
            vault_create,
            vault_unlock,
            vault_unlock_token,
            vault_token_add,
            vault_token_remove,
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
            key_token,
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
            mc_status,
            mc_save_settings,
            mc_servers,
            mc_launch,
            mc_progress,
            mc_cancel,
            mc_sign_in,
            mc_sign_out,
            links_take,
            link_claim,
            link_open,
            picture,
            mc,
            openssh_there,
            dragged,
            edit_file,
            show_file,
            shortcut,
            editors,
            term_open,
            term_send,
            screen_send,
            vm_graphic,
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
            notify,
            #[cfg(desktop)]
            tray::tray,
            #[cfg(desktop)]
            tray::watch_termius,
            #[cfg(target_os = "linux")]
            tray::sound,
            front,
            quit,
            devices,
            device_invite,
            device_uninvite,
            device_join,
            device_remove,
            device_rename,
            device_router,
            share_open,
            share_stop,
            share_write,
            share_size,
            share_data,
            pass_make,
            pass_look,
            pass_take,
            phone,
            update::update_find,
            update::update_auto,
            update::update_apply
        ])
        .build(tauri::generate_context!());
    match r {
        Ok(app) => app.run(|h, e| {
            // The symbol in the dock was clicked while the window is hidden.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = e {
                front(h.clone());
            }
            if let tauri::RunEvent::Exit = e {
                h.state::<Arc<App>>().clean();
                #[cfg(desktop)]
                update::at_exit(h);
            }
        }),
        Err(e) => {
            eprintln!("Airlink cannot start: {e}");
            std::process::exit(1);
        }
    }
}
