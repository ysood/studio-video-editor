//! 3D layers on their way to the screen and the file (ADR-0011): the bake cache, the
//! commands that fill it, and the one place that swaps bakes into a project.
//!
//! A bake is a ProRes 4444 movie with alpha, named for the hash of what it shows. The
//! window draws the frames, because only a webview has WebGL, and sends each one here
//! as raw pixels; this module pipes them to FFmpeg. Nothing below the document learns
//! what a scene is: everything that plays or exports a project is handed
//! [`resolved`], in which each scene clip is a clip of its baked movie.
//!
//! The movie is written under a temporary name and renamed only when whole, so finding
//! a bake by its key is finding a complete file and a crash leaves nothing a later run
//! could mistake for one.

use crate::bake_mode::BakeMode;
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::state::{Document, Toolchain};
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};
use studio_agent::host::{
    baked_file, find_baked, find_baked_in_cache, scene_cache_dir, write_script_report,
};
use studio_core::export::managed;
use studio_core::scene::bake::{self, BakeKey, BakeRequest, Baked, Resolved};
use studio_core::scene::script::{script_key, ScriptKey, ScriptReport};
use studio_core::SceneId;
use studio_core::{Project, SequenceId};
use tauri::{AppHandle, Emitter, Manager, State};
use ts_rs::TS;

/// Sent to the window when a bake lands, so it rebuilds the picture that was missing
/// the layer. The shell cannot do it itself: which sequence is open and where the
/// playhead is are the window's to know.
pub const EVENT_BAKED: &str = "scenes://baked";

/// How much of FFmpeg's complaint is kept for an error message.
const TAIL_BYTES: usize = 2048;

/// A part file this old belongs to a bake that no longer exists: a crash left it.
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// One movie the open project needs, and whether it is already in the cache.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BakeStatus {
    pub request: BakeRequest,
    pub ready: bool,
}

/// What `scenes://baked` carries.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SceneBaked {
    pub key: BakeKey,
}

// ---------------------------------------------------------------------------
// Resolving
// ---------------------------------------------------------------------------

/// The bake cache's movie for `key`, if it has one.
pub fn find(key: &BakeKey) -> Option<Baked> {
    find_baked_in_cache(key)
}

/// `project` with every scene clip that has a bake swapped for a clip of it. A clip
/// with none is absent, which is what a preview wants until the bake lands.
pub fn resolved(project: &Project) -> Resolved {
    bake::baked(project, &find)
}

/// The project as an export sees it. Refused while the sequence plays a layer that is
/// still baking, rather than leaving it out of the file.
pub fn exportable(project: &Project, sequence: SequenceId) -> CommandResult<Project> {
    let resolved = resolved(project);
    let unbaked = resolved
        .missing
        .iter()
        .filter(|id| {
            project
                .sequence_of_clip(**id)
                .is_some_and(|s| s.id == sequence)
        })
        .count();
    if unbaked == 0 {
        return Ok(resolved.project);
    }
    let layers = if unbaked == 1 {
        "1 3D layer has".to_string()
    } else {
        format!("{unbaked} 3D layers have")
    };
    Err(CommandError::new(
        ErrorCode::Busy,
        format!("{layers} not been baked, so this sequence cannot be exported yet"),
    ))
}

/// Every bake the open project needs, each with whether it is on disk.
#[tauri::command]
pub fn scene_bakes(document: State<'_, Document>) -> CommandResult<Vec<BakeStatus>> {
    let requests = {
        let slot = document.session();
        let session = slot.as_ref().ok_or_else(no_project)?;
        bake::bake_requests(session.editor.project())
    };
    let dir = scene_cache_dir();
    Ok(requests
        .into_iter()
        .map(|request| BakeStatus {
            ready: dir
                .as_deref()
                .is_some_and(|dir| find_baked(dir, &request.key).is_some()),
            request,
        })
        .collect())
}

fn no_project() -> CommandError {
    CommandError::new(ErrorCode::NoProject, "no project is open")
}

// ---------------------------------------------------------------------------
// What the window may ask for
// ---------------------------------------------------------------------------

/// The window does not choose a size or a length: a request is only honoured when the
/// open project itself asks for exactly it.
fn validate(project: &Project, request: &BakeRequest) -> CommandResult<()> {
    if bake::bake_requests(project).contains(request) {
        return Ok(());
    }
    Err(CommandError::new(
        ErrorCode::NotFound,
        "the open project does not need that bake",
    ))
}

/// Bytes in one frame as the window sends it: RGBA, one byte a channel.
fn frame_len(request: &BakeRequest) -> usize {
    request.width as usize * request.height as usize * 4
}

// ---------------------------------------------------------------------------
// FFmpeg
// ---------------------------------------------------------------------------

/// Raw RGBA frames in on stdin, ProRes 4444 with alpha out. The picture is converted
/// with the Rec. 709 matrix and tagged as 709, so a player decodes the colour the scene
/// drew rather than a 601 reading of it.
pub fn ffmpeg_args(request: &BakeRequest, output: &Path) -> Vec<String> {
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
    ];
    let mut out: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    out.extend([
        "-s".into(),
        format!("{}x{}", request.width, request.height),
        "-r".into(),
        format!("{}/{}", request.frame_rate.num, request.frame_rate.den),
        "-i".into(),
        "pipe:0".into(),
    ]);
    let encode = [
        "-vf",
        "scale=out_color_matrix=bt709:out_range=tv",
        "-c:v",
        "prores_ks",
        "-profile:v",
        "4444",
        "-pix_fmt",
        "yuva444p10le",
        "-vendor",
        "apl0",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-colorspace",
        "bt709",
        "-f",
        "mov",
        "-y",
    ];
    out.extend(encode.iter().map(|a| (*a).to_string()));
    out.push(output.display().to_string());
    out
}

/// Where a bake is written until it is whole.
fn part_path(dir: &Path, key: &BakeKey) -> PathBuf {
    dir.join(format!("{}.{}.part", key.0, std::process::id()))
}

/// Part files that a crash left behind. Only old ones, because another process
/// sharing the folder may be writing one right now.
fn sweep_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > STALE_AFTER);
        if old && path.extension().is_some_and(|e| e == "part") {
            let _ = std::fs::remove_file(path);
        }
    }
}

// ---------------------------------------------------------------------------
// One bake in progress
// ---------------------------------------------------------------------------

/// What the threads writing frames and the one cancelling share. The child and its
/// stdin have separate locks on purpose: a write that is stuck on a full pipe holds
/// stdin, and a cancel has to be able to kill the child anyway to free it.
struct Shared {
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    frames_written: Mutex<i64>,
    frames: i64,
    frame_bytes: usize,
    tail: Arc<Mutex<String>>,
}

struct Open {
    shared: Arc<Shared>,
    drain: JoinHandle<()>,
    part: PathBuf,
    target: PathBuf,
    key: BakeKey,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep the end of FFmpeg's stderr, and read all of it so it never blocks on a full pipe.
fn drain_stderr(
    mut stderr: impl Read + Send + 'static,
    tail: Arc<Mutex<String>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 1024];
        while let Ok(n) = stderr.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let mut text = lock(&tail);
            text.push_str(&String::from_utf8_lossy(&chunk[..n]));
            if text.len() > TAIL_BYTES {
                let mut cut = text.len() - TAIL_BYTES;
                while !text.is_char_boundary(cut) {
                    cut += 1;
                }
                text.drain(..cut);
            }
        }
    })
}

/// Start FFmpeg for `request`, writing into `dir`. No project is consulted: the
/// caller validated the request.
fn spawn(dir: &Path, ffmpeg: &Path, request: &BakeRequest) -> CommandResult<Open> {
    std::fs::create_dir_all(dir)?;
    sweep_stale(dir);
    let target = baked_file(dir, &request.key)
        .ok_or_else(|| CommandError::new(ErrorCode::BadPath, "that bake has no usable name"))?;
    let part = part_path(dir, &request.key);
    let mut command = Command::new(ffmpeg);
    command
        .args(ffmpeg_args(request, &part))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    managed::isolated(&mut command);
    let mut child = command.spawn()?;
    let stdin = child.stdin.take().expect("stdin was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let tail = Arc::new(Mutex::new(String::new()));
    let drain = drain_stderr(stderr, tail.clone());
    Ok(Open {
        shared: Arc::new(Shared {
            child: Mutex::new(child),
            stdin: Mutex::new(Some(stdin)),
            frames_written: Mutex::new(0),
            frames: request.frames,
            frame_bytes: frame_len(request),
            tail,
        }),
        drain,
        part,
        target,
        key: request.key.clone(),
    })
}

fn tool_error(message: String, shared: &Shared) -> CommandError {
    let said = lock(&shared.tail).trim().to_string();
    if said.is_empty() {
        return CommandError::new(ErrorCode::Tool, message);
    }
    CommandError::new(ErrorCode::Tool, format!("{message}: {said}"))
}

/// Write one frame to FFmpeg. Blocks until FFmpeg has taken it, which is the
/// back-pressure that keeps the window from sending faster than the encoder can go.
fn write_frame(shared: &Shared, pixels: &[u8]) -> CommandResult<()> {
    if pixels.len() != shared.frame_bytes {
        return Err(CommandError::new(
            ErrorCode::BadPath,
            format!(
                "a frame is {} bytes, got {}",
                shared.frame_bytes,
                pixels.len()
            ),
        ));
    }
    let mut written = lock(&shared.frames_written);
    if *written >= shared.frames {
        return Err(CommandError::new(
            ErrorCode::BadPath,
            format!(
                "the bake is {} frames and all of them were sent",
                shared.frames
            ),
        ));
    }
    let mut stdin = lock(&shared.stdin);
    let pipe = stdin
        .as_mut()
        .ok_or_else(|| CommandError::new(ErrorCode::Tool, "the bake is already finishing"))?;
    pipe.write_all(pixels)
        .map_err(|e| tool_error(format!("FFmpeg stopped taking frames ({e})"), shared))?;
    *written += 1;
    Ok(())
}

impl Open {
    /// Close the pipe, wait for FFmpeg and move the movie into place. The part file
    /// is gone however it ends.
    fn finish(self) -> CommandResult<Baked> {
        let Open {
            shared,
            drain,
            part,
            target,
            ..
        } = self;
        // Dropping the pipe is the end of the stream; FFmpeg then writes its trailer.
        drop(lock(&shared.stdin).take());
        let status = lock(&shared.child).wait();
        // Joined before the message is read, so it is all of what FFmpeg said.
        let _ = drain.join();
        let result = settle(&shared, &part, &target, status);
        let _ = std::fs::remove_file(&part);
        result
    }

    /// Kill FFmpeg and throw away what it had written.
    fn cancel(self) {
        managed::stop(&mut lock(&self.shared.child));
        let _ = lock(&self.shared.child).wait();
        let _ = self.drain.join();
        let _ = std::fs::remove_file(&self.part);
    }
}

/// Decide whether what FFmpeg wrote is the bake that was asked for, and if it is, give it
/// its name.
fn settle(
    shared: &Shared,
    part: &Path,
    target: &Path,
    status: std::io::Result<std::process::ExitStatus>,
) -> CommandResult<Baked> {
    if !status?.success() {
        return Err(tool_error("FFmpeg could not write the bake".into(), shared));
    }
    let written = *lock(&shared.frames_written);
    if written != shared.frames {
        return Err(CommandError::new(
            ErrorCode::Tool,
            format!(
                "the bake is {} frames and {written} were sent",
                shared.frames
            ),
        ));
    }
    std::fs::rename(part, target)?;
    Ok(Baked {
        path: target.display().to_string(),
    })
}

// ---------------------------------------------------------------------------
// State and commands
// ---------------------------------------------------------------------------

/// The bake in progress, if any. One at a time: the window has one scene frame to
/// draw in, and two encoders would only slow each other down.
pub struct Bakes(Mutex<Option<Open>>);

impl Bakes {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn open(&self) -> MutexGuard<'_, Option<Open>> {
        lock(&self.0)
    }

    fn shared(&self) -> CommandResult<Arc<Shared>> {
        self.open()
            .as_ref()
            .map(|open| open.shared.clone())
            .ok_or_else(|| CommandError::new(ErrorCode::NotFound, "no bake is open"))
    }

    /// Stop the bake in progress, if there is one.
    pub fn cancel(&self) {
        let open = self.open().take();
        if let Some(open) = open {
            open.cancel();
        }
    }
}

impl Default for Bakes {
    fn default() -> Self {
        Self::new()
    }
}

/// Called wherever the document is replaced or closed: a bake of the old project has
/// nothing left to be for.
pub fn cancel_open(app: &AppHandle) {
    if let Some(bakes) = app.try_state::<Bakes>() {
        bakes.cancel();
    }
}

fn ffmpeg_of(toolchain: &Toolchain) -> CommandResult<PathBuf> {
    toolchain.ffmpeg().ok_or_else(|| {
        CommandError::new(
            ErrorCode::Tool,
            "ffmpeg was not found. Install FFmpeg (brew install ffmpeg).",
        )
    })
}

/// Open the movie for a bake the project asks for.
#[tauri::command(async)]
pub fn scene_bake_begin(
    request: BakeRequest,
    document: State<'_, Document>,
    bakes: State<'_, Bakes>,
    toolchain: State<'_, Toolchain>,
    mode: State<'_, BakeMode>,
) -> CommandResult<()> {
    {
        let slot = document.session();
        let project = slot.as_ref().ok_or_else(no_project)?.editor.project();
        validate(project, &request)?;
        mode.begin(project, &request);
    }
    let dir = scene_cache_dir()
        .ok_or_else(|| CommandError::new(ErrorCode::Io, "there is no cache folder"))?;
    let ffmpeg = ffmpeg_of(&toolchain)?;
    let mut open = bakes.open();
    if open.is_some() {
        return Err(CommandError::new(ErrorCode::Busy, "another bake is open"));
    }
    *open = Some(spawn(&dir, &ffmpeg, &request)?);
    Ok(())
}

/// One frame of the open bake, as the raw request body: RGBA, top row first, straight
/// alpha, exactly `width * height * 4` bytes. A command that takes the body raw is
/// the only way across the IPC bridge that does not turn pixels into JSON digits.
#[tauri::command(async)]
pub fn scene_bake_frame(
    request: tauri::ipc::Request<'_>,
    bakes: State<'_, Bakes>,
    mode: State<'_, BakeMode>,
) -> CommandResult<()> {
    let tauri::ipc::InvokeBody::Raw(pixels) = request.body() else {
        return Err(CommandError::new(
            ErrorCode::BadPath,
            "a frame is sent as raw bytes",
        ));
    };
    let shared = bakes.shared()?;
    write_frame(&shared, pixels)?;
    mode.frame(*lock(&shared.frames_written), shared.frames);
    Ok(())
}

/// Close the open bake and put its movie in the cache. Fails, leaving nothing, when
/// FFmpeg failed or the frames sent were not all of them.
#[tauri::command(async)]
pub fn scene_bake_finish(
    app: AppHandle,
    bakes: State<'_, Bakes>,
    mode: State<'_, BakeMode>,
) -> CommandResult<Baked> {
    let open = bakes
        .open()
        .take()
        .ok_or_else(|| CommandError::new(ErrorCode::NotFound, "no bake is open"))?;
    let key = open.key.clone();
    let baked = open.finish()?;
    mode.finished();
    let _ = app.emit(EVENT_BAKED, SceneBaked { key });
    Ok(baked)
}

#[tauri::command(async)]
pub fn scene_bake_cancel(bakes: State<'_, Bakes>) {
    bakes.cancel();
}

/// One scene and the name of its script as the document has it.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SceneScriptKey {
    pub scene_id: SceneId,
    pub key: ScriptKey,
}

fn script_keys(project: &Project) -> Vec<SceneScriptKey> {
    project
        .scenes
        .iter()
        .map(|scene| SceneScriptKey {
            scene_id: scene.id,
            key: script_key(scene),
        })
        .collect()
}

/// What each scene's script is called right now. The window cannot work the name out
/// itself, so it asks, and so it learns the name of exactly the script it has loaded.
#[tauri::command]
pub fn scene_script_keys(document: State<'_, Document>) -> CommandResult<Vec<SceneScriptKey>> {
    let slot = document.session();
    let session = slot.as_ref().ok_or_else(no_project)?;
    Ok(script_keys(session.editor.project()))
}

/// Write down what the frame found when it ran a script, for `query.scene` to read.
///
/// The key need not belong to the open project: a report for a script that has since
/// changed is never read. What is checked is that it is a key at all, and the message
/// is bounded, because both come from a sandboxed frame running code nobody reviewed.
#[tauri::command]
pub fn scene_script_report(key: ScriptKey, error: Option<String>) -> CommandResult<()> {
    let dir = scene_cache_dir().ok_or_else(|| {
        CommandError::new(
            ErrorCode::Io,
            "there is no cache folder to write a report in",
        )
    })?;
    write_script_report(&dir, &key, &ScriptReport { error })
        .map_err(|why| CommandError::new(ErrorCode::NotFound, why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_core::edit::{apply, EditCommand, TrackChoice};
    use studio_core::testing::{media_with_av, project_with};
    use studio_core::time::Rational;

    fn project() -> Project {
        let mut p = project_with(vec![media_with_av(10)]);
        let (next, report) = apply(
            &p,
            &EditCommand::AddScene {
                name: "Logo".into(),
            },
        )
        .unwrap();
        p = next;
        let command = EditCommand::InsertScene {
            sequence_id: p.first_sequence().id,
            scene_id: report.created_scene.unwrap(),
            start: 0,
            duration: Some(3),
            track: TrackChoice::Track(p.first_sequence().tracks[0].id),
        };
        apply(&p, &command).unwrap().0
    }

    #[test]
    fn a_request_the_project_makes_is_honoured_and_a_bigger_one_is_not() {
        let p = project();
        let request = bake::bake_requests(&p).remove(0);
        assert!(validate(&p, &request).is_ok());
        let mut huge = request.clone();
        huge.width *= 4;
        assert!(validate(&p, &huge).is_err());
        let mut long = request;
        long.frames += 1;
        assert!(validate(&p, &long).is_err());
    }

    #[test]
    fn every_scene_is_named_by_the_script_it_has() {
        let p = project();
        let keys = script_keys(&p);
        assert_eq!(keys.len(), p.scenes.len());
        assert_eq!(keys[0].scene_id, p.scenes[0].id);
        assert_eq!(keys[0].key, script_key(&p.scenes[0]));
    }

    #[test]
    fn a_report_for_something_that_is_not_a_key_is_refused() {
        assert!(scene_script_report(ScriptKey("../../x".into()), None).is_err());
        assert!(scene_script_report(ScriptKey(String::new()), None).is_err());
    }

    #[test]
    fn a_frame_is_exactly_width_times_height_times_four() {
        let p = project();
        let request = bake::bake_requests(&p).remove(0);
        assert_eq!(
            frame_len(&request),
            request.width as usize * request.height as usize * 4
        );
    }

    #[test]
    fn the_arguments_read_stdin_and_write_a_tagged_prores_4444() {
        let p = project();
        let request = bake::bake_requests(&p).remove(0);
        let args = ffmpeg_args(&request, Path::new("/c/x.part"));
        let joined = args.join(" ");
        assert!(joined.contains("-f rawvideo -pix_fmt rgba -s "));
        assert!(joined.contains("-i pipe:0"));
        assert!(joined.contains("-profile:v 4444 -pix_fmt yuva444p10le -vendor apl0"));
        assert!(joined.contains("-colorspace bt709"));
        assert_eq!(args.last().unwrap(), "/c/x.part");
    }

    #[test]
    fn a_bake_is_written_under_a_name_that_is_not_its_key() {
        let key = BakeKey("00ff".into());
        let part = part_path(Path::new("/d"), &key);
        assert_ne!(part, baked_file(Path::new("/d"), &key).unwrap());
        assert!(part.extension().is_some_and(|e| e == "part"));
    }

    #[test]
    fn the_scene_folder_is_where_the_agent_looks_for_it() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            conf["identifier"],
            studio_agent::host::BUNDLE_IDENTIFIER,
            "the folder is named for the bundle the app is installed as"
        );
        if std::env::var_os("STUDIO_SCENE_CACHE").is_none() {
            let dir = scene_cache_dir().unwrap();
            assert!(dir.ends_with("com.ysood.studio/scenes"));
            // Tauri's app_cache_dir is the platform cache folder plus the identifier.
            assert_eq!(
                dir.parent().unwrap().parent().unwrap(),
                tauri_cache_root().as_path()
            );
        }
    }

    fn tauri_cache_root() -> PathBuf {
        // The platform cache folder Tauri's `app_cache_dir` starts from.
        #[cfg(target_os = "macos")]
        {
            PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches")
        }
        #[cfg(not(target_os = "macos"))]
        {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"))
        }
    }

    fn have(tool: &str) -> bool {
        Command::new(tool).arg("-version").output().is_ok()
    }

    fn request(frames: i64) -> BakeRequest {
        let mut request = bake::bake_requests(&project()).remove(0);
        request.width = 64;
        request.height = 36;
        request.frame_rate = Rational::new(24, 1);
        request.frames = frames;
        request
    }

    /// Left half transparent, right half solid (200, 100, 50).
    fn half_transparent(request: &BakeRequest) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(frame_len(request));
        for _ in 0..request.height {
            for x in 0..request.width {
                let alpha = if x < request.width / 2 { 0 } else { 255 };
                pixels.extend([200, 100, 50, alpha]);
            }
        }
        pixels
    }

    fn probe_field(dir: &Path, file: &Path, entries: &str) -> String {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", entries, "-of", "csv=p=0"])
            .arg(file)
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn decode_rgba(file: &Path) -> Vec<u8> {
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(file)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "format=rgba",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap()
            .stdout
    }

    #[test]
    fn frames_piped_through_the_real_encoder_come_back_as_prores_with_alpha() {
        if !have("ffmpeg") || !have("ffprobe") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let request = request(4);
        let open = spawn(dir.path(), Path::new("ffmpeg"), &request).unwrap();
        for _ in 0..4 {
            write_frame(&open.shared, &half_transparent(&request)).unwrap();
        }
        let part = open.part.clone();
        let baked = open.finish().unwrap();
        assert!(!part.exists(), "the part file is renamed away");
        let file = PathBuf::from(&baked.path);
        assert_eq!(file, baked_file(dir.path(), &request.key).unwrap());

        let shape = probe_field(
            dir.path(),
            &file,
            "stream=codec_name,width,height,pix_fmt,nb_read_frames",
        );
        let fields: Vec<&str> = shape.split(',').collect();
        assert_eq!(fields[0], "prores");
        assert!(fields[3].starts_with("yuva444p"), "alpha survives: {shape}");
        assert_eq!((fields[1], fields[2]), ("64", "36"));
        assert_eq!(fields[4], "4");

        let rgba = decode_rgba(&file);
        let at = |x: usize| &rgba[x * 4..x * 4 + 4];
        assert_eq!(at(2)[3], 0, "the left half is still transparent");
        assert_eq!(at(60)[3], 255, "the right half is still opaque");
        for (got, want) in at(60)[..3].iter().zip([200u8, 100, 50]) {
            assert!(got.abs_diff(want) <= 3, "colour kept: {:?}", at(60));
        }
    }

    #[test]
    fn a_bake_with_frames_missing_leaves_no_movie() {
        if !have("ffmpeg") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let request = request(3);
        let open = spawn(dir.path(), Path::new("ffmpeg"), &request).unwrap();
        write_frame(&open.shared, &half_transparent(&request)).unwrap();
        assert!(open.finish().is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "nothing is left behind: {left:?}");
    }

    #[test]
    fn a_wrong_sized_or_surplus_frame_is_refused_before_ffmpeg_sees_it() {
        if !have("ffmpeg") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let request = request(1);
        let open = spawn(dir.path(), Path::new("ffmpeg"), &request).unwrap();
        assert!(write_frame(&open.shared, &[0; 10]).is_err());
        write_frame(&open.shared, &half_transparent(&request)).unwrap();
        assert!(write_frame(&open.shared, &half_transparent(&request)).is_err());
        open.cancel();
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }
}
