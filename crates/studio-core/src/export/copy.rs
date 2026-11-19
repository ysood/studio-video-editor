//! Exporting a cut without encoding it, when the cut allows that.
//!
//! A render decodes every frame and encodes it again, which costs time and a
//! generation of quality. A cut that only chooses stretches of files, and changes
//! nothing about them, does not need either: the stretches can be copied out and
//! joined. That is only true of some cuts, and this module is mostly the list of what
//! makes it untrue, each said in words a person can act on.
//!
//! The hard limit is that compressed video can only be cut where a keyframe is: every
//! other frame is stored as a difference from its neighbours and means nothing without
//! them. An export has to be the frames the timeline shows, so a clip that starts or
//! ends between keyframes is refused here rather than moved to the nearest one, and
//! the refusal says which frame would do. Re-encoding only the few frames either side
//! of each cut, which is what editors call a smart render, is not attempted.

use crate::export::render::{RenderError, RenderPlan};
use crate::ids::MediaId;
use crate::model::{
    BlendMode, Clip, MediaAsset, MediaKind, Project, Sequence, Track, TrackKind, MILLI,
};
use crate::time::{Micros, Rational};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Arguments that print the time of every keyframe in a file's picture.
///
/// Only the keyframes are decoded, so this is quick even for a long file. `showinfo`
/// prints one line a frame it is shown; `analysis::parse_scenes` reads those lines.
pub fn keyframe_args(path: &str) -> Vec<String> {
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-v",
        "info",
        "-nostats",
        "-skip_frame",
        "nokey",
        "-an",
        "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(format!("file:{path}"));
    args.extend(
        [
            "-vf",
            "showinfo",
            "-vsync",
            "passthrough",
            "-f",
            "null",
            "-",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args
}

/// Arguments that print the first packet of a file's picture, with the time it is
/// decoded at and the time it is shown at.
pub fn delay_args(path: &str) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.push(format!("file:{path}"));
    args.extend(
        [
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-frames:v",
            "1",
            "-f",
            "framecrc",
            "-",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args
}

/// How far ahead of being shown a file's frames are decoded, from what
/// [`delay_args`] prints, or none if it cannot be read.
///
/// A file with frames that lean on the frames after them stores those later frames
/// first, so every frame is handed to the decoder a little before it is due on
/// screen. A copy is cut by when a frame is decoded, not by when it is shown, so
/// where to stop has to be moved back by exactly this much or the copy runs a frame
/// or two into what comes next.
pub fn parse_delay(output: &str) -> Option<Micros> {
    let ticks: i128 = output
        .lines()
        .find_map(|l| l.strip_prefix("#tb 0: 1/"))
        .and_then(|t| t.trim().parse().ok())
        .filter(|t| *t > 0)?;
    let packet = output
        .lines()
        .find(|l| !l.starts_with('#') && l.contains(','))?;
    let mut fields = packet.split(',').map(str::trim);
    let (dts, pts): (i128, i128) = (fields.nth(1)?.parse().ok()?, fields.next()?.parse().ok()?);
    Micros::try_from((pts - dts).max(0) * 1_000_000 / ticks).ok()
}

/// What is known of one file's picture that a copy needs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Timing {
    /// When each keyframe is shown.
    pub keyframes: Vec<Micros>,
    /// How far ahead of being shown its frames are decoded.
    pub delay_us: Micros,
}

/// What a copy needs written and run.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyPlan {
    /// The list of stretches, in the form FFmpeg's `concat` reads.
    pub list: String,
    /// Where that list has to be written before the plan is run.
    pub list_path: PathBuf,
    pub plan: RenderPlan,
}

/// Whether a clip is exactly a stretch of its file and nothing else.
fn untouched(clip: &Clip) -> bool {
    clip.speed == MILLI
        && clip.fade_in == 0
        && clip.fade_out == 0
        && clip.gain == 0
        && clip.effects.is_empty()
        && clip.keyframes.is_empty()
        && clip.transform.is_identity()
        && clip.blend == BlendMode::Normal
}

fn refuse<T>(why: impl Into<String>) -> Result<T, RenderError> {
    Err(RenderError::InvalidSettings(why.into()))
}

/// The one track of picture a copy is made from, and whether its sound comes with it.
///
/// Everything about the shape of the cut that rules a copy out, short of where the
/// keyframes are: more than one layer of picture, a gap, a clip that has had anything
/// done to it, files that are not all the same kind, a sequence that is not the size
/// and rate of its footage, or sound that is not simply the sound of the picture.
pub fn track_to_copy<'a>(
    project: &'a Project,
    sequence: &'a Sequence,
) -> Result<(&'a Track, bool), RenderError> {
    let with_clips = |kind| {
        sequence
            .tracks
            .iter()
            .filter(move |t| t.kind == kind && t.enabled && t.clips.iter().any(|c| c.enabled))
    };
    let mut pictures = with_clips(TrackKind::Video);
    let (Some(track), None) = (pictures.next(), pictures.next()) else {
        return refuse(
            "a copy is made from one track of picture, and this sequence has none or several; \
             layers have to be rendered",
        );
    };
    let clips: Vec<&Clip> = track.clips.iter().filter(|c| c.enabled).collect();
    let mut cursor = 0;
    let mut like: Option<&MediaAsset> = None;
    for clip in &clips {
        if clip.start != cursor {
            return refuse(format!(
                "there is a gap before {} at frame {}; a copy has nothing to fill a gap with",
                clip.name, clip.start
            ));
        }
        cursor = clip.end();
        if !untouched(clip) {
            return refuse(format!(
                "{} has a speed, fade, effect, transform or keyframes on it, which only a render applies",
                clip.name
            ));
        }
        let media = project
            .media(clip.source.media_id())
            .expect("validated project references existing media");
        if media.kind == MediaKind::Image || media.video.is_none() {
            return refuse(format!(
                "{} is a still, which has no stream to copy",
                clip.name
            ));
        }
        let video = media.video.as_ref().expect("checked above");
        let format = sequence.format;
        if (video.width, video.height) != (format.width, format.height)
            || video.frame_rate != format.frame_rate
        {
            return refuse(format!(
                "{} is not the sequence's size and frame rate, so a copy of it would not be what the timeline shows",
                media.name
            ));
        }
        match like {
            None => like = Some(media),
            Some(first) if first.video != media.video || first.audio != media.audio => {
                return refuse(format!(
                    "{} and {} are not the same kind of file, and streams of two kinds cannot be joined without encoding",
                    first.name, media.name
                ));
            }
            Some(_) => {}
        }
    }
    // The sound: none at all, or exactly the sound of each picture clip, linked to it.
    let sounds: Vec<&Clip> = with_clips(TrackKind::Audio)
        .flat_map(|t| t.clips.iter().filter(|c| c.enabled))
        .collect();
    if sounds.is_empty() {
        return Ok((track, false));
    }
    let own_sound = |picture: &Clip| {
        sounds.iter().any(|sound| {
            picture.link.is_some()
                && sound.link == picture.link
                && untouched(sound)
                && sound.source == picture.source
                && (sound.start, sound.duration) == (picture.start, picture.duration)
        })
    };
    if sounds.len() != clips.len() || !clips.iter().all(|c| own_sound(c)) {
        return refuse(
            "the sound is not simply each picture's own sound, and a mix has to be rendered",
        );
    }
    Ok((track, true))
}

/// The media a copy of this track would read, for finding their keyframes.
pub fn media_of(track: &Track) -> Vec<MediaId> {
    let mut ids: Vec<MediaId> = track
        .clips
        .iter()
        .filter(|c| c.enabled)
        .map(|c| c.source.media_id())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// A path as FFmpeg's `concat` list wants it: in single quotes, with a quote in the
/// path written as the end of one quoted run, an escaped quote, and the start of the next.
fn quoted(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

/// The plan for copying a sequence out, or why it cannot be copied.
///
/// `timing` holds, for each media file, where its keyframes are. A clip may begin only
/// on one, and may end only on one or at the end of its file.
pub fn plan(
    project: &Project,
    sequence: &Sequence,
    timing: &HashMap<MediaId, Timing>,
    output: &Path,
) -> Result<CopyPlan, RenderError> {
    if !output.is_absolute() {
        return Err(RenderError::RelativePath(output.display().to_string()));
    }
    let (track, with_sound) = track_to_copy(project, sequence)?;
    let rate = sequence.format.frame_rate;
    let half = rate.frames_to_micros(1) / 2;
    let mut list = String::from("ffconcat version 1.0\n");
    for clip in track.clips.iter().filter(|c| c.enabled) {
        let media = project
            .media(clip.source.media_id())
            .expect("validated project references existing media");
        if !media.path.starts_with('/') {
            return Err(RenderError::RelativePath(media.path.clone()));
        }
        let known = timing.get(&media.id);
        let keys = known.map(|t| t.keyframes.as_slice()).unwrap_or(&[]);
        let delay = known.map_or(0, |t| t.delay_us);
        let on_keyframe = |at: Micros| keys.iter().any(|k| (k - at).abs() <= half);
        let (from, to) = (clip.source.source_start(), clip.source_end());
        let (from_us, to_us) = (rate.frames_to_micros(from), rate.frames_to_micros(to));
        if !on_keyframe(from_us) {
            return refuse(off_keyframe(clip, "begins", from, from_us, keys, rate));
        }
        let at_end = media.frames_at(rate).is_some_and(|total| to >= total);
        if !at_end && !on_keyframe(to_us) {
            return refuse(off_keyframe(clip, "ends", to, to_us, keys, rate));
        }
        list.push_str(&format!("file {}\n", quoted(&media.path)));
        list.push_str(&format!("inpoint {:.6}\n", from_us as f64 / 1e6));
        if !at_end {
            // Where to stop, on the decoder's clock: the frame after the last one
            // wanted is decoded `delay` before it is shown. Half a frame short of
            // that, so the frame before it is kept and it is not, whichever way a
            // timestamp rounds.
            let stop = to_us - delay - half;
            list.push_str(&format!("outpoint {:.6}\n", stop as f64 / 1e6));
        }
        // How long the stretch really is, said outright. Left to be worked out from
        // where it stops, which is early by the delay, the next stretch would be
        // placed that much too soon and its first frames would land on this one's
        // last.
        list.push_str(&format!(
            "duration {:.6}\n",
            rate.frames_to_micros(clip.duration) as f64 / 1e6
        ));
    }

    let list_path = output.with_extension("ffconcat");
    let duration_frames = sequence.duration();
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-progress",
        "pipe:1",
        "-nostats",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(format!("file:{}", list_path.display()));
    args.extend(["-map", "0:v:0"].iter().map(|s| s.to_string()));
    if with_sound {
        args.extend(["-map", "0:a:0?"].iter().map(|s| s.to_string()));
    }
    args.extend(
        ["-c", "copy", "-movflags", "+faststart"]
            .iter()
            .map(|s| s.to_string()),
    );
    args.push(format!("file:{}", output.display()));
    Ok(CopyPlan {
        list,
        list_path,
        plan: RenderPlan {
            args,
            duration_frames,
            duration_us: rate.frames_to_micros(duration_frames),
        },
    })
}

/// Why a clip's edge rules a copy out, and the nearest frames that would not.
fn off_keyframe(
    clip: &Clip,
    edge: &str,
    frame: i64,
    at: Micros,
    keys: &[Micros],
    rate: Rational,
) -> String {
    let before = keys.iter().copied().filter(|k| *k <= at).max();
    let after = keys.iter().copied().filter(|k| *k > at).min();
    let frames: Vec<String> = [before, after]
        .into_iter()
        .flatten()
        .map(|k| {
            rate.micros_to_frames_floor(k + rate.frames_to_micros(1) / 2)
                .to_string()
        })
        .collect();
    format!(
        "{} {edge} at frame {frame} of its file, which is between keyframes; a stream can only be cut on one. \
         The nearest are at frame {} of the file. Trim to one of those, or render",
        clip.name,
        if frames.is_empty() {
            "none".to_string()
        } else {
            frames.join(" and ")
        }
    )
}
