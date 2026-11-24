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
//! ends between keyframes cannot simply be copied from there. For H.264 footage the
//! few frames between such an edit and the nearest keyframe are encoded and everything
//! else is still copied, which is what editors call a smart render. For other codecs
//! the cut is refused, and the refusal says which frames would do.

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
    /// FFmpeg runs that have to finish, in order, before the plan is run: one for
    /// each part of the picture that is made as a file of its own. Empty when every
    /// edit is on a keyframe and the footage is joined as it stands.
    pub steps: Vec<Vec<String>>,
    /// How many frames of the picture are encoded rather than copied. Nought for a
    /// cut whose every edit is on a keyframe.
    pub encoded_frames: i64,
    /// The list of stretches, in the form FFmpeg's `concat` reads.
    pub list: String,
    /// Where that list has to be written before the plan is run.
    pub list_path: PathBuf,
    pub plan: RenderPlan,
}

/// Whether a clip is exactly a stretch of its file and nothing else.
fn untouched(clip: &Clip) -> bool {
    clip.speed == MILLI
        && clip.ramp == 0
        && clip.fade_in == 0
        && clip.fade_out == 0
        && clip.gain == 0
        && clip.effects.is_empty()
        && crate::color::effective(&clip.color_nodes).next().is_none()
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
    if sequence.timeline_color.is_some() {
        return refuse("managed color requires rendering the output transform");
    }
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
        // A layer that was not baked has no stream to copy.
        let Some(media) = project.media_for(&clip.source) else {
            return refuse(format!("{} has no media to copy", clip.name));
        };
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
        .filter_map(|c| c.source.media_id())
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

/// One stretch of a clip's file, and how it reaches the output.
enum Part {
    /// Copied as it is: from a keyframe, to a keyframe or the end of the file.
    Copy { from: Micros, frames: Option<i64> },
    /// Decoded and encoded again, because it begins or ends between keyframes.
    Encode { from: i64, frames: i64 },
}

/// The plan for exporting a sequence with as little encoding as it allows, or why it
/// has to be rendered.
///
/// `timing` holds, for each media file, where its keyframes are and how its frames are
/// stored. A cut whose every edit falls on a keyframe is copied whole and nothing is
/// encoded. Where an edit falls between keyframes, only the frames from there to the
/// nearest keyframe are encoded, and everything between keyframes is still copied:
/// what editors call a smart render. That needs an encoder for the footage's own
/// codec, so it is done for H.264 and refused, with the frames that would do, for
/// anything else.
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
    let frame_us = rate.frames_to_micros(1).max(1);
    let half = frame_us / 2;
    let us = |frames: i64| rate.frames_to_micros(frames);
    let seconds = |micros: Micros| format!("{:.6}", micros as f64 / 1e6);
    let clips: Vec<&Clip> = track.clips.iter().filter(|c| c.enabled).collect();

    // Each clip as the parts it is made of.
    let mut parts: Vec<(&MediaAsset, Micros, Part)> = Vec::new();
    for clip in &clips {
        let media = project
            .media_for(&clip.source)
            .expect("validated project references existing media");
        if !media.path.starts_with('/') {
            return Err(RenderError::RelativePath(media.path.clone()));
        }
        let known = timing.get(&media.id);
        let keys = known.map(|t| t.keyframes.as_slice()).unwrap_or(&[]);
        let delay = known.map_or(0, |t| t.delay_us);
        // The frame each keyframe is, and when exactly it is shown.
        let key_frames: Vec<(i64, Micros)> = keys
            .iter()
            .map(|k| (rate.micros_to_frames_floor(k + half), *k))
            .collect();
        let (from, to) = (clip.source.source_start(), clip.source_end());
        let at_end = media.frames_at(rate).is_some_and(|total| to >= total);
        let key_at = |frame: i64| {
            key_frames
                .iter()
                .find(|(f, _)| *f == frame)
                .map(|(_, k)| *k)
        };
        let on_keys = key_at(from).is_some() && (at_end || key_at(to).is_some());
        let h264 = media.video.as_ref().is_some_and(|v| v.codec == "h264");
        if !on_keys && !h264 {
            let (edge, frame) = if key_at(from).is_none() {
                ("begins", from)
            } else {
                ("ends", to)
            };
            return refuse(off_keyframe(clip, edge, frame, us(frame), keys, rate));
        }
        // The first keyframe at or after the start, and the last at or before the end.
        let first = key_frames
            .iter()
            .copied()
            .find(|(f, _)| *f >= from && *f < to);
        let last = key_frames
            .iter()
            .copied()
            .rev()
            .find(|(f, _)| *f <= to && *f >= from);
        let Some((first_frame, first_us)) = first else {
            // No keyframe inside the clip at all: it is one piece of one group of
            // frames, and all of it is encoded.
            parts.push((
                media,
                delay,
                Part::Encode {
                    from,
                    frames: to - from,
                },
            ));
            continue;
        };
        if first_frame > from {
            parts.push((
                media,
                delay,
                Part::Encode {
                    from,
                    frames: first_frame - from,
                },
            ));
        }
        // Where the copied middle stops: the end of the clip when that is a place a
        // copy can stop, and otherwise the last keyframe before it.
        let stop = if at_end || key_at(to).is_some() {
            to
        } else {
            last.map_or(first_frame, |(f, _)| f)
        };
        if stop > first_frame || at_end {
            parts.push((
                media,
                delay,
                Part::Copy {
                    from: first_us,
                    frames: (!at_end).then_some(stop - first_frame),
                },
            ));
        }
        if stop < to {
            parts.push((
                media,
                delay,
                Part::Encode {
                    from: stop,
                    frames: to - stop,
                },
            ));
        }
    }

    let encoded: i64 = parts
        .iter()
        .map(|(_, _, part)| match part {
            Part::Encode { frames, .. } => *frames,
            Part::Copy { .. } => 0,
        })
        .sum();
    let list_path = output.with_extension("ffconcat");
    let duration_frames = sequence.duration();
    let quiet = || -> Vec<String> {
        ["-hide_banner", "-nostdin", "-v", "error", "-y"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    };
    let mut list = String::from("ffconcat version 1.0\n");
    let mut steps: Vec<Vec<String>> = Vec::new();
    let mut cleanup = vec![list_path.clone()];

    if encoded == 0 {
        // Every edit on a keyframe: the files themselves are joined, each read from
        // where its clip starts to where it ends, and nothing is made on the way.
        for (clip, (media, delay, _)) in clips.iter().zip(&parts) {
            let (from, to) = (clip.source.source_start(), clip.source_end());
            let at_end = media.frames_at(rate).is_some_and(|total| to >= total);
            list.push_str(&format!("file {}\n", quoted(&media.path)));
            list.push_str(&format!("inpoint {}\n", seconds(us(from))));
            if !at_end {
                // Where to stop, on the decoder's clock: the frame after the last
                // one wanted is decoded `delay` before it is shown. Half a frame
                // short of that, so the frame before it is kept and it is not,
                // whichever way a timestamp rounds.
                list.push_str(&format!("outpoint {}\n", seconds(us(to) - delay - half)));
            }
            // How long the stretch really is, said outright. Left to be worked out
            // from where it stops, which is early by the delay, the next stretch
            // would be placed that much too soon and its first frames would land on
            // this one's last.
            list.push_str(&format!("duration {}\n", seconds(us(clip.duration))));
        }
    } else {
        // Each part is made as a file of its own first, in a form that carries its
        // own decoding settings with it, so that parts from an encoder and parts
        // from the footage can follow one another in one stream.
        for (index, (media, delay, part)) in parts.iter().enumerate() {
            let file = output.with_extension(format!("part{index:03}.ts"));
            let mut args = quiet();
            let frames = match part {
                Part::Encode { from, frames } => {
                    args.extend(["-ss".to_string(), seconds(us(*from)), "-i".to_string()]);
                    args.push(format!("file:{}", media.path));
                    args.extend(
                        [
                            "-frames:v",
                            &frames.to_string(),
                            "-an",
                            "-c:v",
                            "libx264",
                            "-preset",
                            "medium",
                            "-crf",
                            "12",
                        ]
                        .iter()
                        .map(|s| s.to_string()),
                    );
                    *frames
                }
                Part::Copy { from, frames } => {
                    // A millisecond past the keyframe: a seek lands on the keyframe
                    // at or before where it is sent, and sent a hair short of this
                    // one it would land on the one before.
                    args.extend(["-ss".to_string(), seconds(from + 1000), "-i".to_string()]);
                    args.push(format!("file:{}", media.path));
                    if let Some(frames) = frames {
                        args.extend(["-t".to_string(), seconds(us(*frames) - delay - half)]);
                    }
                    args.extend(
                        ["-an", "-c", "copy", "-bsf:v", "h264_mp4toannexb"]
                            .iter()
                            .map(|s| s.to_string()),
                    );
                    // To the end of the file when no length was given.
                    frames.unwrap_or_else(|| {
                        media.frames_at(rate).unwrap_or(0)
                            - rate.micros_to_frames_floor(from + half)
                    })
                }
            };
            args.extend(["-f".to_string(), "mpegts".to_string()]);
            args.push(format!("file:{}", file.display()));
            steps.push(args);
            list.push_str(&format!("file {}\n", quoted(&file.display().to_string())));
            list.push_str(&format!("duration {}\n", seconds(us(frames))));
            cleanup.push(file);
        }
    }

    let mut args = quiet();
    args.extend(
        [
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
        .map(|s| s.to_string()),
    );
    args.push(format!("file:{}", list_path.display()));
    if encoded > 0 && with_sound {
        // The picture's parts were made without their sound, which would not join
        // cleanly where an encoded part meets a copied one. The sound is read from
        // the files again, clip by clip, and encoded once: sound is small, and no
        // picture is lost by it.
        let mut joined = String::new();
        for (index, clip) in clips.iter().enumerate() {
            let media = project
                .media_for(&clip.source)
                .expect("validated project references existing media");
            args.extend([
                "-ss".to_string(),
                seconds(us(clip.source.source_start())),
                "-t".to_string(),
                seconds(us(clip.duration)),
                "-i".to_string(),
                format!("file:{}", media.path),
            ]);
            joined.push_str(&format!("[{}:a:0]", index + 1));
        }
        args.push("-filter_complex".to_string());
        args.push(format!("{joined}concat=n={}:v=0:a=1[aout]", clips.len()));
        args.extend(
            [
                "-map", "0:v:0", "-map", "[aout]", "-c:v", "copy", "-c:a", "aac", "-b:a", "256k",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
    } else {
        args.extend(["-map", "0:v:0"].iter().map(|s| s.to_string()));
        if with_sound {
            args.extend(["-map", "0:a:0?"].iter().map(|s| s.to_string()));
        }
        args.extend(["-c", "copy"].iter().map(|s| s.to_string()));
    }
    args.extend(["-movflags", "+faststart"].iter().map(|s| s.to_string()));
    args.push(format!("file:{}", output.display()));
    Ok(CopyPlan {
        steps,
        encoded_frames: encoded,
        list,
        list_path,
        plan: RenderPlan {
            managed: None,
            args,
            duration_frames,
            duration_us: rate.frames_to_micros(duration_frames),
            cleanup,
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
