//! Text editors of this computer. A file that is handed to an editor is only shown, never run, whatever it is.

use crate::error::{Result, err, fail};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Serialize)]
pub struct Editor {
    pub name: &'static str,
    pub path: PathBuf,
}
/// Those that are installed, the ones that people choose on purpose first.
pub fn installed() -> Vec<Editor> {
    let mut all: Vec<Editor> = vec![];
    let mut add = |name, path: PathBuf| {
        if path.exists() && !all.iter().any(|e| e.name == name) {
            all.push(Editor { name, path });
        }
    };
    if cfg!(windows) {
        let var = |k: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_default();
        let programs = [var("LOCALAPPDATA").join("Programs"), var("ProgramW6432"), var("ProgramFiles(x86)")];
        for (name, file) in [
            ("Visual Studio Code", "Microsoft VS Code/Code.exe"),
            ("Notepad++", "Notepad++/notepad++.exe"),
            ("Sublime Text", "Sublime Text/sublime_text.exe"),
            ("Sublime Text", "Sublime Text 3/sublime_text.exe"),
        ] {
            for p in programs.iter().filter(|p| p.is_absolute()) {
                add(name, p.join(file));
            }
        }
        add("Notepad", var("SystemRoot").join("System32").join("notepad.exe"));
    } else if cfg!(target_os = "macos") {
        for name in ["Visual Studio Code", "Sublime Text", "Zed", "BBEdit"] {
            add(name, format!("/Applications/{name}.app").into());
        }
        add("TextEdit", "/System/Applications/TextEdit.app".into());
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for (name, file) in [
            ("Visual Studio Code", "code"),
            ("VSCodium", "codium"),
            ("Sublime Text", "subl"),
            ("Zed", "zed"),
            ("Text Editor", "gnome-text-editor"),
            ("gedit", "gedit"),
            ("Kate", "kate"),
            ("Mousepad", "mousepad"),
            ("xed", "xed"),
        ] {
            for d in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
                add(name, d.join(file));
            }
        }
    }
    all
}
/// Shows a file in the chosen editor, or in the first that is there.
pub fn show(file: &str, chosen: Option<&str>) -> Result<()> {
    let own = chosen.map(Path::new).filter(|p| p.is_absolute() && p.exists()).map(Path::to_path_buf);
    let editor =
        own.or_else(|| installed().into_iter().next().map(|e| e.path)).ok_or_else(|| err("no_editor"))?;
    let mut c = if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/open");
        c.arg("-a").arg(&editor);
        c
    } else {
        Command::new(&editor)
    };
    c.arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| fail("no_editor", e))?;
    // Somebody has to wait for it, or it stays behind as an entry in the list of processes.
    std::thread::spawn(move || child.wait());
    Ok(())
}
