//! A clip's colour as a table: what goes into one, where it is kept, making the ones
//! that are missing, and pruning the ones nobody has asked for in a while.

use super::{decoding, worker, WORKER};
use crate::color_management::TimelineColor;
use crate::export::render::RenderError;
use crate::{Clip, Frame, MediaAsset};
use serde::Serialize;
use std::io::{self, Seek};
use std::path::Path;

/// One clip's whole colour path as a lookup table: from the values its file decodes
/// to, through its nodes, to the numbers that go in the file.
///
/// A grade is the same sum for every pixel of every frame of a clip, so it is worked
/// out once for a lattice of colours and looked up for the rest. That is what lets
/// FFmpeg do the drawing at the speed it draws anything else, where working the sum
/// out again per pixel per frame ran at a frame a second.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bake {
    /// The space the sequence is graded in, for the tools that have to know it.
    pub timeline: TimelineColor,
    pub nodes: Vec<crate::color::ColorNode>,
    /// The clip's colour and tone curve effects, applied ahead of its nodes as the
    /// frame server applies them, so a managed clip is graded the same whichever of
    /// the two draws it.
    pub effects: Vec<crate::effect::Effect>,
    pub size: u32,
    /// What the table's numbers are encoded for at its end.
    pub encoding: Encoding,
    /// Named for what is in it, so the same grade is never worked out twice and a
    /// changed one never reads an old table.
    pub path: std::path::PathBuf,
}

/// What the numbers that leave a clip's nodes are written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Encoding {
    /// Video: the numbers as they leave the last node, and nothing done to them.
    Video,
    /// An image file, which is read as sRGB where video on a Mac is read with a gamma
    /// of 1.961: re-encoded so a still looks as the video does there.
    Still,
}

/// Points along each side of a table. 33 is what grading tools exchange looks at;
/// between its points FFmpeg interpolates tetrahedrally.
const BAKE_SIZE: u32 = 33;

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The effects a clip's table carries: its colour and its tone curve, which are the
/// same sum for every pixel. Everything else an effect does is about where a pixel is
/// or what is around it, and stays a filter.
fn baked_effects(clip: &Clip) -> Vec<crate::effect::Effect> {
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
pub(crate) fn bake_for(
    media: &MediaAsset,
    clip: &Clip,
    timeline: TimelineColor,
    encoding: Encoding,
) -> Result<Option<(Bake, String)>, RenderError> {
    let decoding = decoding(media)?;
    // Only the nodes that do something. A clip is laid in with a transform in and a
    // transform out, and on footage that is already Rec.709 both convert a space to
    // itself: nothing to bake, and nothing to read a table for.
    let nodes: Vec<_> = crate::color::effective(&clip.color_nodes)
        .cloned()
        .collect();
    let effects = baked_effects(clip);
    // With nothing done to it, a clip's numbers are already what goes in the file.
    if nodes.is_empty() && effects.is_empty() && encoding == Encoding::Video {
        return Ok(None);
    }
    // The worker's own text is part of the name, and so is this build: a change to
    // the sums, or to the colour library a new build carries, is a change to every
    // table.
    // Named by what the nodes do and not by which nodes they are: every clip is laid
    // in with nodes of its own, and fifty clips with the same grade are one table.
    let look: Vec<_> = nodes.iter().map(|node| &node.operation).collect();
    let named = serde_json::to_vec(&(
        WORKER,
        env!("CARGO_PKG_VERSION"),
        timeline,
        &look,
        &effects,
        BAKE_SIZE,
        encoding,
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
            timeline,
            nodes,
            effects,
            size: BAKE_SIZE,
            encoding,
            path,
        },
        decoding,
    )))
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
    let Some((clip, media)) = sole_picture(project, sequence, frame) else {
        return Ok(None);
    };
    let timeline = sequence
        .timeline_color
        .expect("sole_picture is for a sequence with colour nodes");
    let Some((bake, _)) = bake_for(media, clip, timeline, Encoding::Video)? else {
        return Ok(None);
    };
    bake_missing(std::slice::from_ref(&bake))
        .map_err(|e| RenderError::InvalidSettings(e.to_string()))?;
    Ok(Some(bake.path))
}

/// The one clip that is the whole picture at a frame of a managed sequence, and its
/// media. None when the sequence is not managed, or nothing or more than one clip is
/// showing there.
fn sole_picture<'a>(
    project: &'a crate::Project,
    sequence: &'a crate::Sequence,
    frame: Frame,
) -> Option<(&'a Clip, &'a MediaAsset)> {
    sequence.timeline_color?;
    let mut showing = sequence
        .tracks
        .iter()
        .filter(|track| track.enabled && track.kind == crate::TrackKind::Video)
        .flat_map(|track| &track.clips)
        .filter(|clip| clip.enabled && (clip.start..clip.end()).contains(&frame));
    let (Some(clip), None) = (showing.next(), showing.next()) else {
        return None;
    };
    Some((clip, project.media(clip.source.media_id())?))
}

/// Where the picture at a frame comes from, for reading it back small: the clip, the
/// file, how far into it, and how its values are to be decoded so they are the ones
/// the clip's colour table expects.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFrame {
    pub clip: crate::ClipId,
    pub path: String,
    pub micros: crate::Micros,
    /// The options for FFmpeg's `scale` that turn the file's values into the table's.
    pub decoding: String,
}

/// The source of the picture at a frame, when one clip is the whole of it.
pub fn source_at(
    project: &crate::Project,
    sequence: &crate::Sequence,
    frame: Frame,
) -> Result<Option<SourceFrame>, RenderError> {
    let Some((clip, media)) = sole_picture(project, sequence, frame) else {
        return Ok(None);
    };
    let decoding = decoding(media)?;
    let rate = sequence.format.frame_rate;
    Ok(Some(SourceFrame {
        clip: clip.id,
        path: media.path.clone(),
        micros: rate.frames_to_micros(clip.source_frame_at(frame - clip.start)),
        decoding,
    }))
}

/// Make every table a sequence's clips will want, ahead of the playhead reaching them.
///
/// A table that is only made when its clip comes up leaves the clip showing the last
/// one's grade for as long as the making takes. A clip that cannot have a table is
/// passed over here and says why when it is the one being shown.
pub fn prepare_tables(project: &crate::Project, sequence: &crate::Sequence) -> io::Result<()> {
    let Some(timeline) = sequence.timeline_color else {
        return Ok(());
    };
    let bakes: Vec<Bake> = sequence
        .tracks
        .iter()
        .filter(|track| track.enabled && track.kind == crate::TrackKind::Video)
        .flat_map(|track| &track.clips)
        .filter(|clip| clip.enabled)
        .filter_map(|clip| {
            let media = project.media(clip.source.media_id())?;
            bake_for(media, clip, timeline, Encoding::Video)
                .ok()?
                .map(|(bake, _)| bake)
        })
        .collect();
    bake_missing(&bakes)
}

/// Make the tables that are not there yet. A table is a few hundred kilobytes and a
/// fraction of a second, and is made once for each grade there has ever been.
pub(super) fn bake_missing(bakes: &[Bake]) -> io::Result<()> {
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
