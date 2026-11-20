//! Pictures for the media bin's tiles: a strip of frames across a clip, made by FFmpeg.
//!
//! The webview's own video element only decodes what WebKit does, and a Sony camera's
//! 10 bit 4:2:2 HEVC (XAVC HS) is not among it, so its tiles stayed black. FFmpeg reads
//! every file the editor can, so the tile asks for its pictures here instead.
//!
//! Like peaks, a strip says nothing the file does not, so it is a cache beside them
//! keyed by the file's path and fingerprint, and never document data.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::state::AppState;
use studio_core::model::Fingerprint;
use studio_core::MediaId;

/// Frames along a strip: enough that scrubbing across a tile shows the clip moving,
/// few enough that a strip is a few tens of kilobytes.
pub const FRAMES: u32 = 12;
/// Size of one frame, the tile's 16:9 at about twice the size it is drawn, so it stays
/// sharp on a Retina display.
const WIDTH: u32 = 384;
const HEIGHT: u32 = 216;

/// A clip's frames side by side in one JPEG, as a URL an image can show.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Filmstrip {
    /// How many frames are across the picture, evenly spaced through the clip.
    pub frames: u32,
    pub url: String,
}

/// The strip for one video in the bin, made if it is not cached. None for anything
/// that is not a video.
#[tauri::command]
pub async fn media_filmstrip(
    media_id: MediaId,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CommandResult<Option<Filmstrip>> {
    let found = {
        let slot = state.session();
        let session = slot
            .as_ref()
            .ok_or_else(|| CommandError::new(ErrorCode::NoProject, "no project is open"))?;
        let asset = session.editor.project().media(media_id).ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "that media is not in the bin")
        })?;
        (asset.kind == studio_core::model::MediaKind::Video)
            .then(|| (asset.path.clone(), asset.fingerprint, asset.duration_us))
    };
    let Some((path, fingerprint, duration)) = found else {
        return Ok(None);
    };
    let seconds = duration.map_or(0.0, |us| us as f64 / 1_000_000.0);

    let cached = cache_dir(&app).map(|dir| file(&dir, &path, fingerprint));
    if let Some(jpeg) = cached.as_ref().and_then(|file| read_jpeg(file)) {
        return Ok(Some(encode(&jpeg)));
    }
    let ffmpeg = state.ffmpeg().ok_or_else(|| {
        CommandError::new(
            ErrorCode::Tool,
            "ffmpeg was not found. Install FFmpeg (brew install ffmpeg).",
        )
    })?;
    let jpeg =
        tauri::async_runtime::spawn_blocking(move || generate(&ffmpeg, Path::new(&path), seconds))
            .await
            .map_err(|_| CommandError::new(ErrorCode::Tool, "the decode thread panicked"))??;
    // A strip that cannot be cached is still in hand; it is only made again next time.
    if let Some(file) = cached {
        let partial = file.with_extension("part");
        if fs::write(&partial, &jpeg).is_ok() && fs::rename(&partial, &file).is_err() {
            let _ = fs::remove_file(&partial);
        }
    }
    Ok(Some(encode(&jpeg)))
}

fn encode(jpeg: &[u8]) -> Filmstrip {
    Filmstrip {
        frames: FRAMES,
        url: format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        ),
    }
}

/// Decode a strip. Only keyframes are asked for, and on a Mac they are decoded by the
/// hardware: a Sony clip's 4K 10 bit HEVC took seven to ten seconds a strip in
/// software and takes about one this way. A frame on the strip is the keyframe nearest
/// its place, which a tile cannot tell apart.
fn generate(ffmpeg: &Path, path: &Path, seconds: f64) -> CommandResult<Vec<u8>> {
    // Then every frame, for a file with too few keyframes to fill a strip; then in
    // software, for an FFmpeg without VideoToolbox or a file it will not take. Slower,
    // never wrong.
    draw(ffmpeg, path, seconds, true, true)
        .or_else(|_| draw(ffmpeg, path, seconds, true, false))
        .or_else(|_| draw(ffmpeg, path, seconds, false, false))
}

fn draw(
    ffmpeg: &Path,
    path: &Path,
    seconds: f64,
    hardware: bool,
    keyframes: bool,
) -> CommandResult<Vec<u8>> {
    // Frames at the middle of each of FRAMES equal stretches, so the first is a little
    // in and a fade from black still shows picture.
    let step = if seconds > 0.0 {
        seconds / f64::from(FRAMES)
    } else {
        1.0
    };
    // The picture is made small first, so everything after costs next to nothing. Then
    // the last keyframe is held to the end, so a strip whose last stretches have no
    // keyframe of their own repeat the one before rather than showing black.
    let filter = format!(
        "scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=increase,crop={WIDTH}:{HEIGHT},setsar=1,tpad=stop_mode=clone:stop_duration={hold:.6},fps=1/{step:.6}:start_time=0,tile={FRAMES}x1,scale=out_range=full,format=yuvj420p",
        hold = seconds.max(step) + step
    );
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-nostdin", "-v", "error"]);
    if hardware {
        command.args(["-hwaccel", "videotoolbox"]);
    }
    if keyframes {
        command.args(["-skip_frame", "nokey"]);
    }
    let output = command
        .args(["-ss", &format!("{:.6}", step / 2.0), "-i"])
        .arg(format!("file:{}", path.display()))
        .args(["-map", "0:v:0", "-an", "-vf", &filter])
        .args([
            "-frames:v",
            "1",
            "-q:v",
            "4",
            "-f",
            "image2pipe",
            "-c:v",
            "mjpeg",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    if !output.status.success() || !output.stdout.starts_with(&[0xff, 0xd8]) {
        // Sony's files make FFmpeg say "PPS changed between slices" for every frame;
        // the last line is the one that says why it stopped.
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(CommandError::new(
            ErrorCode::Tool,
            format!(
                "ffmpeg could not draw this file's frames: {}",
                said.lines().last().unwrap_or("").trim()
            ),
        ));
    }
    Ok(output.stdout)
}

fn cache_dir(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?.join("filmstrips");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Where one file's strip is cached: by its path, its fingerprint and the strip's
/// shape, so a replaced file or a new layout simply misses.
fn file(dir: &Path, path: &str, fingerprint: Fingerprint) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(path.as_bytes());
    hash.update(fingerprint.size_bytes.to_le_bytes());
    hash.update(fingerprint.modified_unix_ms.to_le_bytes());
    hash.update([FRAMES, WIDTH, HEIGHT].map(u32::to_le_bytes).concat());
    let digest = hash.finalize();
    let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{name}.jpg"))
}

/// A cached strip, if it is a JPEG at all.
fn read_jpeg(path: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(path).ok()?;
    bytes.starts_with(&[0xff, 0xd8]).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip from 10 bit 4:2:2 HEVC, the format the webview could not show, has the
    /// clip's picture in every frame. Once with a keyframe a second, as a camera writes,
    /// and once with one keyframe in the whole clip, too few to fill a strip from
    /// keyframes alone. Skipped without FFmpeg or its x265.
    #[test]
    fn a_ten_bit_hevc_clip_draws_a_strip_with_its_picture() {
        let Some(ffmpeg) = crate::tools::locate("ffmpeg") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        for keyint in [25, 250] {
            let clip = dir.path().join(format!("sony-{keyint}.mp4"));
            let made = Command::new(&ffmpeg)
                .args(["-hide_banner", "-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=c=0x808080:s=640x360:r=25:d=3")
                .args(["-c:v", "libx265", "-pix_fmt", "yuv422p10le", "-x265-params"])
                .arg(format!("log-level=none:keyint={keyint}"))
                .arg(&clip)
                .status()
                .unwrap();
            if !made.success() {
                return;
            }
            let jpeg = generate(&ffmpeg, &clip, 3.0).unwrap();
            assert!(jpeg.starts_with(&[0xff, 0xd8]), "a JPEG");
            let strip = dir.path().join("strip.jpg");
            fs::write(&strip, &jpeg).unwrap();
            // One grey pixel for each frame: every one is the clip's grey, not black.
            let read = Command::new(&ffmpeg)
                .args(["-hide_banner", "-v", "error", "-i"])
                .arg(&strip)
                .args(["-vf", &format!("scale={FRAMES}:1:flags=area,format=gray")])
                .args(["-f", "rawvideo", "-"])
                .output()
                .unwrap();
            assert_eq!(
                read.stdout.len(),
                FRAMES as usize,
                "one pixel for each frame"
            );
            for (frame, level) in read.stdout.iter().enumerate() {
                assert!(
                    (110..=145).contains(level),
                    "keyframe every {keyint}: frame {frame} is {level}, not the grey"
                );
            }
        }
    }

    #[test]
    fn the_cache_name_follows_the_file_and_its_fingerprint() {
        let dir = Path::new("/cache");
        let print = Fingerprint {
            size_bytes: 10,
            modified_unix_ms: 20,
        };
        let moved = Fingerprint {
            size_bytes: 10,
            modified_unix_ms: 21,
        };
        assert_eq!(file(dir, "/a.mp4", print), file(dir, "/a.mp4", print));
        assert_ne!(file(dir, "/a.mp4", print), file(dir, "/a.mp4", moved));
        assert_ne!(file(dir, "/a.mp4", print), file(dir, "/b.mp4", print));
    }
}
