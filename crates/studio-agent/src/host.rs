//! The few things that cannot be done by reading the document.
//!
//! Almost every tool is a pure function of the project: it reads, resolves what the
//! caller named into ids, and returns a command. A handful are not, because they have
//! to read a file, run ffprobe or start a render, and that work belongs to whoever is
//! hosting rather than to a catalogue of document capability.
//!
//! The split is always the same. Deciding what to do stays here and stays pure: which
//! FFmpeg arguments a render needs, which files a package copies, what an interchange
//! file says. Doing it, which means touching a disk or spawning a process, is the
//! host's. So a host is handed a finished plan and never has to understand the
//! document, and everything worth testing can be tested without one.
//!
//! Every method refuses by default. A host implements what it can do and says nothing
//! about the rest, so a process with no ffmpeg is not obliged to pretend, and the
//! caller gets a refusal naming the tool rather than a failure further in.

use crate::error::{ToolError, ToolErrorCode};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use studio_core::export::package::PackagePlan;
use studio_core::export::render::RenderPlan;
use studio_core::model::{MediaAsset, Project};
use studio_core::scene::bake::{BakeKey, Baked};
use studio_core::scene::script::{ScriptKey, ScriptReport};

/// Why one file could not be brought in, so a caller is told which of several failed
/// rather than only that something did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFailure {
    pub path: String,
    pub reason: String,
}

/// What the one long-running job is doing.
///
/// There is one at a time by design: a render saturates the machine, and two of them
/// finish later than one after the other would.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum JobStatus {
    /// Nothing has run since the app started.
    Idle,
    Running {
        kind: String,
        /// How far along, from 0 to 1.
        fraction: f64,
    },
    /// The last job, kept until the next one starts so a caller that looks afterwards
    /// can still find out how it went.
    Finished {
        kind: String,
        ok: bool,
        cancelled: bool,
        output: String,
        message: Option<String>,
    },
}

/// What a host can do beyond the document.
pub trait Host {
    /// Inspect files and describe them, without adding anything to the document.
    ///
    /// Probing and adding are separate on purpose: adding is an ordinary command that
    /// goes through the same validation and undo as every other, so the only part a
    /// host owns is finding out what is actually on disk.
    fn probe(&self, _paths: &[String]) -> Result<(Vec<MediaAsset>, Vec<ImportFailure>), ToolError> {
        Err(unsupported("media.import"))
    }

    /// Which media is not where the document says it is. A host that cannot look says
    /// nothing is missing rather than guessing.
    fn offline(&self) -> Vec<studio_core::ids::MediaId> {
        Vec::new()
    }

    /// The baked movie of a 3D layer, when this host has one. A host with no window to
    /// bake in answers from whatever the app left behind, or from nothing at all, and an
    /// export then says which layers it had to refuse.
    fn baked_scene(&self, _key: &BakeKey) -> Option<Baked> {
        None
    }

    /// Draw the 3D layers of `project` that have no bake yet, and come back when they
    /// are done. Asked at most once by an export that found some missing, before it
    /// gives up on them.
    ///
    /// The default does nothing, which is right for a host whose window bakes by
    /// itself: the export then says the layers are not ready, and they will be. A host
    /// that returns `Ok` has not promised every layer now exists, only that it tried;
    /// the export looks again with [`Host::baked_scene`] and says what is still missing.
    fn bake_scenes(&self, _project: &Project) -> Result<(), ToolError> {
        Ok(())
    }

    /// What a window found when it ran this script, when one has. By default read from
    /// the folder every host shares, so a process with no window still hears what the
    /// app learned.
    fn script_report(&self, key: &ScriptKey) -> Option<ScriptReport> {
        read_script_report(&scene_cache_dir()?, key)
    }

    /// Whether a caller may have a file written here, and why not when it may not.
    ///
    /// A host decides where its callers can write. A path from a model is plausible
    /// rather than considered, and "anywhere this process can reach" is a wider grant
    /// than rendering a cut needs. A host that says nothing allows nothing to be
    /// refused on these grounds.
    fn writable(&self, _path: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Whether something is already at this path. A host that cannot look says yes,
    /// which is the answer that stops a file being overwritten.
    fn exists(&self, _path: &Path) -> bool {
        true
    }

    /// Start a render and come straight back. Progress is asked for with [`Host::job`].
    fn start_render(&self, _plan: RenderPlan, _output: &Path) -> Result<(), ToolError> {
        Err(unsupported("export.render"))
    }

    /// Write one text file whole, such as an interchange document.
    fn write_text(&self, _path: &Path, _contents: &str) -> Result<(), ToolError> {
        Err(unsupported("export.interchange"))
    }

    /// Start copying a conform package and come straight back.
    ///
    /// `original` is the document the plan was made from: the package's manifest
    /// records where each file came from, and only the unpackaged document knows.
    fn start_package(&self, _original: &Project, _plan: PackagePlan) -> Result<(), ToolError> {
        Err(unsupported("export.package"))
    }

    fn job(&self) -> JobStatus {
        JobStatus::Idle
    }

    /// Stop the running job. False when there was none to stop.
    fn cancel_job(&self) -> bool {
        false
    }

    /// Finish with a file that was written beside its destination: move it into
    /// place when there is a destination, and take it away when there is none because
    /// what was writing it failed.
    ///
    /// The short jobs write one file each. Written straight to its final name, one
    /// that failed part way left a short file where a whole one was expected, and
    /// with `overwrite` the whole one it replaced was already gone.
    fn settle(&self, partial: &Path, destination: Option<&Path>) -> Result<(), ToolError> {
        let done = match destination {
            Some(destination) => std::fs::rename(partial, destination),
            None => match std::fs::remove_file(partial) {
                // Nothing was written before it failed, which is nothing to remove.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        };
        done.map_err(|e| {
            ToolError::host(
                format!("could not finish writing {}: {e}", partial.display()),
                0,
            )
        })
    }

    fn render_still(&self, plan: &RenderPlan) -> Result<(), ToolError> {
        if plan
            .managed
            .as_ref()
            .is_some_and(|frames| frames.piped || !frames.bakes.is_empty())
        {
            return Err(unsupported("managed color rendering"));
        }
        self.ffmpeg(&plan.args).map(|_| ())
    }

    /// Run FFmpeg to completion with these arguments and hand back what it printed.
    ///
    /// For the short jobs: an analysis pass over one file, or writing one still. The
    /// arguments are a vector the catalogue built and the output is text the catalogue
    /// parses, so a host needs to know nothing about what is being done.
    fn ffmpeg(&self, _args: &[String]) -> Result<String, ToolError> {
        Err(unsupported(
            "running FFmpeg, which analysis and stills need,",
        ))
    }
}

/// The bundle identifier the desktop app is installed under. Tauri names the app's
/// cache folder after it, and a process with no Tauri has to arrive at the same folder.
pub const BUNDLE_IDENTIFIER: &str = "com.ysood.studio";

/// Where baked 3D layers are kept, the same folder for the app and for a process with
/// no window.
///
/// `STUDIO_SCENE_CACHE` wins, so a test or a second install can point elsewhere. Without
/// it this is the platform cache folder, then the bundle identifier, then `scenes`,
/// which is what Tauri's `app_cache_dir()` joined with `scenes` gives.
pub fn scene_cache_dir() -> Option<PathBuf> {
    scene_cache_dir_in(
        std::env::var_os("STUDIO_SCENE_CACHE"),
        dirs::cache_dir().as_deref(),
    )
}

fn scene_cache_dir_in(
    over: Option<std::ffi::OsString>,
    platform_cache: Option<&Path>,
) -> Option<PathBuf> {
    match over.filter(|path| !path.is_empty()) {
        Some(path) => Some(PathBuf::from(path)),
        None => platform_cache.map(|dir| dir.join(BUNDLE_IDENTIFIER).join("scenes")),
    }
}

/// The file a bake lives in. A key is a hash the document computed, but it arrives
/// from callers too, so anything that is not plain hex has no file at all rather than
/// one outside the folder.
pub fn baked_file(dir: &Path, key: &BakeKey) -> Option<PathBuf> {
    let plain = !key.0.is_empty() && key.0.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then(|| dir.join(format!("{}.mov", key.0)))
}

/// The bake for `key` in `dir`, when its movie is there. A movie only gets its final
/// name once it is whole, so finding the name is finding a complete file.
pub fn find_baked(dir: &Path, key: &BakeKey) -> Option<Baked> {
    let file = baked_file(dir, key)?;
    file.is_file().then(|| Baked {
        path: file.display().to_string(),
    })
}

/// [`find_baked`] in the folder every host shares.
pub fn find_baked_in_cache(key: &BakeKey) -> Option<Baked> {
    find_baked(&scene_cache_dir()?, key)
}

/// How long a bake of `frames` frames may take before it is stopped: a base for the page
/// to load and the scene frame to start, and an allowance per frame a long way above
/// what a frame costs (drawing, reading the pixels back, ProRes 4444 at 1080p), so a slow
/// machine or a heavy script is let finish and only a hung one is not. The app stops
/// itself at this, and a caller waiting on the app waits a little longer.
pub fn bake_allowance(frames: i64) -> Duration {
    const BASE: Duration = Duration::from_secs(120);
    const PER_FRAME: Duration = Duration::from_millis(1500);
    BASE + PER_FRAME * u32::try_from(frames.max(0)).unwrap_or(u32::MAX)
}

/// The frames `project` still needs baked, which is what the allowance scales with.
pub fn frames_to_bake(project: &Project) -> i64 {
    let dir = scene_cache_dir();
    studio_core::scene::bake::bake_requests(project)
        .iter()
        .filter(|r| {
            !dir.as_deref()
                .is_some_and(|dir| find_baked(dir, &r.key).is_some())
        })
        .map(|r| r.frames)
        .sum()
}

/// The most of an error message that is kept. It is written by a script, which is
/// untrusted, and it ends up in a model's context.
pub const SCRIPT_ERROR_LIMIT: usize = 2000;

fn script_file(dir: &Path, key: &ScriptKey) -> Option<PathBuf> {
    let plain = !key.0.is_empty() && key.0.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then(|| dir.join(format!("{}.script.json", key.0)))
}

/// Write down what running a script found. The error is cut to
/// [`SCRIPT_ERROR_LIMIT`] characters, and a key that is not plain hex is refused so it
/// cannot name a file outside the folder. The file is written beside its name and
/// renamed into place, so a reader sees all of it or none.
pub fn write_script_report(
    dir: &Path,
    key: &ScriptKey,
    report: &ScriptReport,
) -> Result<(), String> {
    let file = script_file(dir, key).ok_or("not a script key")?;
    let report = ScriptReport {
        error: report
            .error
            .as_ref()
            .map(|e| e.chars().take(SCRIPT_ERROR_LIMIT).collect()),
    };
    let bytes = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let partial = file.with_extension(format!("json.{}.part", std::process::id()));
    std::fs::write(&partial, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&partial, &file).map_err(|e| e.to_string())
}

/// The report for `key` in `dir`. A file that does not parse is a file that is not
/// there: it was not written by [`write_script_report`].
pub fn read_script_report(dir: &Path, key: &ScriptKey) -> Option<ScriptReport> {
    let bytes = std::fs::read(script_file(dir, key)?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// How long a short FFmpeg job may run before it is stopped: an analysis pass over one
/// clip, or one still. Generous, because listening to an hour of audio does take a
/// while, and finite, because a job that never ends holds up everything behind it.
pub const SHORT_JOB_LIMIT: Duration = Duration::from_secs(600);

/// Run a command to completion and hand back what it printed, or stop it at `limit`.
///
/// Both pipes are drained on their own threads while the process is waited on, so a
/// process that fills one cannot block on it, and a process that never finishes is
/// killed rather than waited on for ever. Standard error comes first in what is
/// returned, because that is where FFmpeg reports.
pub fn run_bounded(command: &mut Command, limit: Duration) -> std::io::Result<(bool, String)> {
    command.stdin(Stdio::null());
    run_prepared(command, limit)
}

/// A planned render may already have its frame-server request attached to stdin.
pub fn run_prepared(command: &mut Command, limit: Duration) -> std::io::Result<(bool, String)> {
    run_current(command, limit, || true)
}

pub fn run_current(
    command: &mut Command,
    limit: Duration,
    current: impl Fn() -> bool,
) -> std::io::Result<(bool, String)> {
    studio_core::export::managed::isolated(command);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let errors = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let output = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );

    let started = Instant::now();
    let finished = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() >= limit || !current() {
            studio_core::export::managed::stop(&mut child);
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut text = errors.join().unwrap_or_default();
    text.push_str(&output.join().unwrap_or_default());
    match finished {
        Some(status) => Ok((status.success(), text)),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "stopped after {} seconds without finishing",
                limit.as_secs()
            ),
        )),
    }
}

/// Whether `path` is inside one of `roots`, judged by where it really is.
///
/// The folder the file would be written in is resolved first, so a link that points
/// out of an allowed folder does not count as being in it. A folder that does not
/// exist cannot be resolved and is not allowed: there is nowhere to write to.
pub fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    let Some(parent) = path.parent().and_then(|p| p.canonicalize().ok()) else {
        return false;
    };
    roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| parent.starts_with(root))
}

/// A host that can do none of it, for a caller that only reads and edits.
pub struct NoHost;

impl Host for NoHost {}

pub fn unsupported(tool: &str) -> ToolError {
    ToolError::new(
        ToolErrorCode::NotAvailable,
        format!("{tool} is not available here"),
        0,
    )
    .with_remedy("this caller cannot reach outside the document")
}

#[cfg(test)]
mod scene_cache_tests {
    use super::*;

    #[test]
    fn the_folder_is_the_apps_cache_folder_plus_scenes() {
        let cache = Path::new("/Users/x/Library/Caches");
        assert_eq!(
            scene_cache_dir_in(None, Some(cache)),
            Some(cache.join("com.ysood.studio").join("scenes"))
        );
    }

    #[test]
    fn an_override_wins_and_an_empty_one_does_not() {
        let cache = Path::new("/c");
        assert_eq!(
            scene_cache_dir_in(Some("/elsewhere".into()), Some(cache)),
            Some(PathBuf::from("/elsewhere"))
        );
        assert_eq!(
            scene_cache_dir_in(Some("".into()), Some(cache)),
            Some(cache.join("com.ysood.studio").join("scenes"))
        );
        assert_eq!(scene_cache_dir_in(None, None), None);
    }

    #[test]
    fn only_a_plain_key_names_a_file() {
        let dir = Path::new("/d");
        assert_eq!(
            baked_file(dir, &BakeKey("00ff".into())),
            Some(PathBuf::from("/d/00ff.mov"))
        );
        assert_eq!(baked_file(dir, &BakeKey("../x".into())), None);
        assert_eq!(baked_file(dir, &BakeKey(String::new())), None);
    }

    #[test]
    fn a_movie_is_found_by_its_key_and_not_before_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let key = BakeKey("abc123".into());
        assert_eq!(find_baked(dir.path(), &key), None);
        std::fs::write(dir.path().join("abc123.mov"), b"x").unwrap();
        assert!(find_baked(dir.path(), &key).is_some());
    }
}

#[cfg(test)]
mod script_report_tests {
    use super::*;

    fn key(text: &str) -> ScriptKey {
        ScriptKey(text.into())
    }

    fn failed(error: &str) -> ScriptReport {
        ScriptReport {
            error: Some(error.into()),
        }
    }

    #[test]
    fn a_report_is_read_back_as_written() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_script_report(dir.path(), &key("00ff")), None);
        write_script_report(dir.path(), &key("00ff"), &failed("boom (line 3)")).unwrap();
        write_script_report(dir.path(), &key("0abc"), &ScriptReport { error: None }).unwrap();
        assert_eq!(
            read_script_report(dir.path(), &key("00ff")),
            Some(failed("boom (line 3)"))
        );
        assert_eq!(
            read_script_report(dir.path(), &key("0abc")),
            Some(ScriptReport { error: None })
        );
    }

    #[test]
    fn a_key_that_is_not_hex_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "../x", "a/b", "zz"] {
            assert!(write_script_report(dir.path(), &key(bad), &failed("x")).is_err());
            assert_eq!(read_script_report(dir.path(), &key(bad)), None);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_long_error_is_cut_and_a_broken_file_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        write_script_report(dir.path(), &key("01"), &failed(&"é".repeat(5000))).unwrap();
        let kept = read_script_report(dir.path(), &key("01")).unwrap().error;
        assert_eq!(kept.unwrap().chars().count(), SCRIPT_ERROR_LIMIT);

        std::fs::write(dir.path().join("02.script.json"), "{ not json").unwrap();
        assert_eq!(read_script_report(dir.path(), &key("02")), None);
    }

    #[test]
    fn nothing_is_left_beside_a_finished_report() {
        let dir = tempfile::tempdir().unwrap();
        write_script_report(dir.path(), &key("03"), &failed("x")).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("03.script.json")]);
    }
}

#[cfg(test)]
mod bake_allowance_tests {
    use super::*;

    #[test]
    fn the_time_allowed_is_a_base_that_grows_with_the_frames() {
        assert_eq!(bake_allowance(0), Duration::from_secs(120));
        assert_eq!(bake_allowance(-4), bake_allowance(0));
        assert!(bake_allowance(100) > bake_allowance(10));
        assert_eq!(
            bake_allowance(i64::MAX),
            bake_allowance(i64::from(u32::MAX))
        );
    }
}
