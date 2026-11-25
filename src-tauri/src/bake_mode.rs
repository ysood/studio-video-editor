//! `studio-app --bake <project>`: the app as a bake-only worker (ADR-0011).
//!
//! A 3D layer can only be drawn by a webview, so a caller with no window of its own
//! (`studio-mcp` on a file) starts the app to do it. The app then has to be a guest: no
//! window anyone sees, no Dock icon, no claim on the project, nothing written that a person would
//! find afterwards except the movies and script reports the bake exists to make.
//!
//! What a normal open does, and what this mode does about each:
//!
//! - Takes the claim on the project file. Skipped: the caller that asked for the bake
//!   holds it, so a second claim would be refused.
//! - Serves the catalogue on the app's socket (`attach::start`). Skipped: nobody is
//!   meant to find a bake worker and drive it.
//! - Records the project in recents. Skipped.
//! - Lets the asset protocol read the project's media. Skipped: a bake reads no footage.
//! - Installs the native menu. Skipped, with the Dock icon: an accessory app has neither.
//! - Shows a window of 1600 by 960. The window is one point, see [`shrink_windows`].
//! - Saves. Never: the session has no path, so no command can name a file to write.
//!
//! The project is loaded here, before any window exists, and handed to the session in
//! one piece. The window learns it is a worker from `bake_mode`, mounts nothing but the
//! baking queue, and says how it went with `bake_done`.

use crate::scenes;
use crate::state::{Document, Session};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use studio_agent::host::{bake_allowance, frames_to_bake};
use studio_core::scene::bake::BakeRequest;
use studio_core::{persist, Editor, Project};
use tauri::{AppHandle, Manager, State};

/// The flag that turns the app into a worker.
const FLAG: &str = "--bake";

/// The longest a failure is allowed to run on one line of standard error. It was written
/// by a scene script, which is untrusted.
const MESSAGE_LIMIT: usize = 400;

/// Whether this process is a bake worker, and what it is saying about its progress.
pub struct BakeMode {
    active: bool,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    layer: String,
    /// The last quarter that was reported, 0 to 4.
    quarter: i64,
}

impl BakeMode {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            progress: Mutex::new(Progress::default()),
        }
    }

    /// A bake of `request` has been opened.
    pub fn begin(&self, project: &Project, request: &BakeRequest) {
        if !self.active {
            return;
        }
        let name = project
            .scenes
            .iter()
            .find(|s| s.id == request.scene_id)
            .map_or("3D layer", |s| s.name.as_str());
        let mut progress = lock(&self.progress);
        progress.layer = name.replace(['\n', '\r'], " ");
        progress.quarter = 0;
        eprintln!("bake: {} 0%", progress.layer);
    }

    /// `written` of `total` frames have gone to the encoder. Said at each quarter, so a
    /// long bake is a handful of lines and not one a frame.
    pub fn frame(&self, written: i64, total: i64) {
        if !self.active || total < 1 {
            return;
        }
        let mut progress = lock(&self.progress);
        let quarter = written * 4 / total;
        if quarter > progress.quarter && quarter < 4 {
            progress.quarter = quarter;
            eprintln!("bake: {} {}%", progress.layer, quarter * 25);
        }
    }

    pub fn finished(&self) {
        if self.active {
            eprintln!("bake: {} 100%", lock(&self.progress).layer);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The project to bake when the arguments ask for it, loaded; `None` for an ordinary
/// launch. An error is the one line to print before exiting, and is reached before any
/// window or state exists.
pub fn from_args(args: impl Iterator<Item = String>) -> Result<Option<(PathBuf, Project)>, String> {
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg != FLAG {
            continue;
        }
        let path = args.next().ok_or(format!("{FLAG} needs a project path"))?;
        return load(Path::new(&path)).map(Some);
    }
    Ok(None)
}

fn load(path: &Path) -> Result<(PathBuf, Project), String> {
    if !path.is_absolute() {
        return Err(format!(
            "{FLAG} needs an absolute path, not {}",
            path.display()
        ));
    }
    if !path.is_file() {
        return Err(format!("{} is not a project file", path.display()));
    }
    let project =
        persist::load(path).map_err(|e| format!("{} could not be opened: {e}", path.display()))?;
    Ok((path.to_path_buf(), project))
}

/// Give the window the project to bake. No path and no claim: see the module comment.
pub fn adopt(document: &Document, project: Project) {
    *document.session() = Some(Session {
        editor: Editor::opened(project),
        path: None,
        lock: None,
    });
}

/// Make the app unnoticeable to whoever is at the machine. Called from setup.
pub fn be_a_guest(app: &mut tauri::App) {
    // Accessory: no Dock icon, no menu bar, and the app never becomes the active one, so
    // the bake takes no focus from what the person is doing.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    // Whatever is under the one point the window covers still gets the click.
    for window in app.webview_windows().values() {
        let _ = window.set_ignore_cursor_events(true);
    }
}

/// The window is made one point square in the top left corner, below every other
/// window, with no frame, no shadow and no focus, and the mouse passes through it.
///
/// Not hidden, which would be the obvious thing, because WebKit stops running the
/// page of a window that is not visible: a hidden window baked about two seconds of
/// frames and then went quiet for good, with the encoder waiting on a frame that was
/// never sent. Placed beyond the edge of the screen it counts as covered and does the
/// same. A window on the screen runs, and one point, at the corner the menu bar covers,
/// is as close to nothing as a window on the screen gets.
///
/// Called on the configuration before the app is built, so that no window is ever made
/// at its ordinary size and moved.
pub fn shrink_windows(config: &mut tauri::Config) {
    for window in &mut config.app.windows {
        window.visible = true;
        window.focus = false;
        window.width = 1.0;
        window.height = 1.0;
        window.min_width = None;
        window.min_height = None;
        window.x = Some(0.0);
        window.y = Some(0.0);
        window.decorations = false;
        window.shadow = false;
        window.resizable = false;
        window.always_on_bottom = true;
        window.skip_taskbar = true;
    }
}

/// Stop the process if the window has not said it is done by the time the work should
/// have been. The window is a webview running somebody's script: nothing it does may
/// leave a worker running.
pub fn watch(app: &AppHandle, project: &Project) {
    let limit = bake_allowance(frames_to_bake(project));
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        scenes::cancel_open(&app);
        eprintln!(
            "studio-app: the bake did not finish within {} seconds, so it was stopped",
            limit.as_secs()
        );
        // Not `app.exit`: that waits for a window that may be the thing that hung.
        std::process::exit(1);
    });
}

/// Whether this process is a bake worker. The window asks once, as it starts.
#[tauri::command]
pub fn bake_mode(mode: State<'_, BakeMode>) -> bool {
    mode.active
}

/// The window's last word: the bake is over, with the reason when it failed. The
/// process ends here, so nothing is left running behind the caller.
#[tauri::command]
pub fn bake_done(error: Option<String>, app: AppHandle, mode: State<'_, BakeMode>) {
    if !mode.active {
        return;
    }
    scenes::cancel_open(&app);
    let code = match error {
        Some(why) => {
            let line: String = why
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(MESSAGE_LIMIT)
                .collect();
            eprintln!("studio-app: the bake failed: {line}");
            1
        }
        None => 0,
    };
    // Called on the main thread's behalf by the runtime; it ends the process.
    app.exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn an_ordinary_launch_is_not_a_bake() {
        assert!(from_args(args(&[])).unwrap().is_none());
        assert!(from_args(args(&["--other"])).unwrap().is_none());
    }

    #[test]
    fn a_bake_needs_an_absolute_path_to_a_project_that_is_there() {
        assert!(from_args(args(&["--bake"])).is_err());
        assert!(from_args(args(&["--bake", "relative.studio"])).is_err());
        let missing = from_args(args(&["--bake", "/definitely/not/here.studio"])).unwrap_err();
        assert!(missing.contains("not a project file"), "{missing}");
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("junk.studio");
        std::fs::write(&junk, "not json").unwrap();
        assert!(from_args(args(&["--bake", junk.to_str().unwrap()])).is_err());
        let folder = from_args(args(&["--bake", dir.path().to_str().unwrap()])).unwrap_err();
        assert!(folder.contains("not a project file"), "{folder}");
    }

    #[test]
    fn a_project_file_is_loaded_for_baking() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.studio");
        let project = Project::new("A", studio_core::SequenceFormat::default());
        persist::save(&project, &file).unwrap();
        let (path, loaded) = from_args(args(&["--bake", file.to_str().unwrap()]))
            .unwrap()
            .unwrap();
        assert_eq!(path, file);
        assert_eq!(loaded.name, "A");
    }

    #[test]
    fn adopting_a_project_gives_the_session_no_path_and_no_claim() {
        let document = Document::new();
        adopt(
            &document,
            Project::new("A", studio_core::SequenceFormat::default()),
        );
        let slot = document.session();
        let session = slot.as_ref().unwrap();
        assert!(session.path.is_none() && session.lock.is_none());
    }
}
