//! Process-wide state shared by IPC commands, in four pieces.
//!
//! One `AppState` held all of this: the open document, the render job, the assistant's
//! tool policy and where FFmpeg is. They have nothing to do with each other, and
//! every command that wanted any of it was handed all of it, so nothing recorded which
//! commands touch the document and which only look up a path. Four states, managed
//! separately, put that back in the signatures.

use crate::tools;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use studio_core::{Editor, HistoryState, MediaId, Project};
use ts_rs::TS;

pub struct Session {
    pub editor: Editor,
    pub path: Option<PathBuf>,
    /// The claim on `path`, so no other program saves over it while it is open here.
    /// Given up when the session goes.
    pub lock: Option<studio_core::persist::ProjectLock>,
}

impl Session {
    pub fn snapshot(&self) -> Snapshot {
        let project = self.editor.project().clone();
        let offline_media = project
            .media
            .iter()
            .filter(|m| !Path::new(&m.path).is_file())
            .map(|m| m.id)
            .collect();
        Snapshot {
            project,
            history: self.editor.history_state(),
            path: self.path.as_ref().map(|p| p.display().to_string()),
            offline_media,
        }
    }
}

/// Everything the UI renders, sent after every change.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Snapshot {
    pub project: Project,
    pub history: HistoryState,
    /// Where the project was last saved or opened from.
    pub path: Option<String>,
    /// Media whose file is not at its recorded path.
    pub offline_media: Vec<MediaId>,
}

/// A running render; the child is shared so a cancel command can kill it.
pub struct Job {
    pub child: Arc<Mutex<Option<Child>>>,
    /// Set when somebody asked for the job to stop. Asked for is not the same as
    /// stopped: a render that had already finished when the request arrived is a
    /// finished render, and the thread that waits on it is the one that knows.
    pub cancel_requested: Arc<AtomicBool>,
}

/// The project that is open, if one is.
///
/// Its own state, rather than a field of one big one, so that a command that only reads
/// the document cannot reach the render job or the toolchain by accident, and so that
/// what a command touches is visible in its signature.
pub struct Document {
    /// `None` until a project is made or opened. Launching into a scratch project would
    /// mean the app always has a document it cannot name, which is a thing to auto-save,
    /// a thing to prompt about discarding, and a lie the home screen would have to work
    /// around. Both reference editors open on a hub instead.
    session: Mutex<Option<Session>>,
}

impl Document {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
        }
    }

    /// A poisoned lock means a command panicked mid-edit. Edits are applied to a copy and
    /// swapped in atomically, so the session itself is still consistent; keep going.
    pub fn session(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

/// The one long job: a render or a conform package.
pub struct Jobs {
    pub running: Mutex<Option<Job>>,
    /// What the job is doing, or how the last one ended, for a caller that asks rather
    /// than listens.
    pub status: Mutex<studio_agent::JobStatus>,
}

impl Jobs {
    pub fn new() -> Self {
        Self {
            running: Mutex::new(None),
            status: Mutex::new(studio_agent::JobStatus::Idle),
        }
    }
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}

/// Which tools the assistant may use. Read from disk the first time it is wanted.
pub struct ToolPolicy(pub Mutex<Option<studio_agent::Policy>>);

impl ToolPolicy {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn get(&self) -> MutexGuard<'_, Option<studio_agent::Policy>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for ToolPolicy {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the external tools are on this machine.
pub struct Toolchain {
    ffmpeg: Mutex<Option<PathBuf>>,
    ffprobe: Mutex<Option<PathBuf>>,
}

impl Toolchain {
    pub fn new() -> Self {
        Self {
            ffmpeg: Mutex::new(None),
            ffprobe: Mutex::new(None),
        }
    }

    pub fn ffmpeg(&self) -> Option<PathBuf> {
        cached(&self.ffmpeg, "ffmpeg")
    }

    pub fn ffprobe(&self) -> Option<PathBuf> {
        cached(&self.ffprobe, "ffprobe")
    }
}

impl Default for Toolchain {
    fn default() -> Self {
        Self::new()
    }
}

/// Only successful lookups are cached, so installing FFmpeg while the app runs works.
fn cached(slot: &Mutex<Option<PathBuf>>, tool: &str) -> Option<PathBuf> {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = tools::locate(tool);
    }
    guard.clone()
}
