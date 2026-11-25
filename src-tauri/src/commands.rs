//! IPC commands. Each one validates its input, calls into `studio-core`, and returns a
//! fresh [`Snapshot`]. Long work (probing, rendering, packaging) runs off the main thread.

use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::jobs;
use crate::menu;
use crate::preview;
use crate::state::{Document, Jobs, Session, Snapshot, Toolchain};
use crate::tools::{self, ToolsStatus};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::MutexGuard;
use std::thread;
use studio_core::export::render::{self, RenderSettings};
use studio_core::export::{fcp7, otio, package};
use studio_core::{
    persist, probe, EditCommand, EditReport, Editor, MediaAsset, Project, SequenceFormat,
    SequenceId,
};
use tauri::{AppHandle, Emitter, Manager, State};
use ts_rs::TS;

/// Imports above this count are probed in batches of this many parallel ffprobe runs.
const PROBE_PARALLELISM: usize = 4;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EditResponse {
    pub snapshot: Snapshot,
    pub report: EditReport,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportResponse {
    pub snapshot: Snapshot,
    pub report: EditReport,
    pub failed: Vec<ImportFailure>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportFailure {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum InterchangeFormat {
    Otio,
    Fcp7Xml,
}

/// Emitted as `job://progress` while a render or package job runs.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobProgress {
    pub kind: JobKind,
    /// 0.0 to 1.0.
    pub fraction: f64,
}

/// Emitted as `job://finished` when a job ends for any reason.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobFinished {
    pub kind: JobKind,
    pub ok: bool,
    pub cancelled: bool,
    pub output: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum JobKind {
    Render,
    Package,
}

pub const EVENT_PROGRESS: &str = "job://progress";
pub const EVENT_FINISHED: &str = "job://finished";
pub const EVENT_CHANGED: &str = "document://changed";

/// Who moved the document.
///
/// The window needs this to decide what to do about it. Its own edit it already knows
/// about; one made by something else is a reason to look again, and a reason to say so
/// rather than have the timeline change under the person watching it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Source {
    /// The window, by clicking or by the menu.
    App,
    /// Something driving the document through the tool catalogue.
    Agent,
}

/// That the document moved, and to where.
///
/// Deliberately without the document itself. Events go to every webview, the reply to
/// whoever asked already carries the new state, and a document of any size on every
/// edit would be a great deal of copying for something most listeners will ignore.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DocumentChanged {
    #[ts(type = "number")]
    pub revision: u64,
    /// How the change reads in the undo history, when there is one.
    pub label: Option<String>,
    pub source: Source,
}

/// Paths from the UI must be absolute; relative paths would resolve against whatever the
/// process working directory happens to be.
fn absolute(path: &str) -> CommandResult<PathBuf> {
    let path = PathBuf::from(path);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(CommandError::new(
            ErrorCode::BadPath,
            "path must be absolute",
        ))
    }
}

/// Let the webview's media elements read exactly the files the project uses.
pub(crate) fn allow_media(app: &AppHandle, project: &Project) {
    let scope = app.asset_protocol_scope();
    for media in &project.media {
        // A missing file cannot be allowed yet; it shows as offline in the UI.
        let _ = scope.allow_file(&media.path);
    }
}

/// Snapshot the session, release the lock, then bring the native menu up to date. The
/// order matters: menu updates run on the main thread, which may be waiting for the lock.
fn reply(app: &AppHandle, slot: MutexGuard<'_, Option<Session>>) -> CommandResult<Snapshot> {
    reply_as(app, slot, Source::App)
}

/// As `reply`, saying who moved the document.
///
/// Every command that changes anything ends here, which is why the change event is
/// emitted here too: one place, rather than one call per command and one forgotten.
pub(crate) fn reply_as(
    app: &AppHandle,
    slot: MutexGuard<'_, Option<Session>>,
    source: Source,
) -> CommandResult<Snapshot> {
    let snapshot = slot.as_ref().ok_or_else(no_project)?.snapshot();
    drop(slot);
    menu::refresh(app, Some(&snapshot));
    let _ = app.emit(
        EVENT_CHANGED,
        DocumentChanged {
            revision: snapshot.history.revision,
            label: snapshot.history.undo_label.clone(),
            source,
        },
    );
    Ok(snapshot)
}

/// Every command below this point needs a project to act on, and says so rather than
/// inventing one.
fn no_project() -> CommandError {
    CommandError::new(ErrorCode::NoProject, "no project is open")
}

/// Whether the native menu bar replaces the in-window File menu.
#[tauri::command]
pub fn native_menu_active(app: AppHandle) -> bool {
    menu::is_installed(&app)
}

#[tauri::command]
pub fn session_snapshot(document: State<'_, Document>) -> Option<Snapshot> {
    document.session().as_ref().map(Session::snapshot)
}

#[tauri::command]
pub fn tools_status() -> ToolsStatus {
    tools::status()
}

#[tauri::command]
pub fn project_new(
    name: String,
    format: SequenceFormat,
    app: AppHandle,
    document: State<'_, Document>,
) -> CommandResult<Snapshot> {
    let project = Project::new(name.trim(), format);
    project.validate().map_err(studio_core::EditError::from)?;
    let mut slot = document.session();
    crate::scenes::cancel_open(&app);
    *slot = Some(Session {
        editor: Editor::new(project),
        path: None,
        lock: None,
    });
    reply(&app, slot)
}

#[tauri::command]
pub fn project_open(
    path: String,
    app: AppHandle,
    document: State<'_, Document>,
) -> CommandResult<Snapshot> {
    let path = absolute(&path)?;
    let project = persist::load(&path)?;
    let mut slot = document.session();
    // The open project's claim goes first, so opening the same file again is not
    // refused by this app's own claim on it.
    //
    // The claim says where the catalogue is served, so a client refused this project
    // is told where to reach the window that has it rather than being left to wait.
    let lock = persist::ProjectLock::acquire_serving(
        &path,
        "Studio",
        crate::attach::socket_path(&app).as_deref(),
    )?;
    allow_media(&app, &project);
    crate::recents::record(&app, &path, &project.name);
    crate::scenes::cancel_open(&app);
    *slot = Some(Session {
        editor: Editor::opened(project),
        path: Some(path),
        lock: Some(lock),
    });
    reply(&app, slot)
}

/// Save to `path`, or to the current path when `path` is `None`.
#[tauri::command]
pub fn project_save(
    path: Option<String>,
    app: AppHandle,
    document: State<'_, Document>,
) -> CommandResult<Snapshot> {
    save_as(path, &app, &document, Source::App)
}

/// Save, for a caller that is not the person at the window.
///
/// `source` is what the window is told, and the only reason this is not the command
/// above: a client attached to the open project saves after every call that changed
/// something, and the window should hear that as the agent's doing, not as though
/// somebody had pressed the keys.
pub(crate) fn save_as(
    path: Option<String>,
    app: &AppHandle,
    document: &Document,
    source: Source,
) -> CommandResult<Snapshot> {
    let mut slot = document.session();
    let session = slot.as_mut().ok_or_else(no_project)?;
    let target = match path {
        Some(p) => absolute(&p)?,
        None => session
            .path
            .clone()
            .ok_or_else(|| CommandError::new(ErrorCode::NeedsPath, "choose where to save"))?,
    };
    // Saving somewhere new claims it first, and lets the old file go.
    if session.path.as_ref() != Some(&target) || session.lock.is_none() {
        session.lock = Some(persist::ProjectLock::acquire_serving(
            &target,
            "Studio",
            crate::attach::socket_path(app).as_deref(),
        )?);
    }
    persist::save(session.editor.project(), &target)?;
    session.editor.mark_saved();
    // Saving is also how a project first gets a home, and how it moves, so the list is
    // kept up to date here as well as on open.
    crate::recents::record(app, &target, &session.editor.project().name);
    session.path = Some(target);
    reply_as(app, slot, source)
}

/// Put the project away and go back to having none open.
///
/// Unsaved work is the UI's business: it asks before calling this, the way it already
/// does before opening another project.
#[tauri::command]
pub fn project_close(app: AppHandle, document: State<'_, Document>) {
    *document.session() = None;
    crate::scenes::cancel_open(&app);
    menu::refresh(&app, None);
}

/// The projects this machine has opened, newest first (see `recents`).
#[tauri::command]
pub fn recents_list(app: AppHandle) -> Vec<crate::recents::Recent> {
    crate::recents::list(&app)
}

/// Drop one project from the list. The file itself is untouched.
#[tauri::command]
pub fn recents_forget(path: String, app: AppHandle) {
    crate::recents::forget(&app, &path);
}

#[tauri::command]
pub fn edit(
    command: EditCommand,
    app: AppHandle,
    document: State<'_, Document>,
) -> CommandResult<EditResponse> {
    let mut slot = document.session();
    let report = slot
        .as_mut()
        .ok_or_else(no_project)?
        .editor
        .apply(&command)?;
    Ok(EditResponse {
        snapshot: reply(&app, slot)?,
        report,
    })
}

/// Several commands as one step: all of them, or none.
///
/// For a control that does one thing made of several edits, such as putting a whole
/// section of a panel back to its defaults. Applied to a copy and committed whole, the
/// way the assistant's batches are, so undo takes all of it back at once and a command
/// that is refused leaves nothing half done.
#[tauri::command]
pub fn edit_all(
    commands: Vec<EditCommand>,
    app: AppHandle,
    document: State<'_, Document>,
) -> CommandResult<Snapshot> {
    let mut slot = document.session();
    let session = slot.as_mut().ok_or_else(no_project)?;
    let mut scratch = session.editor.detached();
    for command in &commands {
        scratch.apply(command)?;
    }
    session
        .editor
        .commit(scratch.project().clone(), "Several changes")?;
    reply(&app, slot)
}

#[tauri::command]
pub fn undo(app: AppHandle, document: State<'_, Document>) -> CommandResult<Snapshot> {
    let mut slot = document.session();
    slot.as_mut().ok_or_else(no_project)?.editor.undo();
    reply(&app, slot)
}

#[tauri::command]
pub fn redo(app: AppHandle, document: State<'_, Document>) -> CommandResult<Snapshot> {
    let mut slot = document.session();
    slot.as_mut().ok_or_else(no_project)?.editor.redo();
    reply(&app, slot)
}

/// Probe files with ffprobe and add the usable ones to the bin. Files that fail are
/// reported individually so one bad file does not block the rest.
#[tauri::command]
pub async fn media_import(
    paths: Vec<String>,
    app: AppHandle,
    document: State<'_, Document>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<ImportResponse> {
    let ffprobe = toolchain.ffprobe().ok_or_else(|| {
        CommandError::new(
            ErrorCode::Tool,
            "ffprobe was not found. Install FFmpeg (brew install ffmpeg).",
        )
    })?;

    let mut assets = Vec::new();
    let mut failed = Vec::new();
    for batch in paths.chunks(PROBE_PARALLELISM) {
        let handles: Vec<_> = batch
            .iter()
            .cloned()
            .map(|path| {
                let ffprobe = ffprobe.clone();
                thread::spawn(move || (path.clone(), probe_file(&ffprobe, &path)))
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok((_, Ok(asset))) => assets.push(asset),
                Ok((path, Err(e))) => failed.push(ImportFailure {
                    path,
                    reason: e.message,
                }),
                Err(_) => failed.push(ImportFailure {
                    path: String::new(),
                    reason: "probe thread panicked".into(),
                }),
            }
        }
    }

    let mut slot = document.session();
    let session = slot.as_mut().ok_or_else(no_project)?;
    let report = if assets.is_empty() {
        EditReport::default()
    } else {
        session.editor.apply(&EditCommand::ImportMedia { assets })?
    };
    allow_media(&app, session.editor.project());
    Ok(ImportResponse {
        snapshot: reply(&app, slot)?,
        report,
        failed,
    })
}

pub(crate) fn probe_file(ffprobe: &Path, path: &str) -> CommandResult<MediaAsset> {
    let path = absolute(path)?;
    if !path.is_file() {
        return Err(CommandError::new(ErrorCode::BadPath, "not a file"));
    }
    let output = Command::new(ffprobe)
        .args(probe::FFPROBE_ARGS)
        .arg(format!("file:{}", path.display()))
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(CommandError::new(
            ErrorCode::Probe,
            "not a media file FFmpeg can read",
        ));
    }
    let json = String::from_utf8_lossy(&output.stdout);
    Ok(probe::parse(&json, &path, probe::fingerprint(&path)?)?)
}

#[tauri::command]
pub fn export_interchange(
    sequence_id: SequenceId,
    format: InterchangeFormat,
    path: String,
    document: State<'_, Document>,
) -> CommandResult<()> {
    let path = absolute(&path)?;
    let text = {
        let slot = document.session();
        let project = slot.as_ref().ok_or_else(no_project)?.editor.project();
        project.sequence(sequence_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "that sequence is not in the project")
        })?;
        // The file names the baked movies of 3D layers, as it names any media.
        let project = crate::scenes::exportable(project, sequence_id)?;
        let sequence = project
            .sequence(sequence_id)
            .expect("baking keeps sequences");
        match format {
            InterchangeFormat::Otio => otio::export(&project, sequence),
            InterchangeFormat::Fcp7Xml => fcp7::export(&project, sequence),
        }
    };
    std::fs::write(path, text)?;
    Ok(())
}

#[tauri::command]
pub fn export_package(
    sequence_id: SequenceId,
    folder: String,
    app: AppHandle,
    document: State<'_, Document>,
    job: State<'_, Jobs>,
) -> CommandResult<()> {
    let root = absolute(&folder)?;
    let project = document
        .session()
        .as_ref()
        .ok_or_else(no_project)?
        .editor
        .project()
        .clone();
    project.sequence(sequence_id).ok_or_else(|| {
        CommandError::new(ErrorCode::NotFound, "that sequence is not in the project")
    })?;
    // The package carries the baked movies, which are the media of a 3D layer.
    let project = crate::scenes::exportable(&project, sequence_id)?;
    let sequence = project
        .sequence(sequence_id)
        .expect("baking keeps sequences");
    let plan = package::plan(&project, sequence, &root);
    jobs::start_package(&app, &job, project, plan)
}

#[tauri::command]
pub fn render_start(
    sequence_id: SequenceId,
    path: String,
    settings: RenderSettings,
    app: AppHandle,
    document: State<'_, Document>,
    job: State<'_, Jobs>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<()> {
    let output = absolute(&path)?;
    let plan = {
        let slot = document.session();
        let project = slot.as_ref().ok_or_else(no_project)?.editor.project();
        project.sequence(sequence_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "that sequence is not in the project")
        })?;
        let project = crate::scenes::exportable(project, sequence_id)?;
        let sequence = project
            .sequence(sequence_id)
            .expect("baking keeps sequences");
        render::plan(&project, sequence, &settings, &output)?
    };
    jobs::start_render(&app, &job, &toolchain, plan, output)
}

/// Start making a proxy of one media file and name it as that media's proxy.
///
/// The same two steps the assistant's `media.make_proxy` takes, for the bin's own
/// menu: a pane is not subject to which tools the assistant has switched on.
#[tauri::command]
pub fn media_make_proxy(
    media_id: studio_core::ids::MediaId,
    path: String,
    app: AppHandle,
    document: State<'_, Document>,
    job: State<'_, Jobs>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<Snapshot> {
    let output = absolute(&path)?;
    let plan = {
        let slot = document.session();
        let project = slot.as_ref().ok_or_else(no_project)?.editor.project();
        let media = project.media(media_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "that media is not in the project")
        })?;
        let rate = project.first_sequence().format.frame_rate;
        render::proxy_plan(media, rate, &output)?
    };
    jobs::start_render(&app, &job, &toolchain, plan, output.clone())?;
    let mut slot = document.session();
    slot.as_mut()
        .ok_or_else(no_project)?
        .editor
        .apply(&EditCommand::SetMediaProxy {
            media_id,
            path: Some(output.display().to_string()),
        })?;
    reply(&app, slot)
}

#[tauri::command]
pub fn render_cancel(job: State<'_, Jobs>) {
    jobs::cancel(&job);
}

/// Position the native preview surface over the viewer's matte (ADR-0003). The rect
/// arrives in CSS pixels with a top left origin, straight from `getBoundingClientRect`.
#[tauri::command]
pub fn viewer_set_rect(window: tauri::WebviewWindow, x: f64, y: f64, width: f64, height: f64) {
    preview::engine().set_rect(
        &window,
        preview::Rect {
            x,
            y,
            width,
            height,
        },
    );
}

/// Rebuild the preview composition from the sequence that is open. Called after any edit
/// that changes what plays, and when the open sequence changes; the composition is
/// derived, never a source of truth.
///
/// A sequence that has since been deleted leaves the picture alone rather than clearing
/// it, because the UI resyncs with the sequence it falls back to.
#[tauri::command(async)]
pub fn viewer_sync(
    review_key: Option<String>,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
    sequence_id: SequenceId,
    frame: i64,
) {
    let app = window.app_handle().clone();
    // A copy, so the session is not held while the bakes are looked up. A 3D layer with
    // no bake yet is simply not in the picture; the window syncs again when it lands.
    let Some(project) = document
        .session()
        .as_ref()
        .map(|session| session.editor.project().clone())
    else {
        return;
    };
    let project = crate::scenes::resolved(&project).project;
    let Some((segments, canvas, at_us)) = project.sequence(sequence_id).map(|sequence| {
        (
            preview::segments(&project, sequence),
            preview::Canvas::of(sequence),
            sequence.format.frame_rate.frames_to_micros(frame),
        )
    }) else {
        return;
    };
    let review = review_key
        .as_deref()
        .and_then(|key| crate::review::path(&app, key));
    preview::engine().show(
        &window,
        &app,
        preview::Shown {
            segments,
            canvas,
            at_us,
            review,
        },
    );
}

/// Where the viewer should draw the handles, in the surface's own coordinates with y
/// measured from the bottom. The web layer converts, because it is the side that knows
/// the stage's size (ADR-0006).
#[derive(Debug, Clone, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerOverlay {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// `a`, `b`, `c`, `d`, `tx`, `ty` of the clip's transform.
    pub transform: [f64; 6],
    /// The corners of the clip's drawn mask, each as a share of the box's width and
    /// height from its top left. Empty when it has none.
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
}

/// The handles' box, or `None` to take them away. Called whenever the selection or the
/// transform changes, and while a drag previews where the clip is going.
#[tauri::command]
pub fn viewer_set_overlay(window: tauri::WebviewWindow, overlay: Option<ViewerOverlay>) {
    preview::engine().set_overlay(
        &window,
        overlay.map(|o| preview::Overlay {
            x: o.x,
            y: o.y,
            width: o.width,
            height: o.height,
            transform: o.transform,
            points: o.points,
        }),
    );
}

#[derive(serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct ScopeTrace {
    size: usize,
    traces: Vec<Vec<u8>>,
    histograms: std::collections::HashMap<String, Vec<Vec<u8>>>,
}

/// What else a paused frame is asked for besides the picture.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameOptions {
    /// A clip to render with its grade switched off, to compare against.
    bypass_clip: Option<studio_core::ClipId>,
    /// Whether to measure the frame's scopes.
    scopes: bool,
    /// Whether to lay the frame over the picture. False when the player already shows
    /// it and only the scopes are wanted.
    show: bool,
}

impl Default for FrameOptions {
    fn default() -> Self {
        Self {
            bypass_clip: None,
            scopes: false,
            show: true,
        }
    }
}

#[derive(serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct ExactFrame {
    shown: bool,
    scopes: Option<ScopeTrace>,
}

/// Show one frame of a sequence in the viewer exactly as the export would draw it, or
/// with no sequence go back to the player's own picture.
///
/// The player shows where a clip is and how it fades, and none of its effects. While
/// the playhead rests on a frame that has any, this renders that one frame through the
/// export's own graph and lays it over the picture, so a title can be placed and a
/// mask judged by looking. Playing takes it away again. `token` rises with every
/// request; one that is no longer the newest by the time its frame is ready is dropped.
#[tauri::command(async)]
pub fn viewer_exact_frame(
    sequence_id: Option<SequenceId>,
    frame: i64,
    token: u64,
    options: Option<FrameOptions>,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<ExactFrame> {
    let FrameOptions {
        bypass_clip,
        scopes,
        show,
    } = options.unwrap_or_default();
    let scopes = Some(scopes);
    // False when the frame is wanted for its scopes and the player already shows it.
    let lay = show;
    preview::stills().note(token);
    let put = |file: Option<tempfile::TempPath>| {
        preview::engine().set_still(
            &window,
            token,
            file.as_deref().map(|path| path.display().to_string()),
        );
    };
    let Some(sequence_id) = sequence_id else {
        put(None);
        return Ok(ExactFrame {
            shown: false,
            scopes: None,
        });
    };
    // A copy, so the session is not held for as long as FFmpeg takes.
    let mut project = {
        let slot = document.session();
        let document = slot.as_ref().ok_or_else(no_project)?.editor.project();
        crate::scenes::resolved(document).project
    };
    if let Some(clip_id) = bypass_clip {
        if let Some(clip) = project
            .sequence_mut(sequence_id)
            .into_iter()
            .flat_map(|s| &mut s.tracks)
            .flat_map(|t| &mut t.clips)
            .find(|c| c.id == clip_id)
        {
            clip.color_nodes.retain(|node| {
                matches!(
                    node.operation,
                    studio_core::color::ColorOperation::Conversion { .. }
                )
            });
        }
    }
    let sequence = project.sequence(sequence_id).ok_or_else(|| {
        CommandError::new(ErrorCode::NotFound, "that sequence is not in the project")
    })?;
    let folder = window
        .app_handle()
        .path()
        .app_cache_dir()
        .map_err(|e| CommandError::new(ErrorCode::Io, e.to_string()))?;
    std::fs::create_dir_all(&folder)
        .map_err(|e| CommandError::new(ErrorCode::Io, e.to_string()))?;
    // A name of its own for each request: the layer reads the file when it is told
    // to, and a file being rewritten under it would be read half written.
    let path = tempfile::Builder::new()
        .prefix("viewer-frame-")
        .suffix(if sequence.timeline_color.is_some() {
            ".png"
        } else {
            ".jpg"
        })
        .tempfile_in(folder)
        .map_err(|e| CommandError::new(ErrorCode::Io, e.to_string()))?
        .into_temp_path();
    let mut plan = render::still_render_plan(&project, sequence, frame, &path)?;
    let sequence_managed = sequence.timeline_color.is_some();
    let scope_file = if scopes == Some(true) && plan.managed.is_some() {
        Some(tempfile::NamedTempFile::new()?)
    } else {
        None
    };
    if let Some(frames) = plan.managed.as_mut() {
        frames.scope = scope_file.as_ref().map(|f| f.path().to_owned());
    }
    let ffmpeg = toolchain
        .ffmpeg()
        .ok_or_else(|| CommandError::new(ErrorCode::Io, "ffmpeg was not found"))?;
    let ran = studio_agent::host::run_current(
        &mut plan.command(&ffmpeg)?,
        studio_agent::host::SHORT_JOB_LIMIT,
        || preview::stills().is(token),
    );
    if !matches!(ran, Ok((true, _))) || !preview::stills().is(token) {
        return Ok(ExactFrame {
            shown: false,
            scopes: None,
        });
    }
    // The frame server writes scopes as it draws. A frame FFmpeg drew from a table
    // leaves that file empty, and its scopes are read off the picture it wrote.
    let scopes = scope_file
        .and_then(|file| serde_json::from_reader(file).ok())
        .or_else(|| {
            let wanted = scopes == Some(true) && sequence_managed;
            wanted.then(|| scopes_of_image(&ffmpeg, &path)).flatten()
        });
    if lay {
        put(Some(path));
    }
    Ok(ExactFrame {
        shown: true,
        scopes,
    })
}

/// The scopes of an image FFmpeg wrote, read back small: the scope's grid is 96 cells
/// a side, so a picture of 512 by 256 has more samples than it can show.
fn scopes_of_image(ffmpeg: &std::path::Path, image: &std::path::Path) -> Option<ScopeTrace> {
    let (width, height) = (512usize, 256usize);
    let out = std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-v", "error", "-i"])
        .arg(image)
        .args([
            "-vf",
            &format!("scale={width}:{height}:flags=area,format=rgb24"),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(())?;
    let traces = studio_core::scopes::traces(&out.stdout, width, height)?;
    Some(ScopeTrace {
        size: studio_core::scopes::SIZE,
        traces,
        histograms: Default::default(),
    })
}

/// Show a clip's grade as it would be with these nodes, without writing them to the
/// document: what a slider calls while it is being dragged, so the picture follows
/// the hand and the document hears once, when it is let go.
#[tauri::command(async)]
pub fn viewer_draft_table(
    sequence_id: SequenceId,
    clip_id: studio_core::ClipId,
    nodes: Vec<studio_core::color::ColorNode>,
    frame: Option<i64>,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<Option<ScopeTrace>> {
    let asked = preview::tables().next();
    let project = {
        let slot = document.session();
        let document = slot.as_ref().ok_or_else(no_project)?.editor.project();
        crate::scenes::resolved(document).project
    };
    let Some(sequence) = project.sequence(sequence_id) else {
        return Ok(None);
    };
    let table = studio_core::export::managed::draft_cube(&project, sequence, clip_id, nodes)?;
    // The scopes of the same draft, from the same table, when the frame is given: they
    // follow the drag as the picture does.
    let scopes = match (frame, toolchain.ffmpeg()) {
        (Some(frame), Some(ffmpeg)) => {
            match studio_core::export::managed::source_at(&project, sequence, frame)? {
                Some(source) if source.clip == clip_id => table_scopes(
                    &ffmpeg,
                    &source,
                    // The frame the player is already showing, where it is this one.
                    preview::engine()
                        .frame(&window)
                        .filter(|shot| is_frame(shot, sequence, frame)),
                    table
                        .as_ref()
                        .map(|(size, values)| (*size as usize, values.as_slice())),
                ),
                _ => None,
            }
        }
        _ => None,
    };
    match table {
        Some((size, values)) => {
            let size = size as usize;
            preview::engine().set_table(&window, asked, preview::Table::Draft { size, values });
        }
        None => preview::engine().set_table(&window, asked, preview::Table::File(None)),
    }
    Ok(scopes)
}

/// The size the picture is read back at for its scopes: more samples than a scope's
/// 96 columns can show, and quick to read and to take through a table.
const SCOPE_SAMPLE: (usize, usize) = (512, 256);

/// The source frame last read back, as 16 bit RGB. Dragging a grade asks for the scopes
/// of one frame many times; reading it from the file is the slow part, and is done once.
static SCOPE_SOURCE: std::sync::Mutex<Option<ReadBack>> = std::sync::Mutex::new(None);

/// A source frame read back: which file, how far in, decoded how, and its pixels.
struct ReadBack {
    path: String,
    micros: i64,
    decoding: String,
    pixels: Vec<u16>,
}

/// The picture at a frame, read small from its file and decoded as its table expects.
fn scope_source(
    ffmpeg: &std::path::Path,
    source: &studio_core::export::managed::SourceFrame,
) -> Option<Vec<u16>> {
    let mut cached = SCOPE_SOURCE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(read) = cached.as_ref() {
        if read.path == source.path
            && read.micros == source.micros
            && read.decoding == source.decoding
        {
            return Some(read.pixels.clone());
        }
    }
    let (width, height) = SCOPE_SAMPLE;
    let out = std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-v", "error", "-ss"])
        .arg(format!("{:.6}", source.micros as f64 / 1_000_000.0))
        .arg("-i")
        .arg(format!("file:{}", source.path))
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!(
                "scale={width}:{height}:flags=area:{},format=rgb48le",
                source.decoding
            ),
            "-f",
            "rawvideo",
            "-",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() != width * height * 6 {
        return None;
    }
    let pixels: Vec<u16> = out
        .stdout
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    *cached = Some(ReadBack {
        path: source.path.clone(),
        micros: source.micros,
        decoding: source.decoding.clone(),
        pixels: pixels.clone(),
    });
    Some(pixels)
}

/// The scopes of the picture at a frame as a table makes it: the source frame read
/// back small, taken through the table in memory. Milliseconds once the frame has
/// been read, so they can follow a grade being dragged as the picture does.
fn table_scopes(
    ffmpeg: &std::path::Path,
    source: &studio_core::export::managed::SourceFrame,
    shot: Option<preview::PlayerFrame>,
    table: Option<(usize, &[f32])>,
) -> Option<ScopeTrace> {
    // The player's own frame when it has this one; the file read again when not.
    let (pixels, (width, height)) = match shot {
        Some(shot) => (shot.rgb, (shot.width, shot.height)),
        None => (scope_source(ffmpeg, source)?, SCOPE_SAMPLE),
    };
    let signal = crate::pictures::graded(&pixels, table);
    Some(ScopeTrace {
        size: studio_core::scopes::SIZE,
        traces: studio_core::scopes::signal_traces(&signal, width, height)?,
        histograms: Default::default(),
    })
}

/// Whether a frame read back from the player is the one at a frame of a sequence, and
/// not the one from before a seek that is still landing.
fn is_frame(shot: &preview::PlayerFrame, sequence: &studio_core::Sequence, frame: i64) -> bool {
    let rate = sequence.format.frame_rate;
    let slack = rate.frames_to_micros(3) / 2;
    (shot.shown_us - rate.frames_to_micros(frame)).abs() <= slack
}

/// The scopes of the picture the player is showing: the frame it has already decoded,
/// read back small, through the colour table the picture is wearing. So the scopes
/// measure what is on screen, and cost a copy of a small frame where reading the file
/// again cost a second or more on a long-GOP camera file.
///
/// `frame` is the frame the picture should be at when it is at rest, and None while it
/// plays. None is returned while the player has not got there yet; ask again.
#[tauri::command(async)]
pub fn viewer_scopes(
    sequence_id: SequenceId,
    frame: Option<i64>,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
) -> CommandResult<Option<ScopeTrace>> {
    let Some(shot) = preview::engine().frame(&window) else {
        return Ok(None);
    };
    if let Some(frame) = frame {
        let slot = document.session();
        let project = slot.as_ref().ok_or_else(no_project)?.editor.project();
        match project.sequence(sequence_id) {
            Some(sequence) if is_frame(&shot, sequence, frame) => {}
            _ => return Ok(None),
        }
    }
    let table = shot.table.as_deref();
    let signal = crate::pictures::graded(
        &shot.rgb,
        table.map(|(size, values)| (*size, values.as_slice())),
    );
    Ok(
        studio_core::scopes::signal_traces(&signal, shot.width, shot.height).map(|traces| {
            ScopeTrace {
                size: studio_core::scopes::SIZE,
                traces,
                histograms: Default::default(),
            }
        }),
    )
}

/// A small picture of a clip after each of its nodes, for the node graph.
#[derive(serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NodeThumbs {
    pub width: usize,
    pub height: usize,
    /// One picture a node, in order: RGBA bytes as base64, ready for a canvas. Empty
    /// for a node whose picture could not be made.
    pub pictures: Vec<String>,
}

/// How much smaller than the scopes' sample a node's picture is, each way.
const THUMB_STEP: usize = 4;

/// The picture at a frame after each of a clip's nodes: the frame the scopes already
/// read back small, through a table made for the nodes up to each one. The frame is
/// read once and shared with the scopes, and a table is a few milliseconds from the
/// worker kept running for drafts, so a chain's pictures cost about what its scopes do.
/// None where the clip is not the whole picture at that frame.
#[tauri::command(async)]
pub fn viewer_node_thumbs(
    sequence_id: SequenceId,
    clip_id: studio_core::ClipId,
    frame: i64,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
    toolchain: State<'_, Toolchain>,
) -> CommandResult<Option<NodeThumbs>> {
    let project = {
        let slot = document.session();
        let document = slot.as_ref().ok_or_else(no_project)?.editor.project();
        crate::scenes::resolved(document).project
    };
    let Some(sequence) = project.sequence(sequence_id) else {
        return Ok(None);
    };
    let Some(source) = studio_core::export::managed::source_at(&project, sequence, frame)? else {
        return Ok(None);
    };
    let (Some(ffmpeg), true) = (toolchain.ffmpeg(), source.clip == clip_id) else {
        return Ok(None);
    };
    let nodes = sequence
        .clips()
        .find(|(_, clip)| clip.id == clip_id)
        .map(|(_, clip)| clip.color_nodes.clone())
        .unwrap_or_default();
    // The frame the player has already decoded, where it is at this frame; the file is
    // only read again when it is not, which is the slow way.
    let pixels = match preview::engine()
        .frame(&window)
        .filter(|shot| is_frame(shot, sequence, frame) && (shot.width, shot.height) == SCOPE_SAMPLE)
    {
        Some(shot) => shot.rgb,
        None => match scope_source(&ffmpeg, &source) {
            Some(pixels) => pixels,
            None => return Ok(None),
        },
    };
    let (wide, tall) = SCOPE_SAMPLE;
    let (small, width, height) = crate::pictures::sampled(&pixels, wide, tall, THUMB_STEP);
    let mut pictures: Vec<String> = Vec::with_capacity(nodes.len());
    for (index, node) in nodes.iter().enumerate() {
        // A node that is switched off changes nothing: its picture is the one before.
        if let (false, Some(before)) = (node.enabled, pictures.last()) {
            pictures.push(before.clone());
            continue;
        }
        let chain = nodes[..=index].to_vec();
        // A node that cannot be drawn (a LUT whose file has gone) has no picture, and
        // neither has anything after it.
        let Ok(table) =
            studio_core::export::managed::draft_cube(&project, sequence, clip_id, chain)
        else {
            break;
        };
        let table = table
            .as_ref()
            .map(|(size, values)| (*size as usize, values.as_slice()));
        pictures.push(crate::pictures::drawable(&crate::pictures::graded(
            &small, table,
        )));
    }
    pictures.resize(nodes.len(), String::new());
    Ok(Some(NodeThumbs {
        width,
        height,
        pictures,
    }))
}

/// Lay the colour table of the clip under a frame over the player's picture, so a
/// managed sequence is seen graded while it plays. `live` is false when the player is
/// showing something already graded, or more than the one clip, and the table comes off.
///
/// Called as the playhead moves, so the table is only changed when it is a different
/// one, and one that is overtaken while it was being made is not laid.
#[tauri::command(async)]
pub fn viewer_table(
    sequence_id: SequenceId,
    frame: i64,
    live: bool,
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
) -> CommandResult<bool> {
    let asked = preview::tables().next();
    let table = if live {
        let project = {
            let slot = document.session();
            let document = slot.as_ref().ok_or_else(no_project)?.editor.project();
            crate::scenes::resolved(document).project
        };
        match project.sequence(sequence_id) {
            Some(sequence) => {
                let table = studio_core::export::managed::table_at(&project, sequence, frame);
                // The rest of the sequence's tables, so the next clip's is there by
                // the time the playhead reaches it. Best effort: one that cannot be
                // made says so when its clip is the one asked for.
                let _ = studio_core::export::managed::prepare_tables(&project, sequence);
                // And the worker a drag of the grade will ask, started now.
                if sequence.timeline_color.is_some() {
                    studio_core::export::managed::warm_drafts();
                }
                table
            }
            None => Ok(None),
        }
    } else {
        Ok(None)
    };
    // A clip whose table cannot be made must not go on wearing the last clip's: the
    // table comes off, and then the reason is given.
    let (table, failed) = match table {
        Ok(table) => (table, None),
        Err(error) => (None, Some(error)),
    };
    let shown = table.is_some();
    preview::engine().set_table(&window, asked, preview::Table::File(table));
    match failed {
        Some(error) => Err(error.into()),
        None => Ok(shown),
    }
}

/// The font families a title can be set in: what is installed on this machine.
#[tauri::command(async)]
pub fn font_families(app: AppHandle) -> Vec<String> {
    preview::engine().font_families(&app)
}

/// What a video in the bin is taken to have been shot in: the colour space and gamma
/// a clip of it starts its first transform from. The document knows this, since a file
/// is read for its camera's own metadata (Sony's NonRealTimeMeta) when it is probed;
/// a file brought in before the document carried that is read here instead.
#[tauri::command(async)]
pub fn media_source_encoding(
    media_id: studio_core::MediaId,
    document: State<'_, Document>,
) -> CommandResult<studio_core::color_management::Encoding> {
    let (path, color) = {
        let slot = document.session();
        let session = slot
            .as_ref()
            .ok_or_else(|| CommandError::new(ErrorCode::NoProject, "no project is open"))?;
        let media = session.editor.project().media(media_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "that media is not in the bin")
        })?;
        (
            media.path.clone(),
            media.video.as_ref().and_then(|video| video.color),
        )
    };
    if let Some(profile) = color.and_then(|color| color.profile()) {
        return Ok(studio_core::color_management::source_of(Some(profile)));
    }
    Ok(studio_core::color_management::source_of(
        studio_core::color_management::camera_profile(std::path::Path::new(&path)),
    ))
}

/// Fingerprint a LUT selected by the file picker so relinking can verify its contents.
#[tauri::command(async)]
pub fn lut_digest(path: String) -> CommandResult<String> {
    use sha2::{Digest, Sha256};
    if !studio_core::effect::lut_path_ok(&path) || path.chars().any(char::is_control) {
        return Err(CommandError::new(
            ErrorCode::BadPath,
            "choose a .cube or .3dl LUT file",
        ));
    }
    let mut file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(CommandError::new(
            ErrorCode::BadPath,
            "choose a regular LUT file",
        ));
    }
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}

/// A pointer event as the web layer reads it.
pub(crate) fn pointer(pointer: preview::Pointer) -> ViewerPointer {
    ViewerPointer {
        phase: pointer.phase.name().to_string(),
        x: pointer.x,
        y: pointer.y,
        shift: pointer.shift,
    }
}

/// What the mouse did over the picture, for the web layer to interpret.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerPointer {
    /// `down`, `moved` or `up`.
    pub phase: String,
    pub x: f64,
    pub y: f64,
    pub shift: bool,
}

/// Hide or show the native preview surface. The web layer asks for this when it draws
/// something over the viewer, because the surface would otherwise cover it (ADR-0003).
#[tauri::command]
pub fn viewer_set_hidden(window: tauri::WebviewWindow, hidden: bool) {
    preview::engine().set_hidden(&window, hidden);
}

#[tauri::command]
pub fn viewer_play(window: tauri::WebviewWindow) {
    preview::engine().play(&window);
}

#[tauri::command]
pub fn viewer_pause(window: tauri::WebviewWindow) {
    preview::engine().pause(&window);
}

/// Seek the preview to a frame of the sequence that is open. The frame is converted here
/// so the surface never needs to know the sequence rate.
#[tauri::command]
pub fn viewer_seek(
    window: tauri::WebviewWindow,
    document: State<'_, Document>,
    sequence_id: SequenceId,
    frame: i64,
) {
    let Some(micros) = ({
        let slot = document.session();
        slot.as_ref().and_then(|session| {
            session
                .editor
                .project()
                .sequence(sequence_id)
                .map(|s| s.format.frame_rate.frames_to_micros(frame))
        })
    }) else {
        return;
    };
    preview::engine().seek(&window, micros);
}
