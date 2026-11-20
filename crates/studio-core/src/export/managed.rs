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
    /// Whether the worker draws every frame and pipes it to the encoder. False is the
    /// ordinary way: FFmpeg draws the frames and reads each clip's colour from a table.
    pub piped: bool,
    /// The tables FFmpeg's graph reads, to be made before it runs if they are not there.
    pub bakes: Vec<Bake>,
}

/// One clip's whole colour path as a lookup table: from the values its file decodes
/// to, through its nodes, to the Rec. 709 picture the sequence delivers.
///
/// A grade is the same sum for every pixel of every frame of a clip, so it is worked
/// out once for a lattice of colours and looked up for the rest. That is what lets
/// FFmpeg do the drawing at the speed it draws anything else, where working the sum
/// out again per pixel per frame ran at a frame a second.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bake {
    pub profile: LutSpace,
    pub nodes: Vec<crate::color::ColorNode>,
    pub size: u32,
    /// Whether the table ends in the encoding an image file is read in (sRGB) and
    /// not the one video is (Rec. 1886). A still read as sRGB with video's numbers in
    /// it has its shadows crushed.
    pub still: bool,
    /// Named for what is in it, so the same grade is never worked out twice and a
    /// changed one never reads an old table.
    pub path: std::path::PathBuf,
}

/// Points along each side of a table. 33 is what grading tools exchange looks at;
/// between its points FFmpeg interpolates tetrahedrally.
const BAKE_SIZE: u32 = 33;

/// Whether the frame server draws managed sequences, as it did before tables. Kept as
/// the reference a table is checked against, and chosen from outside so that no
/// document or setting can make an export slow by accident.
pub fn reference() -> bool {
    std::env::var_os("STUDIO_COLOR_REFERENCE").is_some()
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The table a clip in a managed sequence reads its colour from, and how its file is
/// to be decoded on the way in. None when there is nothing to do: finished Rec. 709
/// with no node switched on is already the picture.
pub(super) fn bake_for(
    media: &MediaAsset,
    clip: &Clip,
    still: bool,
) -> Result<Option<(Bake, String)>, RenderError> {
    let (profile, decoding) = interpretation(media, clip)?;
    let nodes: Vec<_> = clip
        .color_nodes
        .iter()
        .filter(|node| node.enabled)
        .cloned()
        .collect();
    if nodes.is_empty() && profile == LutSpace::FinishedRec709 && !still {
        return Ok(None);
    }
    // The worker's own text is part of the name, and so is this build: a change to
    // the sums, or to the colour library a new build carries, is a change to every
    // table.
    let named = serde_json::to_vec(&(
        WORKER,
        env!("CARGO_PKG_VERSION"),
        profile,
        &nodes,
        BAKE_SIZE,
        still,
    ))
    .map_err(|e| RenderError::InvalidSettings(e.to_string()))?;
    let path = std::env::temp_dir()
        .join("studio-color-tables")
        .join(format!("{:016x}.cube", fnv(&named)));
    // The path is written into a filter graph between quotes, and a temporary
    // folder is named by the machine and not by anything here.
    if path.to_string_lossy().contains(['\'', '\\']) {
        return Err(RenderError::InvalidSettings(format!(
            "the temporary folder {} has a quote or a backslash in its name, which a color table cannot be read from",
            path.display()
        )));
    }
    Ok(Some((
        Bake {
            profile,
            nodes,
            size: BAKE_SIZE,
            still,
            path,
        },
        decoding,
    )))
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

/// The table the picture under a frame reads its colour from, made if it is not there,
/// for a player that can apply one while it plays.
///
/// None when the sequence is not managed, when nothing or more than one picture is
/// showing at that frame, or when the one clip there needs no table. A player lays one
/// table over the whole picture, so it can only be right while one clip is the picture.
pub fn table_at(
    project: &crate::Project,
    sequence: &crate::Sequence,
    frame: Frame,
) -> Result<Option<std::path::PathBuf>, RenderError> {
    if sequence.managed_color.is_none() {
        return Ok(None);
    }
    let mut showing = sequence
        .tracks
        .iter()
        .filter(|track| track.enabled && track.kind == crate::TrackKind::Video)
        .flat_map(|track| &track.clips)
        .filter(|clip| clip.enabled && (clip.start..clip.end()).contains(&frame));
    let (Some(clip), None) = (showing.next(), showing.next()) else {
        return Ok(None);
    };
    let Some(media) = project.media(clip.source.media_id()) else {
        return Ok(None);
    };
    let Some((bake, _)) = bake_for(media, clip, false)? else {
        return Ok(None);
    };
    bake_missing(std::slice::from_ref(&bake))
        .map_err(|e| RenderError::InvalidSettings(e.to_string()))?;
    Ok(Some(bake.path))
}

/// Make every table a sequence's clips will want, ahead of the playhead reaching them.
///
/// A table that is only made when its clip comes up leaves the clip showing the last
/// one's grade for as long as the making takes. A clip that cannot have a table is
/// passed over here and says why when it is the one being shown.
pub fn prepare_tables(project: &crate::Project, sequence: &crate::Sequence) -> io::Result<()> {
    if sequence.managed_color.is_none() {
        return Ok(());
    }
    let bakes: Vec<Bake> = sequence
        .tracks
        .iter()
        .filter(|track| track.enabled && track.kind == crate::TrackKind::Video)
        .flat_map(|track| &track.clips)
        .filter(|clip| clip.enabled)
        .filter_map(|clip| {
            let media = project.media(clip.source.media_id())?;
            bake_for(media, clip, false).ok()?.map(|(bake, _)| bake)
        })
        .collect();
    bake_missing(&bakes)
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

/// Make the tables that are not there yet. A table is a few hundred kilobytes and a
/// fraction of a second, and is made once for each grade there has ever been.
fn bake_missing(bakes: &[Bake]) -> io::Result<()> {
    let missing: Vec<&Bake> = bakes.iter().filter(|bake| !bake.path.is_file()).collect();
    let Some(first) = missing.first() else {
        return Ok(());
    };
    if let Some(folder) = first.path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut request = tempfile::tempfile()?;
    serde_json::to_writer(&mut request, &serde_json::json!({ "bakes": missing }))?;
    request.rewind()?;
    let ran = worker().arg("bake").stdin(request).output()?;
    if !ran.status.success() {
        let said = String::from_utf8_lossy(&ran.stderr);
        return Err(io::Error::other(said.trim().to_string()));
    }
    Ok(())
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
