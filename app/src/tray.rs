//! The app goes on without its window, behind a symbol in the tray, and notices when Termius is started.

use crate::{Leaving, front, sessions_or_transfers};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

const ID: &str = "main";

#[derive(Default)]
pub struct Tray {
    /// Closing the window only hides it. Never without a symbol, or nobody could come back.
    pub on: AtomicBool,
    look: AtomicBool,
    looking: AtomicBool,
}

/// The interface knows the language, so it brings the words.
#[tauri::command]
pub fn tray(app: AppHandle, on: bool, open: String, quit: String) {
    let state = app.state::<Tray>();
    if !on {
        drop(app.remove_tray_by_id(ID));
    }
    // Linux loads a library for this. Where it is missing, the call panics instead of failing.
    let made = on
        && match catch_unwind(AssertUnwindSafe(|| build(&app, &open, &quit))) {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                eprintln!("No symbol in the tray: {e}");
                false
            }
            Err(_) => false,
        };
    state.on.store(made, Ordering::Relaxed);
}
fn build(app: &AppHandle, open: &str, quit: &str) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", open, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    // Only the language changed.
    if let Some(t) = app.tray_by_id(ID) {
        return t.set_menu(Some(menu));
    }
    let mut b = TrayIconBuilder::with_id(ID)
        .tooltip("Airlink")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => front(app.clone()),
            "quit" => leave(app),
            _ => {}
        })
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                front(t.app_handle().clone());
            }
        });
    if let Some(i) = app.default_window_icon() {
        b = b.icon(i.clone());
    }
    b.build(app).map(|_| ())
}
/// Asks first if something still runs, the same as closing without a tray.
fn leave(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main")
        && sessions_or_transfers(&w)
    {
        return front(app.clone());
    }
    app.state::<Leaving>().0.store(true, Ordering::Relaxed);
    app.exit(0);
}

/// Tells the interface when Termius starts. Only names of programs are read, and nothing leaves this computer.
#[tauri::command]
pub fn watch_termius(app: AppHandle, on: bool) {
    let state = app.state::<Tray>();
    state.look.store(on, Ordering::Relaxed);
    if !on || state.looking.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(mut all) = System::new() else { return };
        // One that is open already was not opened just now.
        let mut open = true;
        loop {
            if app.state::<Tray>().look.load(Ordering::Relaxed) {
                all.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
                let now = all.processes().values().any(|p| is_termius(&p.name().to_string_lossy()));
                if now && !open {
                    let _ = app.emit_to("main", "termius", ());
                }
                open = now;
            } else {
                open = true;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
/// Plays the sound with a program of the system. The web view of Linux needs plugins for this that an AppImage does
/// not have.
#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn sound(app: AppHandle) -> airlink_desktop_core::error::Result<()> {
    use airlink_desktop_core::error::{err, fail};
    let dir = app.path().app_cache_dir().map_err(|e| fail("io", e))?;
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("nudge.wav");
    std::fs::write(&file, include_bytes!("nudge.wav"))?;
    let play = move || {
        ["pw-play", "paplay", "aplay"].iter().any(|player| {
            std::process::Command::new(player)
                .arg(&file)
                // Libraries of the AppImage do not fit the programs of the system.
                .env_remove("LD_LIBRARY_PATH")
                .env_remove("LD_PRELOAD")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    };
    let played = tauri::async_runtime::spawn_blocking(play).await.map_err(|e| fail("io", e))?;
    if played { Ok(()) } else { Err(err("unsupported")) }
}
fn is_termius(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.strip_suffix(".exe").unwrap_or(&name),
        "termius" | "termius-app" | "termius-beta" | "termius beta"
    )
}

#[cfg(test)]
mod tests {
    use super::is_termius;
    #[test]
    fn only_termius_itself() {
        assert!(["Termius.exe", "Termius", "termius-app"].iter().all(|n| is_termius(n)));
        assert!(
            !["termius-notes.txt", "Airlink", "terminus", "Termius Setup.exe"].iter().any(|n| is_termius(n))
        );
    }
}
