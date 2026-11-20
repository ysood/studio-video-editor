//! Frame-server protocol for the pinned OCIO CPU renderer. Jobs use an anonymous
//! file for the request so long timelines never hit the OS argument size limit.
use super::render::{RenderError, RenderPlan};
use crate::color::{ColorOperation, LutSpace};
use crate::color_management::{ColorMatrix, ColorRange, ColorTransfer, InputProfile};
use crate::{Clip, Frame, MediaAsset, MediaKind};
use serde::Serialize;
use std::io::{self, Seek};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManagedFrames {
    pub width: u32,
    pub height: u32,
    pub frames: Frame,
    pub still: bool,
    pub scope: Option<std::path::PathBuf>,
    pub font: Option<std::path::PathBuf>,
    pub layers: Vec<Layer>,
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
    pub profile: LutSpace,
    pub clip: Clip,
}

pub(super) fn interpretation(
    media: &MediaAsset,
    clip: &Clip,
) -> Result<(LutSpace, String), RenderError> {
    let info = media.video.as_ref().ok_or_else(|| {
        RenderError::InvalidSettings(format!("{} has no video stream", media.name))
    })?;
    let color = info.color.unwrap_or_default();
    let declared = clip
        .color_nodes
        .iter()
        .find(|node| node.enabled)
        .and_then(|node| match node.operation {
            ColorOperation::Conversion { input, .. } => input,
            _ => None,
        });
    let profile = if let Some(space) = declared {
        space
    } else if let Some(profile) = color.input_override.or(color.detected()) {
        match profile {
            InputProfile::SrgbGraphic => LutSpace::SrgbGraphic,
            InputProfile::FinishedRec709 => LutSpace::FinishedRec709,
            InputProfile::ArriLogC4 => LutSpace::ArriLogC4,
            InputProfile::SonySLog3SGamut3 => LutSpace::SonySLog3SGamut3,
            InputProfile::SonySLog3SGamut3Cine => LutSpace::SonySLog3SGamut3Cine,
        }
    } else if color.transfer.is_some() || color.primaries.is_some() {
        let message = if matches!(color.transfer, Some(ColorTransfer::Hlg | ColorTransfer::Pq)) {
            "HDR source interpretation is required"
        } else {
            "choose a supported input color profile"
        };
        return Err(RenderError::InvalidSettings(format!(
            "{}: {message}",
            media.name
        )));
    } else if media.kind == MediaKind::Image {
        LutSpace::SrgbGraphic
    } else {
        LutSpace::FinishedRec709
    };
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
    Ok((
        profile,
        format!("in_color_matrix={matrix}:in_range={range}:out_range=pc"),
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

impl RenderPlan {
    pub fn command(&self, ffmpeg: &Path) -> io::Result<Command> {
        let mut command = self.frame_command(ffmpeg)?;
        isolated(&mut command);
        Ok(command)
    }

    fn frame_command(&self, ffmpeg: &Path) -> io::Result<Command> {
        let Some(frames) = &self.managed else {
            let mut command = Command::new(ffmpeg);
            command.args(&self.args).stdin(Stdio::null());
            return Ok(command);
        };
        let mut request = tempfile::tempfile()?;
        serde_json::to_writer(&mut request, &(frames, &self.args))?;
        request.rewind()?;
        if std::env::var_os("STUDIO_COLOR_PYTHON").is_none() {
            if let Some(worker) = BUNDLED_WORKER.get() {
                let mut command = Command::new(worker);
                command.arg(ffmpeg).stdin(request);
                return Ok(command);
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
        command
            .args(["-B", "-c", WORKER])
            .arg(ffmpeg)
            .stdin(request);
        Ok(command)
    }
}
