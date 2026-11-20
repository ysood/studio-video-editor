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
    /// The clip's colour and tone curve effects, applied ahead of its nodes as the
    /// frame server applies them, so a managed clip is graded the same whichever of
    /// the two draws it.
    pub effects: Vec<crate::effect::Effect>,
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

/// The effects a clip's table carries: its colour and its tone curve, which are the
/// same sum for every pixel. Everything else an effect does is about where a pixel is
/// or what is around it, and stays a filter.
pub(super) fn baked_effects(clip: &Clip) -> Vec<crate::effect::Effect> {
    clip.effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                crate::effect::Effect::Color { .. } | crate::effect::Effect::Curves { .. }
            )
        })
        .cloned()
        .collect()
}

/// The table a clip in a managed sequence reads its colour from, and how its file is
/// to be decoded on the way in. None when there is nothing to do: finished Rec. 709
/// with no node switched on and no colour effect is already the picture.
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
    let effects = baked_effects(clip);
    if nodes.is_empty() && effects.is_empty() && profile == LutSpace::FinishedRec709 && !still {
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
        &effects,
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
            effects,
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

/// A worker kept running for tables that are wanted at once and not kept: a grade
/// being dragged. Started on the first request and again if it has gone away.
struct Drafts {
    child: std::process::Child,
    send: std::process::ChildStdin,
    answers: std::process::ChildStdout,
}

static DRAFTS: std::sync::Mutex<Option<Drafts>> = std::sync::Mutex::new(None);

impl Drafts {
    fn start() -> io::Result<Self> {
        let mut child = worker()
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let send = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let answers = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        Ok(Self {
            child,
            send,
            answers,
        })
    }

    fn ask(&mut self, bake: &Bake) -> io::Result<Vec<f32>> {
        use std::io::{Read, Write};
        let mut line = serde_json::to_vec(bake)?;
        line.push(b'\n');
        self.send.write_all(&line)?;
        self.send.flush()?;
        // A worker that does not answer in time is stopped, which ends the read below
        // with an error instead of holding every later draft behind this one.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        watchdog(self.child.id(), std::sync::Arc::clone(&done));
        let answered = (|| {
            let mut head = [0u8; 5];
            self.answers.read_exact(&mut head)?;
            let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
            // No answer is larger than a table, or than a sentence about why there is
            // none; a length past that is a stream that has gone wrong, not a request
            // for that much memory.
            let size = bake.size as usize;
            if length > (size * size * size * 3 * 4).max(1 << 16) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the draft worker's answer was not one",
                ));
            }
            let mut payload = vec![0u8; length];
            self.answers.read_exact(&mut payload)?;
            Ok((head, payload))
        })();
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let (head, payload) = answered?;
        if head[0] != b'+' {
            return Err(io::Error::other(
                String::from_utf8_lossy(&payload).into_owned(),
            ));
        }
        let size = bake.size as usize;
        if payload.len() != size * size * size * 3 * 4 {
            return Err(io::Error::other(
                "the worker answered with a table of the wrong size",
            ));
        }
        Ok(payload
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}

/// How long a draft table may take before its worker is taken to be stuck. A table
/// takes tens of milliseconds; the first, with the colour library loading, well under a
/// second.
const DRAFT_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Stop the worker `pid` if `done` is not set within the limit.
fn watchdog(pid: u32, done: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    std::thread::spawn(move || {
        std::thread::sleep(DRAFT_LIMIT);
        if done.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        #[cfg(not(unix))]
        let _ = pid;
    });
}

/// Start the kept worker if it is not running, without waiting for it, so the first
/// drag of a grade does not wait for Python to start and its library to load. Never
/// waits for a draft that is being made: if the worker is busy, it is running.
pub fn warm_drafts() {
    if let Ok(mut slot) = DRAFTS.try_lock() {
        if slot.is_none() {
            *slot = Drafts::start().ok();
        }
    }
}

/// One table for a draft, from the kept worker, which is started or started again as
/// needed. A worker that fails a request it should have answered is put down, so the
/// next request starts from a clean one.
fn draft_values(bake: &Bake) -> io::Result<Vec<f32>> {
    let mut slot = DRAFTS
        .lock()
        .map_err(|_| io::Error::other("draft worker poisoned"))?;
    for attempt in 0..2 {
        if slot.is_none() {
            *slot = Some(Drafts::start()?);
        }
        let drafts = slot.as_mut().expect("just started");
        match drafts.ask(bake) {
            Ok(values) => return Ok(values),
            // A refusal of the grade itself is an answer, not a broken worker.
            Err(error)
                if error.kind() == io::ErrorKind::Other && drafts.child.try_wait()?.is_none() =>
            {
                return Err(error)
            }
            Err(error) => {
                if let Some(mut gone) = slot.take() {
                    let _ = gone.child.kill();
                    let _ = gone.child.wait();
                }
                if attempt == 1 {
                    return Err(error);
                }
            }
        }
    }
    unreachable!("the loop returns on its second pass")
}

/// The colour table a clip would read with these nodes, as numbers and at once, for a
/// grade that is still being dragged: nothing is written to disk and nothing to the
/// document. `(size, values)`, the values red fastest, three to a point. None when the
/// nodes leave nothing to do.
pub fn draft_cube(
    project: &crate::Project,
    sequence: &crate::Sequence,
    clip_id: crate::ClipId,
    nodes: Vec<crate::color::ColorNode>,
) -> Result<Option<(u32, Vec<f32>)>, RenderError> {
    if sequence.managed_color.is_none() {
        return Ok(None);
    }
    crate::color::validate_chain(&nodes).map_err(|why| RenderError::InvalidSettings(why.into()))?;
    let Some(mut clip) = sequence
        .clips()
        .map(|(_, clip)| clip)
        .find(|clip| clip.id == clip_id)
        .cloned()
    else {
        return Ok(None);
    };
    let Some(media) = project.media(clip.source.media_id()) else {
        return Ok(None);
    };
    clip.color_nodes = nodes;
    let Some((bake, _)) = bake_for(media, &clip, false)? else {
        return Ok(None);
    };
    let values = draft_values(&bake).map_err(|e| RenderError::InvalidSettings(e.to_string()))?;
    Ok(Some((bake.size, values)))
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
    if let Some(folder) = first.path.parent() {
        forget_old_tables(folder, bakes);
    }
    Ok(())
}

/// How many tables are kept. A table is about a megabyte, and a slider dragged across
/// its range makes one for every place it passes through.
const TABLES_KEPT: usize = 96;

/// Keep the newest tables and drop the rest, never one that was just asked for. A
/// table that is dropped is made again the next time it is wanted.
fn forget_old_tables(folder: &Path, wanted: &[Bake]) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let entries: Vec<_> = entries.flatten().collect();
    // Half written by a worker that was stopped: never finished, so never wanted.
    let a_while_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for entry in &entries {
        let partial = entry.path().extension().is_some_and(|e| e == "partial");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at < a_while_ago);
        if partial && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let mut tables: Vec<_> = entries
        .into_iter()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "cube"))
        .filter(|entry| !wanted.iter().any(|bake| bake.path == entry.path()))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    tables.sort();
    let spare = tables.len().saturating_sub(TABLES_KEPT);
    for (_, path) in tables.into_iter().take(spare) {
        let _ = std::fs::remove_file(path);
    }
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
