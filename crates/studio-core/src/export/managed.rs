//! The colour worker's protocol, for sequences graded with colour nodes. Jobs use an
//! anonymous file for the request so long timelines never hit the OS argument size
//! limit.
use super::render::{RenderError, RenderPlan};
use crate::color_management::{ColorMatrix, ColorRange, TimelineColor};
use crate::{Clip, Frame, MediaAsset};
use serde::Serialize;
use std::io::{self, Seek};
use std::path::Path;
use std::process::{Command, Stdio};

// The frame server's plumbing is here; what it is asked to do lives beside it: colour
// tables (named, made, found and pruned) and the worker kept running for drafts.
mod drafts;
mod tables;

#[cfg(feature = "testing")]
pub use drafts::crash_draft_worker;
pub use drafts::{draft_cube, warm_drafts};
pub(crate) use tables::bake_for;
use tables::bake_missing;
pub use tables::{prepare_tables, source_at, table_at, Bake, Encoding, SourceFrame};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManagedFrames {
    pub width: u32,
    pub height: u32,
    pub frames: Frame,
    pub still: bool,
    pub scope: Option<std::path::PathBuf>,
    pub font: Option<std::path::PathBuf>,
    pub layers: Vec<Layer>,
    /// Whether the worker draws every frame and pipes it to the encoder. False is the
    /// ordinary way: FFmpeg draws the frames and reads each clip's colour from a table.
    pub piped: bool,
    /// The tables FFmpeg's graph reads, to be made before it runs if they are not there.
    pub bakes: Vec<Bake>,
    /// What the frame server encodes each frame for, when it draws them.
    pub encoding: Encoding,
    /// The space the sequence is graded in, for the tools that have to know it.
    pub timeline: TimelineColor,
}

/// Whether the frame server draws managed sequences, as it did before tables. Kept as
/// the reference a table is checked against, and chosen from outside so that no
/// document or setting can make an export slow by accident.
pub fn reference() -> bool {
    std::env::var_os("STUDIO_COLOR_REFERENCE").is_some()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layer {
    pub decode: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub rotation: i32,
    pub at: Frame,
    pub length: Frame,
    pub into: Frame,
    pub held: Frame,
    pub clip: Clip,
}

/// How a file's values are decoded into the RGB numbers the chain starts from: its
/// YCbCr matrix and range undone, and nothing else. What those numbers mean (S-Log3,
/// Rec.709) is for the clip's first colour space transform to say, as in an unmanaged
/// DaVinci Resolve project.
pub(crate) fn decoding(media: &MediaAsset) -> Result<String, RenderError> {
    let info = media.video.as_ref().ok_or_else(|| {
        RenderError::InvalidSettings(format!("{} has no video stream", media.name))
    })?;
    let color = info.color.unwrap_or_default();
    let matrix = match color.matrix {
        Some(ColorMatrix::Bt2020Nc) => "bt2020",
        Some(ColorMatrix::Bt470Bg | ColorMatrix::Smpte170M) => "bt601",
        Some(ColorMatrix::Rgb) => "auto",
        Some(ColorMatrix::Other) => {
            return Err(RenderError::InvalidSettings(format!(
                "{} uses an unsupported YCbCr matrix",
                media.name
            )))
        }
        Some(ColorMatrix::Bt709) | None => "bt709",
    };
    let range = match color.range {
        Some(ColorRange::Full) => "pc",
        Some(ColorRange::Limited) => "tv",
        None => "auto",
        Some(ColorRange::Other) => {
            return Err(RenderError::InvalidSettings(format!(
                "{} uses an unsupported video range",
                media.name
            )))
        }
    };
    Ok(format!(
        "in_color_matrix={matrix}:in_range={range}:out_range=pc"
    ))
}

const WORKER: &str = concat!(
    include_str!("managed/processor.py"),
    "\n",
    include_str!("managed/composite.py"),
    "\n",
    include_str!("managed/worker.py"),
);

static BUNDLED_WORKER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// The desktop shell resolves its platform-specific resource directory at launch.
pub fn set_bundled_worker(resources: &Path) {
    let path = resources
        .join("color/studio-color")
        .join(format!("studio-color{}", std::env::consts::EXE_SUFFIX));
    if path.is_file() {
        let _ = BUNDLED_WORKER.set(path);
    }
}

/// Render cancellation owns the decoders and encoder started by the frame server.
pub fn isolated(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

pub fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
        if rustix::process::kill_process_group(pid, rustix::process::Signal::KILL).is_ok() {
            return;
        }
    }
    let _ = child.kill();
}

/// The worker, started the way this build can start it: the one bundled with the
/// application, or the development environment's Python given the worker's text.
fn worker() -> Command {
    if std::env::var_os("STUDIO_COLOR_PYTHON").is_none() {
        if let Some(worker) = BUNDLED_WORKER.get() {
            return Command::new(worker);
        }
    }
    let python = std::env::var_os("STUDIO_COLOR_PYTHON")
        .or_else(|| {
            if !cfg!(debug_assertions) {
                return None;
            }
            let local =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.toolchain/color/bin/python");
            local.is_file().then(|| local.into_os_string())
        })
        .unwrap_or_else(|| "python3".into());
    let mut command = Command::new(python);
    command.args(["-B", "-c", WORKER]);
    command
}

impl RenderPlan {
    pub fn command(&self, ffmpeg: &Path) -> io::Result<Command> {
        let mut command = self.frame_command(ffmpeg)?;
        isolated(&mut command);
        Ok(command)
    }

    fn frame_command(&self, ffmpeg: &Path) -> io::Result<Command> {
        let plain = || {
            let mut command = Command::new(ffmpeg);
            command.args(&self.args).stdin(Stdio::null());
            command
        };
        let Some(frames) = &self.managed else {
            return Ok(plain());
        };
        if !frames.piped {
            // FFmpeg is the process that runs, as for any other render, so progress
            // and cancelling are what they always were. The worker is needed only
            // for a grade that has not been seen before.
            bake_missing(&frames.bakes)?;
            return Ok(plain());
        }
        let mut request = tempfile::tempfile()?;
        serde_json::to_writer(&mut request, &(frames, &self.args))?;
        request.rewind()?;
        let mut command = worker();
        command.arg(ffmpeg).stdin(request);
        Ok(command)
    }
}
