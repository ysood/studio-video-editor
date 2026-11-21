//! The lookup tables this installation has to hand.
//!
//! Picking a file every time is right for a LUT you have just been sent and wrong for
//! the handful you always use. Those live in a folder of the installation's own, beside
//! the recents and the tool settings, so they survive a project being closed, a project
//! being moved, and the app being updated. The window lists what is in it and keeps the
//! file picker as the last resort rather than the only way in.
//!
//! Nothing here is authoritative. The folder is read every time it is asked for, so a
//! LUT dropped in while the app is running is there the next time the list is opened,
//! and one deleted behind the app's back is simply not listed. A path in a project is
//! still an absolute path to a file: this changes where a person finds a LUT, not what
//! the document records about it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Manager};
use ts_rs::TS;

/// The extensions a LUT node can read, which is what `studio_core` validates a path
/// against. Anything else in the folder is somebody's notes, and is passed over.
const EXTENSIONS: [&str; 2] = ["cube", "3dl"];

/// One lookup table in the library.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Lut {
    /// The file's name without its extension, which is what a person called it.
    pub name: String,
    /// Where it is, absolute, as a LUT node records it.
    pub path: String,
    /// True for one that came with the app rather than one the person put there.
    pub bundled: bool,
}

/// Where a person's own lookup tables go. Made when it is first asked for, so the
/// folder exists to be opened even before anything is in it.
pub fn folder(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_config_dir().ok()?.join("LUTs");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The lookup tables that came with the app, if a build ships any.
fn bundled(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().resource_dir().ok()?.join("luts");
    dir.is_dir().then_some(dir)
}

fn read(dir: &Path, bundled: bool, out: &mut Vec<Lut>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase);
        if !extension.is_some_and(|e| EXTENSIONS.contains(&e.as_str())) {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        out.push(Lut {
            name: name.to_string(),
            path: path.display().to_string(),
            bundled,
        });
    }
}

/// Every lookup table the installation has, the person's own first, each kind sorted by
/// name. A name that appears in both is kept twice: they are two files, and which one a
/// node uses is a path rather than a name.
#[tauri::command]
pub fn lut_library(app: AppHandle) -> Vec<Lut> {
    let mut mine = Vec::new();
    if let Some(dir) = folder(&app) {
        read(&dir, false, &mut mine);
    }
    let mut theirs = Vec::new();
    if let Some(dir) = bundled(&app) {
        read(&dir, true, &mut theirs);
    }
    let by_name = |a: &Lut, b: &Lut| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    mine.sort_by(by_name);
    theirs.sort_by(by_name);
    mine.extend(theirs);
    mine
}

/// Where to put one, for the window to show and for the person to open.
#[tauri::command]
pub fn lut_folder(app: AppHandle) -> Option<String> {
    folder(&app).map(|dir| dir.display().to_string())
}

/// Show the folder in the file manager, so a person can drop a LUT into it.
///
/// The one place in the shell that asks the desktop to do something rather than doing
/// it: there is no portable way to put a window in front of somebody, and a path
/// printed in the interface is not an answer to "where do I put these".
#[tauri::command]
pub fn lut_reveal(app: AppHandle) {
    let Some(dir) = folder(&app) else {
        return;
    };
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    // An argument vector, never a shell string, as every other spawn here is.
    let _ = std::process::Command::new(opener).arg(dir).spawn();
}
