//! Rendered all-intra review media. A completed cache entry is immutable and only
//! becomes visible after its encoder closes the movie.
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::state::{Document, Toolchain};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use studio_core::color::ColorOperation;
use studio_core::export::render::{self, Quality, RenderSettings, VideoCodec};
use studio_core::{Project, Sequence, SequenceId};
use tauri::{Manager, State};

static REQUEST: AtomicU64 = AtomicU64::new(0);

fn folder(app: &tauri::AppHandle) -> CommandResult<PathBuf> {
    app.path()
        .app_cache_dir()
        .map(|dir| dir.join("graded-review-v1"))
        .map_err(|e| CommandError::new(ErrorCode::Io, e.to_string()))
}

fn key(project: &Project, sequence: &Sequence) -> CommandResult<String> {
    let mut hash = Sha256::new();
    hash.update(include_bytes!(
        "../../crates/studio-core/src/export/managed/processor.py"
    ));
    hash.update(include_bytes!(
        "../../crates/studio-core/src/export/managed/worker.py"
    ));
    hash.update(include_bytes!(
        "../../crates/studio-core/src/export/managed/composite.py"
    ));
    hash.update(serde_json::to_vec(sequence).expect("document serializes"));
    let used: std::collections::HashSet<_> = sequence
        .clips()
        .filter_map(|(_, clip)| clip.source.media_id())
        .collect();
    for media in project
        .media
        .iter()
        .filter(|media| used.contains(&media.id))
    {
        hash.update(serde_json::to_vec(media).expect("document serializes"));
        hash.update(
            serde_json::to_vec(&studio_core::probe::fingerprint(Path::new(&media.path))?)
                .expect("fingerprint serializes"),
        );
    }
    for (_, clip) in sequence.clips() {
        for node in clip.color_nodes.iter().filter(|node| node.enabled) {
            if let ColorOperation::Look {
                file: Some(file), ..
            } = &node.operation
            {
                let (path, sha256) = (&file.path, &file.sha256);
                if crate::commands::lut_digest(path.clone())? != *sha256 {
                    return Err(CommandError::new(
                        ErrorCode::Tool,
                        format!("LUT contents changed: {path}"),
                    ));
                }
            }
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn path(app: &tauri::AppHandle, key: &str) -> Option<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let file = folder(app).ok()?.join(format!("{key}.mp4"));
    file.is_file().then_some(file)
}

fn trim_cache(dir: &Path, keep: &Path) -> std::io::Result<()> {
    const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
    let mut movies = Vec::new();
    let mut bytes = 0u64;
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if !path
            .file_stem()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.len() == 64 && n.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        if let Ok(metadata) = entry.metadata() {
            bytes = bytes.saturating_add(metadata.len());
            if path != keep {
                movies.push((metadata.modified().ok(), path, metadata.len()));
            }
        }
    }
    movies.sort_by_key(|(time, _, _)| *time);
    for (_, path, size) in movies {
        if bytes <= LIMIT {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            bytes = bytes.saturating_sub(size);
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn viewer_review(
    app: tauri::AppHandle,
    document: State<'_, Document>,
    toolchain: State<'_, Toolchain>,
    sequence_id: Option<SequenceId>,
    token: u64,
) -> CommandResult<Option<String>> {
    REQUEST.fetch_max(token, Ordering::SeqCst);
    let current = || REQUEST.load(Ordering::SeqCst) == token;
    let Some(id) = sequence_id.filter(|_| current()) else {
        return Ok(None);
    };
    let project = document
        .session()
        .as_ref()
        .map(|s| crate::scenes::resolved(s.editor.project()).project)
        .ok_or_else(|| CommandError::new(ErrorCode::NoProject, "no project is open"))?;
    let sequence = project
        .sequence(id)
        .ok_or_else(|| CommandError::new(ErrorCode::NotFound, "sequence was removed"))?;
    if sequence.timeline_color.is_none() || sequence.duration() == 0 {
        return Ok(None);
    }
    let key = key(&project, sequence)?;
    if path(&app, &key).is_some() {
        return Ok(Some(key));
    }
    let dir = folder(&app)?;
    std::fs::create_dir_all(&dir)?;
    let output = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(&dir)?
        .into_temp_path();
    let mut settings = RenderSettings::new(VideoCodec::H264);
    settings.quality = Quality::Draft;
    settings.keyframe_interval = Some(1);
    let mut sequence = sequence.clone();
    let scale = (540.0 / f64::from(sequence.format.height)).min(1.0);
    let size = |v: u32| ((f64::from(v) * scale / 2.0).round() as u32).max(1) * 2;
    sequence.format.width = size(sequence.format.width);
    sequence.format.height = size(sequence.format.height);
    let scale_offset = |v: &mut studio_core::Offset| {
        v.x = (f64::from(v.x) * scale).round() as i32;
        v.y = (f64::from(v.y) * scale).round() as i32;
    };
    for clip in sequence.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        for t in std::iter::once(&mut clip.transform)
            .chain(clip.keyframes.iter_mut().map(|k| &mut k.transform))
        {
            scale_offset(&mut t.position);
            scale_offset(&mut t.anchor);
        }
    }
    let plan = render::plan_picture(&project, &sequence, &settings, &output, true)?;
    let ffmpeg = toolchain
        .ffmpeg()
        .ok_or_else(|| CommandError::new(ErrorCode::Tool, "ffmpeg was not found"))?;
    let mut errors = tempfile::tempfile()?;
    let mut child = plan
        .command(&ffmpeg)?
        .stdout(Stdio::null())
        .stderr(errors.try_clone()?)
        .spawn()?;
    loop {
        if !current() {
            studio_core::export::managed::stop(&mut child);
            let _ = child.wait();
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                errors.rewind()?;
                let mut message = String::new();
                errors.take(4096).read_to_string(&mut message)?;
                return Err(CommandError::new(
                    ErrorCode::Tool,
                    format!("Review render failed: {message}"),
                ));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(65));
    }
    let completed = dir.join(format!("{key}.mp4"));
    output.persist(&completed).map_err(|e| e.error)?;
    let _ = trim_cache(&dir, &completed);
    Ok(Some(key))
}
