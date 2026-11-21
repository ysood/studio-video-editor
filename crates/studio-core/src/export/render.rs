//! Turning a project into FFmpeg arguments that render a sequence.
//!
//! The plan is pure: it returns an argument vector and never spawns anything, so it is
//! fully testable. The caller runs `ffmpeg` with these arguments directly (no shell).
//!
//! Graph shape: a black canvas and a silent bed set the length. Each enabled video clip
//! is its own seeked input, retimed, cleaned up, fitted to the frame, graded,
//! transformed, faded, offset to its timeline start and overlaid in track order (V1
//! first, so higher tracks sit over it). Each enabled audio clip is retimed, levelled,
//! faded, delayed to its start and mixed.
//!
//! The stack really composites: a clip is overlaid at its own size rather than padded
//! out to the frame, so wherever it does not reach, whatever is under it shows through.
//! That is what makes a scaled or faded clip on V2 reveal V1 instead of black.
//!
//! A clip with nothing done to it produces exactly the filters it always did. Every
//! filter below is added only when the clip asks for it, so an old project renders
//! byte for byte as it used to, and the cost of a feature is paid only where it is
//! used.

use super::managed::{self, ManagedFrames};
use crate::effect::{Effect, EffectKind, MaskShape, SourceSpace, Tone};
use crate::model::{
    units, BlendMode, Clip, MediaKind, Milli, Project, Sequence, TrackKind, Transform, MILLI,
};
use crate::time::{parse_timecode, Frame, Micros, Rational};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum VideoCodec {
    /// H.264 + AAC in MP4, for review and delivery. Plays everywhere.
    H264,
    /// H.265 + AAC in MP4: the same picture as H.264 in about half the size, slower
    /// to make and not playable everywhere.
    Hevc,
    /// ProRes 422 HQ + 24-bit PCM in MOV, an intermediate for finishing.
    ProRes422Hq,
    /// ProRes 422 Proxy + 24-bit PCM in MOV: small, quick to edit with, for offline
    /// work that will be conformed to the originals later.
    ProRes422Proxy,
}

impl VideoCodec {
    pub fn extension(self) -> &'static str {
        match self {
            VideoCodec::H264 | VideoCodec::Hevc => "mp4",
            VideoCodec::ProRes422Hq | VideoCodec::ProRes422Proxy => "mov",
        }
    }

    fn is_prores(self) -> bool {
        matches!(self, VideoCodec::ProRes422Hq | VideoCodec::ProRes422Proxy)
    }
}

/// How hard to compress. Has no effect on ProRes, whose rate is set by its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Quality {
    /// Small and fast to make, visibly compressed. For checking a cut.
    Draft,
    /// A sensible size for sharing.
    Standard,
    /// Visually lossless at a larger size. For delivery.
    #[default]
    High,
}

/// What does the compressing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Encoder {
    /// The processor: slower, smaller files, the same result on every machine.
    #[default]
    Software,
    /// The machine's video chip (VideoToolbox, on a Mac): several times faster, at a
    /// somewhat larger size for the same quality. H.264 and H.265 only.
    Hardware,
}

/// A stretch of the timeline, from `start` up to but not including `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct FrameRange {
    /// The first frame to render.
    #[ts(type = "number")]
    pub start: Frame,
    /// The frame after the last one to render.
    #[ts(type = "number")]
    pub end: Frame,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RenderSettings {
    /// The format of the file.
    pub codec: VideoCodec,
    /// How hard to compress: `draft`, `standard` or `high`. Left out, `high`.
    #[serde(default)]
    pub quality: Quality,
    /// `software` or `hardware`. Left out, `software`.
    #[serde(default)]
    pub encoder: Encoder,
    /// Only this part of the timeline. Left out, all of it.
    #[serde(default)]
    pub range: Option<FrameRange>,
    /// A title to write into the file, where players and asset managers show it.
    #[serde(default)]
    pub title: Option<String>,
    /// The timecode of the file's first frame, such as 01:00:00:00, for conforming
    /// against other material. Left out, the file carries none.
    #[serde(default)]
    pub start_timecode: Option<String>,
    /// A video bitrate to aim for, in kilobits a second, in place of `quality`: for a
    /// delivery spec that names a rate, or a file that has to fit a size. H.264 and
    /// H.265 only, from 100 to 200000. Left out, `quality` decides.
    #[serde(default)]
    pub video_kbps: Option<u32>,
    /// The audio bitrate in kilobits a second, from 32 to 512. H.264 and H.265 only,
    /// whose sound is AAC. Left out, it follows `quality`.
    #[serde(default)]
    pub audio_kbps: Option<u32>,
    /// The most frames there may be from one keyframe to the next, from 1 to 600. A
    /// player can only start at a keyframe, so streaming specs ask for one every two
    /// seconds; 1 makes every frame one. H.264 and H.265 only. Left out, the encoder
    /// chooses.
    #[serde(default)]
    pub keyframe_interval: Option<u32>,
    /// A subtitle file to go out with the picture. Left out, none.
    #[serde(default)]
    pub subtitles: Option<Subtitles>,
}

/// A subtitle file and what to do with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Subtitles {
    /// Absolute path to an .srt, .vtt or .ass file, timed against the timeline: a
    /// line at 00:00:10 shows ten seconds into the sequence.
    pub path: String,
    /// True draws the words into the picture, where every player shows them and
    /// nobody can turn them off. False, or left out, carries them as a track of their
    /// own that a player can show or hide; an .ass file's styling is lost that way.
    #[serde(default)]
    pub burn: bool,
}

/// A subtitle path a renderer can be handed: absolute, of a kind FFmpeg reads, and of
/// a sane length. What is in the path is not restricted; it is escaped where it is
/// used.
fn subtitle_path_ok(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.starts_with('/')
        && path.len() <= crate::effect::MAX_PATH_LEN
        && [".srt", ".vtt", ".ass"].iter().any(|e| lower.ends_with(e))
        && !path.chars().any(char::is_control)
}

pub const MIN_VIDEO_KBPS: u32 = 100;
pub const MAX_VIDEO_KBPS: u32 = 200_000;
pub const MIN_AUDIO_KBPS: u32 = 32;
pub const MAX_AUDIO_KBPS: u32 = 512;
pub const MAX_KEYFRAME_INTERVAL: u32 = 600;

impl RenderSettings {
    /// The whole timeline in this format, at the best quality, with nothing extra.
    pub fn new(codec: VideoCodec) -> Self {
        Self {
            codec,
            quality: Quality::default(),
            encoder: Encoder::default(),
            range: None,
            title: None,
            start_timecode: None,
            video_kbps: None,
            audio_kbps: None,
            keyframe_interval: None,
            subtitles: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub managed: Option<ManagedFrames>,
    pub args: Vec<String>,
    pub duration_frames: Frame,
    /// Total output length, for turning FFmpeg's `out_time_us` into a fraction.
    pub duration_us: Micros,
    /// Files made only so that this could be run, for whoever runs it to take away
    /// when it ends, however it ends. Empty for a render, which needs none.
    pub cleanup: Vec<PathBuf>,
}

impl RenderPlan {
    /// The same render, written somewhere else.
    ///
    /// For a host that renders beside the destination and moves the file into place
    /// only when it is whole, so that a render which fails or is cancelled never
    /// leaves half a file where a finished one was expected, and never destroys a
    /// file that was already there.
    pub fn retargeted(mut self, to: &Path) -> Self {
        if let Some(last) = self.args.last_mut() {
            *last = format!("file:{}", to.display());
        }
        self
    }
}

/// Where a render is written while it is being made: beside the destination, with the
/// same extension so FFmpeg still chooses the container by it.
pub fn partial_path(output: &Path) -> std::path::PathBuf {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let name = match output.extension() {
        Some(extension) => format!("{stem}.partial.{}", extension.to_string_lossy()),
        None => format!("{stem}.partial"),
    };
    output.with_file_name(name)
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RenderError {
    #[error("the timeline is empty")]
    EmptyTimeline,
    #[error("media path is not absolute: {0}")]
    RelativePath(String),
    #[error("{0}")]
    InvalidSettings(String),
}

fn invalid(why: impl Into<String>) -> RenderError {
    RenderError::InvalidSettings(why.into())
}

/// The part of the timeline being rendered.
#[derive(Debug, Clone, Copy)]
struct Window {
    start: Frame,
    end: Frame,
}

impl Window {
    fn len(self) -> Frame {
        self.end - self.start
    }
}

/// The stretch of one clip that falls inside the window.
struct Piece<'a> {
    clip: &'a Clip,
    /// Frames into the clip at which this stretch begins.
    into: Frame,
    /// Frames of timeline it lasts.
    length: Frame,
    /// Frames from the start of the output at which it begins.
    at: Frame,
    /// Frames at the end of the stretch that are past the clip's own end: the clip
    /// held on underneath the next one while that one dissolves in. Counted in
    /// `length`.
    held: Frame,
}

impl<'a> Piece<'a> {
    /// `hold` is how far past its own end the clip keeps playing, for the clip after
    /// it to dissolve in over.
    fn of(clip: &'a Clip, window: Window, hold: Frame) -> Option<Self> {
        let begin = clip.start.max(window.start);
        let end = (clip.end() + hold).min(window.end);
        (end > begin).then(|| Self {
            clip,
            into: begin - clip.start,
            length: end - begin,
            at: begin - window.start,
            held: (end - clip.end().max(begin)).max(0),
        })
    }

    /// Where in the media this stretch starts, and how much of the media it reads.
    fn source(&self) -> (Frame, Frame) {
        self.clip.source_span(self.into, self.length)
    }

    /// The fades of the clip that this stretch of it reaches, timed on the clip's own
    /// clock rather than the stretch's.
    ///
    /// A range that begins part way through a fade has to begin part way up it, so the
    /// fade is described as the clip has it (from frame 0 of the clip, to its tail) and
    /// [`Piece::clock`] says how far into the clip the first frame of the stretch is.
    /// Timing the fade against the stretch instead would start it again from nothing at
    /// the first frame, which for a still is the whole picture.
    fn fades(&self, sound: bool) -> Fades {
        let clip = self.clip;
        if self.held > 0 {
            // Dissolving out, under the clip that is dissolving in. The picture needs
            // nothing done to it: the next clip comes up over it and covers it. The
            // sound does, or the two would simply be added together, so it goes down
            // over the stretch it is held for while the next comes up. That takes the
            // place of the clip's own fade out, which was a fade to nothing at a point
            // where there is now something to go to.
            return Fades {
                fade_in: if self.into < clip.fade_in {
                    clip.fade_in
                } else {
                    0
                },
                fade_out: if sound { self.held } else { 0 },
                fade_out_from: self.into + self.length - self.held,
            };
        }
        let fade_out_from = clip.duration - clip.fade_out;
        Fades {
            fade_in: if self.into < clip.fade_in {
                clip.fade_in
            } else {
                0
            },
            fade_out: if clip.fade_out > 0 && self.into + self.length > fade_out_from {
                clip.fade_out
            } else {
                0
            },
            fade_out_from,
        }
    }

    /// The `setpts` that puts the first frame of this stretch where it is in the clip,
    /// which is what [`Piece::fades`] counts from, when there is a fade to time. The
    /// stretch is placed on the output's clock again straight after.
    fn clock(&self, fades: &Fades, rate: Rational) -> Option<String> {
        (self.into > 0 && (fades.fade_in > 0 || fades.fade_out > 0))
            .then(|| format!("PTS-STARTPTS+round({}/TB)", seconds(rate, self.into)))
    }
}

/// Fades on a clip's own clock: in frames from its first frame.
struct Fades {
    /// How long the fade in lasts, or zero if the stretch is past it.
    fade_in: Frame,
    /// How long the fade out lasts, or zero if the stretch ends before it.
    fade_out: Frame,
    /// The frame of the clip the fade out begins at.
    fade_out_from: Frame,
}

fn window_of(sequence: &Sequence, range: Option<FrameRange>) -> Result<Window, RenderError> {
    let total = sequence.duration();
    if total == 0 {
        return Err(RenderError::EmptyTimeline);
    }
    let Some(range) = range else {
        return Ok(Window {
            start: 0,
            end: total,
        });
    };
    if range.start < 0 || range.end <= range.start {
        return Err(invalid("the range has to end after it starts"));
    }
    if range.start >= total {
        return Err(invalid("the range starts after the end of the timeline"));
    }
    Ok(Window {
        start: range.start,
        // Past the last clip there is only black, and a caller asking for "to the
        // end" by a large number should get the end.
        end: range.end.min(total),
    })
}

/// How far past its own end a clip keeps playing, for the clip after it to dissolve in
/// over: the length of that clip's dissolve, or as much media as this one has left.
///
/// Drawn in track order, the earlier clip is under the later one, and the later one
/// fades in on its alpha. So holding the earlier clip on for those frames is all a
/// cross dissolve of the picture takes: no filter of its own, and nothing in the
/// document overlaps.
fn held_for(project: &Project, rate: Rational, clip: &Clip, next: Option<&Clip>) -> Frame {
    let Some(next) = next.filter(|n| n.dissolve_in && n.start == clip.end()) else {
        return 0;
    };
    let left = project
        .media(clip.source.media_id())
        .and_then(|media| media.frames_at(rate))
        // A still has no end to run out at.
        .map_or(Frame::MAX, |total| {
            crate::model::timeline_frames((total - clip.source_end()).max(0), clip.speed)
        });
    next.fade_in.min(left).max(0)
}

/// The inputs and the filter graph for the window, without an encoder.
struct Graph {
    managed: Option<ManagedFrames>,
    inputs: Vec<String>,
    filters: String,
    /// The label the finished picture is on.
    video: String,
    /// The labels of everything to be mixed, the silent bed first.
    audio: Vec<String>,
}

fn build(
    project: &Project,
    sequence: &Sequence,
    window: Window,
    with_audio: bool,
    review: bool,
    exact: bool,
) -> Result<Graph, RenderError> {
    let format = sequence.format;
    let rate = format.frame_rate;
    let length_s = seconds(rate, window.len());
    let fps = format!("{}/{}", rate.num, rate.den);
    let (w, h, sr) = (format.width, format.height, format.sample_rate);

    let mut inputs = strings(&["-f", "lavfi", "-i"]);
    inputs.push(format!("color=c=black:s={w}x{h}:r={fps}:d={length_s}"));
    let mut managed = sequence.timeline_color.map(|timeline| ManagedFrames {
        timeline,
        width: w,
        height: h,
        frames: window.len(),
        still: !with_audio,
        scope: None,
        font: title_font(),
        layers: Vec::new(),
        // A master that keeps more than eight bits is drawn by the frame server,
        // which works in float: the graph FFmpeg draws carries eight. Everything
        // looked at, and every delivery that is eight bits anyway, reads tables.
        piped: exact || managed::reference(),
        bakes: Vec::new(),
        encoding: if with_audio {
            managed::Encoding::Video
        } else {
            managed::Encoding::Still
        },
    });
    let piped = managed.as_ref().is_some_and(|frames| frames.piped);
    if piped {
        inputs = strings(&[
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb48le",
            "-video_size",
            &format!("{w}x{h}"),
            "-framerate",
            &fps,
            "-i",
            "pipe:0",
        ]);
    }
    let mut audio = Vec::new();
    let mut input = 1usize;
    if with_audio {
        inputs.extend(strings(&["-f", "lavfi", "-t", &length_s, "-i"]));
        inputs.push(format!("anullsrc=r={sr}:cl=stereo"));
        audio.push("1:a".to_string());
        input = 2;
    }

    let mut filters = String::new();
    let mut video = "0:v".to_string();

    for track in sequence.tracks.iter().filter(|t| t.enabled) {
        if track.kind == TrackKind::Audio && !with_audio {
            continue;
        }
        let playing: Vec<&Clip> = track.clips.iter().filter(|c| c.enabled).collect();
        for (index, clip) in playing.iter().copied().enumerate() {
            let hold = held_for(project, rate, clip, playing.get(index + 1).copied());
            let Some(piece) = Piece::of(clip, window, hold) else {
                continue;
            };
            let media = project
                .media(clip.source.media_id())
                .expect("validated project references existing media");
            if !media.path.starts_with('/') {
                return Err(RenderError::RelativePath(media.path.clone()));
            }
            let (source_start, source_length) = piece.source();
            let still = media.kind == MediaKind::Image;
            let input_start = inputs.len();
            if still {
                inputs.extend(strings(&["-loop", "1", "-framerate", &fps]));
                inputs.extend(strings(&["-t", &seconds(rate, piece.length), "-i"]));
            } else {
                inputs.extend(strings(&["-ss", &seconds(rate, source_start)]));
                inputs.extend(strings(&["-t", &seconds(rate, source_length), "-i"]));
            }
            inputs.push(format!("file:{}", media.path));

            if let Some(frames) = managed
                .as_mut()
                .filter(|_| piped && track.kind == TrackKind::Video)
            {
                let mut decode = common_args();
                decode.push("-noautorotate".into());
                decode.extend(inputs.drain(input_start..));
                let decoding = managed::decoding(media)?;
                let mut filters = Vec::new();
                if clip.effect(EffectKind::ColorSpace).is_some()
                    || clip.effect(EffectKind::Lut).is_some()
                {
                    return Err(invalid(format!("{}: replace the legacy input conversion or LUT effect with a color space transform or LUT node", clip.name)));
                }
                if clip.effect(EffectKind::Deinterlace).is_some() {
                    filters.push("yadif".into());
                }
                retime(&mut filters, &piece, still, &fps, rate);
                for effect in &clip.effects {
                    match effect {
                        Effect::Denoise { strength } => {
                            let spatial = units(*strength) * 8.0;
                            filters.push(format!(
                                "hqdn3d={spatial:.3}:{:.3}:{:.3}:{:.3}",
                                spatial * 0.75,
                                spatial * 1.5,
                                spatial * 1.125
                            ));
                        }
                        Effect::Stabilize => filters.push("deshake".into()),
                        _ => {}
                    }
                }
                let info = media.video.as_ref().expect("video track has video media");
                let rotation = info.rotation.unwrap_or(0);
                let swapped = rotation.rem_euclid(180) == 90;
                let (fw, fh) = if swapped { (h, w) } else { (w, h) };
                // Decode at the fitted size for review. The float compositor fits originals in linear light for masters.
                let ratio = if review {
                    (f64::from(fw) / f64::from(info.width))
                        .min(f64::from(fh) / f64::from(info.height))
                        .min(1.0)
                } else {
                    1.0
                };
                let dw = (f64::from(info.width) * ratio).round().max(1.0) as u32;
                let dh = (f64::from(info.height) * ratio).round().max(1.0) as u32;
                filters.push(format!("scale={dw}:{dh}:{decoding},format=gbrapf32le"));
                decode.extend(strings(&[
                    "-map",
                    "0:V:0",
                    "-an",
                    "-vf",
                    &filters.join(","),
                    "-frames:v",
                    &piece.length.to_string(),
                    "-pix_fmt",
                    "gbrapf32le",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ]));
                frames.layers.push(managed::Layer {
                    decode,
                    width: dw,
                    height: dh,
                    rotation,
                    at: piece.at,
                    into: piece.into,
                    length: piece.length,
                    held: piece.held,
                    clip: clip.clone(),
                });
                continue;
            }

            match track.kind {
                TrackKind::Video => {
                    let fitted = format!("v{input}");
                    let stacked = format!("s{input}");
                    let _ = write!(filters, "[{input}:v]");
                    // In a managed sequence the clip's colour is one table, made from
                    // its nodes, and the graph only has to look it up.
                    let table = match managed.as_mut() {
                        Some(frames) => {
                            managed::bake_for(media, clip, frames.timeline, frames.encoding)?.map(
                                |(bake, decoding)| {
                                    let path = bake.path.clone();
                                    if !frames.bakes.iter().any(|known| known.path == path) {
                                        frames.bakes.push(bake);
                                    }
                                    (path, decoding)
                                },
                            )
                        }
                        None => None,
                    };
                    video_chain(
                        &mut filters,
                        &piece,
                        still,
                        &fps,
                        (w, h),
                        rate,
                        table.as_ref(),
                    );
                    let (x, y) = if clip.keyframes.is_empty() {
                        let (dx, dy) = centre_offset(clip.transform);
                        (placed("W", "w", dx), placed("H", "h", dy))
                    } else {
                        // Already where it goes, on a frame of its own that is a
                        // margin larger than this one all round.
                        (format!("-{MOTION_MARGIN}"), format!("-{MOTION_MARGIN}"))
                    };
                    let _ = write!(filters, "[{fitted}];");
                    match blend_name(clip.blend) {
                        // No pad: the picture is overlaid at its own size, so everywhere
                        // it does not cover, the layer underneath shows through.
                        None => {
                            let _ = write!(
                                filters,
                                "[{video}][{fitted}]overlay=x={x}:y={y}:eval=init:\
                                 eof_action=pass:format=auto[{stacked}];"
                            );
                        }
                        Some(mode) => blended(
                            &mut filters,
                            Layer {
                                under: &video,
                                over: &fitted,
                                out: &stacked,
                                n: input,
                            },
                            mode,
                            (&x, &y),
                            &format!("s={w}x{h}:r={fps}:d={length_s}"),
                        ),
                    }
                    video = stacked;
                }
                TrackKind::Audio => {
                    let label = format!("a{input}");
                    let _ = write!(filters, "[{input}:a]");
                    audio_chain(&mut filters, &piece, rate, sr, input);
                    let _ = write!(filters, "[{label}];");
                    audio.push(label);
                }
            }
            input += 1;
        }
    }

    Ok(Graph {
        managed,
        inputs,
        filters,
        video,
        audio,
    })
}

/// The transparent border a moving picture's frame has all round. `perspective` fills
/// what its picture does not cover by repeating the picture's edge, so a picture that
/// reached the edge of its frame would smear outwards when made smaller; with a border
/// that is transparent, what is repeated is nothing.
const MOTION_MARGIN: u32 = 8;

/// One number of a keyframed transform as an expression of the clip's frame.
///
/// `frame` is an expression for how many frames into the clip the picture is. Between
/// two keyframes the value goes from one to the other in a straight line; before the
/// first and after the last it holds. A number that is the same at every keyframe is
/// written as that number, which keeps the common case (a move, with nothing else
/// changing) short.
fn over_time(
    keys: &[crate::model::Keyframe],
    frame: &str,
    value: impl Fn(&crate::model::Keyframe) -> f64,
) -> String {
    let values: Vec<f64> = keys.iter().map(value).collect();
    let last = *values.last().expect("a keyframed clip has keyframes");
    if values.iter().all(|v| (*v - last).abs() < 1e-9) {
        return format!("{last:.6}");
    }
    let mut out = format!("{last:.6}");
    for index in (0..keys.len() - 1).rev() {
        let (from, to) = (keys[index].at, keys[index + 1].at);
        let (a, b) = (values[index], values[index + 1]);
        let along = format!("clip(({frame}-{from})/{},0,1)", to - from);
        let along = match keys[index].ease {
            crate::model::Ease::Linear => along,
            // 3t² - 2t³ of how far along the leg it is, as `Ease::progress` has it.
            // Kept in a variable so the leg is worked out once and not three times.
            crate::model::Ease::Smooth => format!("(st(1,{along})*ld(1)*(3-2*ld(1)))"),
        };
        let leg = format!("({a:.6}+{:.6}*{along})", b - a);
        out = format!("if(lt({frame},{to}),{leg},{out})");
    }
    out
}

/// The filters that move a keyframed clip's picture, frame by frame.
///
/// The fitted picture is centred on a transparent frame the size of the sequence's
/// and a margin, and `perspective` is told, for every frame, where the four corners of
/// that frame go. Scaling about the anchor, turning, and moving are together one
/// affine map, so four corners say all of it, and nothing changes size on the way,
/// which a filter graph cannot do part way along. The arithmetic is `centre_offset`'s:
/// scale and turn about the anchor, then put the anchor where the position says.
///
/// Opacity cannot be animated by the filter that sets a still clip's, which takes one
/// number, so a changing one multiplies the alpha a pixel at a time. It is slower, and
/// only done for a clip whose opacity really does change.
fn motion(piece: &Piece<'_>, w: u32, h: u32) -> Vec<String> {
    let keys = &piece.clip.keyframes;
    if keys.is_empty() {
        return Vec::new();
    }
    let (wide, tall) = (
        f64::from(w + 2 * MOTION_MARGIN),
        f64::from(h + 2 * MOTION_MARGIN),
    );
    let (cx, cy) = (wide / 2.0, tall / 2.0);
    // `on` counts the frames perspective has put out, from one.
    let frame = format!("(on-1+{})", piece.into);
    let track = |value: fn(&Transform) -> f64| over_time(keys, &frame, |k| value(&k.transform));
    let (px, py) = (track(|t| t.position_px().0), track(|t| t.position_px().1));
    let (ax, ay) = (track(|t| t.anchor_px().0), track(|t| t.anchor_px().1));
    let (sx, sy) = (track(|t| t.scale_factor().0), track(|t| t.scale_factor().1));
    let turn = track(|t| t.rotation_radians());
    let corner = |x: f64, y: f64| {
        let across = format!("{sx}*({:.3}-{ax})", x - cx);
        let down = format!("{sy}*({:.3}-{ay})", y - cy);
        (
            format!("{cx:.3}+{px}+{across}*cos({turn})-{down}*sin({turn})"),
            format!("{cy:.3}+{py}+{across}*sin({turn})+{down}*cos({turn})"),
        )
    };
    let corners = [
        corner(0.0, 0.0),
        corner(wide, 0.0),
        corner(0.0, tall),
        corner(wide, tall),
    ];
    let mut places = String::new();
    for (index, (x, y)) in corners.iter().enumerate() {
        let _ = write!(
            places,
            "x{index}={}:y{index}={}:",
            filter_value(x),
            filter_value(y)
        );
    }
    let mut out = vec![
        format!("pad=w={wide}:h={tall}:x=(ow-iw)/2:y=(oh-ih)/2:color=black@0"),
        format!("perspective={places}sense=destination:eval=frame:interpolation=cubic"),
    ];
    // `geq` counts its frames from nought.
    let frame = format!("(N+{})", piece.into);
    let opacity = over_time(keys, &frame, |k| k.transform.opacity_factor());
    if opacity.starts_with("if(") {
        out.push(format!(
            "geq=lum={p}:cb={p}:cr={p}:a={a}",
            p = filter_value("p(X,Y)"),
            a = filter_value(&format!("alpha(X,Y)*{opacity}"))
        ));
    } else if opacity != "1.000000" {
        out.push(format!("colorchannelmixer=aa={opacity}"));
    }
    out
}

/// FFmpeg's name for a blend mode, or none for the one that is just an overlay.
fn blend_name(mode: BlendMode) -> Option<&'static str> {
    match mode {
        BlendMode::Normal => None,
        BlendMode::Multiply => Some("multiply"),
        BlendMode::Screen => Some("screen"),
        BlendMode::Overlay => Some("overlay"),
        BlendMode::SoftLight => Some("softlight"),
        BlendMode::Add => Some("addition"),
        BlendMode::Darken => Some("darken"),
        BlendMode::Lighten => Some("lighten"),
        BlendMode::Difference => Some("difference"),
    }
}

/// The labels one blended layer is built between.
struct Layer<'a> {
    /// Everything composited so far.
    under: &'a str,
    /// The clip's own picture, at its own size, with its alpha.
    over: &'a str,
    /// What the result is called.
    out: &'a str,
    /// A number no other layer has, for the labels in between.
    n: usize,
}

/// Composite one clip onto the layers under it with a blend mode.
///
/// `blend` works on two whole frames and knows nothing of alpha, and a clip is neither
/// a whole frame nor opaque: it may be scaled down, keyed, masked, faded or part way
/// through its opacity. So the clip is first put where it goes on a transparent frame,
/// and that is taken apart: its alpha is what says where and how much of the blend is
/// used, and its colours, with the alpha dropped rather than multiplied in, are what is
/// blended. The blend is done over the whole frame in RGB, since multiplying two
/// chroma planes is not multiplying two colours, and the result is laid over the
/// layers under it through the clip's alpha. Where the clip is not, nothing changes.
///
/// The layers under are the first input to `blend` and the clip the second, because
/// the modes that are not symmetrical (overlay, soft light) turn on what is
/// underneath.
fn blended(filters: &mut String, layer: Layer<'_>, mode: &str, (x, y): (&str, &str), canvas: &str) {
    let Layer {
        under,
        over,
        out,
        n,
    } = layer;
    let _ = write!(
        filters,
        "color=c=black@0:{canvas},format=yuva420p[bc{n}];\
         [bc{n}][{over}]overlay=x={x}:y={y}:eval=init:eof_action=pass:format=auto,\
         split[bl{n}][bk{n}];\
         [bl{n}]alphaextract[ba{n}];\
         [bk{n}]format=gbrp[bo{n}];\
         [{under}]split[bu{n}][bv{n}];\
         [bu{n}]format=gbrp[bw{n}];\
         [bw{n}][bo{n}]blend=all_mode={mode}[bm{n}];\
         [bm{n}][ba{n}]alphamerge[bx{n}];\
         [bv{n}][bx{n}]overlay=eof_action=pass:format=auto[{out}];"
    );
}

fn retime(chain: &mut Vec<String>, piece: &Piece<'_>, still: bool, fps: &str, rate: Rational) {
    let clip = piece.clip;
    // A still is one frame held for as long as it is asked for; it has no speed.
    if clip.ramp != 0 && !still {
        // A speed that changes across the clip. Each frame of the media is put at
        // the moment of the timeline it is due, which is the clip's own rule for what
        // is showing when (`Clip::source_frame_at`) turned round: a share `v` of the
        // media has been covered after a share `u` of the clip where v = u + r(u² - u),
        // so u = (sqrt(q² + 4rv) - q) / 2r with q = 1 - r. The frame rate conform that
        // follows then picks, for every frame of the timeline, the frame of media
        // that had been reached by then.
        let r = units(clip.ramp);
        let q = 1.0 - r;
        let covered =
            rate.frames_to_seconds(clip.source_frame_at(piece.into) - clip.source.source_start());
        let whole = rate.frames_to_seconds(clip.source_duration().max(1));
        let length = rate.frames_to_seconds(clip.duration);
        let before = rate.frames_to_seconds(piece.into);
        chain.push(format!(
            "setpts=((sqrt({qq:.9}+{four_r:.9}*((PTS-STARTPTS)*TB+{covered:.6})/{whole:.6})-{q:.9})/{two_r:.9}*{length:.6}-{before:.6})/TB",
            qq = q * q,
            four_r = 4.0 * r,
            two_r = 2.0 * r,
        ));
    } else if clip.speed != MILLI && !still {
        chain.push(format!(
            "setpts=(PTS-STARTPTS)*{:.6}",
            1.0 / units(clip.speed)
        ));
    }
    chain.push(format!("fps={fps}"));
    if (clip.speed != MILLI || clip.ramp != 0) && !still {
        // A retimed stretch reads its media rounded up to a whole frame, and slowed
        // down that one extra frame is several on the timeline: at a tenth of the
        // speed, ten. Cut to the length the clip has, so nothing of it runs on into the
        // gap or the clip after it.
        chain.push(format!("trim=end_frame={}", piece.length));
    }
}

/// Everything done to one stretch of picture, up to but not including the overlay.
///
/// The order is the order things have to happen in. Interlacing is undone before
/// anything resamples the lines. The retime comes before the frame rate conform, so
/// the conform sees the speed the clip will play at. Noise and shake are taken out at
/// the source size, before the fit throws detail away. Colour is graded before the
/// pixel format gains an alpha channel, which `eq` would not carry. The key comes once
/// there is an alpha channel to cut into, and before the rotate, so the corners the
/// rotate leaves transparent are not keyed a second time.
fn video_chain(
    graph: &mut String,
    piece: &Piece<'_>,
    still: bool,
    fps: &str,
    (w, h): (u32, u32),
    rate: Rational,
    table: Option<&(PathBuf, String)>,
) {
    let clip = piece.clip;
    // A clip with keyframes has no one transform. Its picture is left as fitted here
    // and moved a frame at a time further down, so the steps that scale, turn and
    // fade a still clip have nothing to do.
    let t = if clip.keyframes.is_empty() {
        clip.transform
    } else {
        Transform::IDENTITY
    };
    let mut chain: Vec<String> = Vec::new();

    if let Some(Effect::ColorSpace { from }) = clip.effect(EffectKind::ColorSpace) {
        // First of all: everything after this, the grade included, is meant for
        // Rec. 709 pictures and would be working on the wrong colours otherwise.
        chain.extend(to_rec709(*from));
    }
    if clip.effect(EffectKind::Deinterlace).is_some() {
        chain.push("yadif".into());
    }
    retime(&mut chain, piece, still, fps, rate);
    for effect in &clip.effects {
        match effect {
            Effect::Denoise { strength } => {
                let spatial = units(*strength) * 8.0;
                let temporal = spatial * 1.5;
                chain.push(format!(
                    "hqdn3d={spatial:.3}:{:.3}:{temporal:.3}:{:.3}",
                    spatial * 0.75,
                    temporal * 0.75
                ));
            }
            Effect::Stabilize => chain.push("deshake".into()),
            // Named rather than swept up, here and in the two matches below, so that a
            // new effect does not compile until somebody has decided where in the chain
            // it goes. A wildcard would store it, validate it, show it in the panel and
            // quietly never render it.
            Effect::Deinterlace
            | Effect::ColorSpace { .. }
            | Effect::Color { .. }
            | Effect::Curves { .. }
            | Effect::Lut { .. }
            | Effect::Blur { .. }
            | Effect::Sharpen { .. }
            | Effect::ChromaKey { .. }
            | Effect::Mask { .. }
            | Effect::Text { .. }
            | Effect::Pan { .. }
            | Effect::Loudness { .. } => {}
        }
    }
    // Fit to the frame first, exactly as before transforms existed, so an identity
    // transform draws the picture it always drew. The transform then works in that
    // fitted space, which makes it mean the same thing whatever the source size is.
    chain.push(format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease"
    ));
    let (sx, sy) = t.scale_factor();
    if sx != 1.0 || sy != 1.0 {
        // Even and never zero: 4:2:0 chroma is sampled in pairs.
        chain.push(format!(
            "scale=w='max(2\\,trunc(iw*{sx:.6}/2)*2)':h='max(2\\,trunc(ih*{sy:.6}/2)*2)'"
        ));
    }
    chain.push("setsar=1".into());
    // A clip that reads a table carries its colour and tone curve in it, worked out
    // in scene light the way a master is; done again here they would be done twice.
    let baked = table.is_some();
    for effect in &clip.effects {
        match effect {
            Effect::Color { .. } | Effect::Curves { .. } if baked => {}
            Effect::Color {
                brightness,
                contrast,
                saturation,
                gamma,
            } => chain.push(format!(
                "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                units(*brightness),
                units(*contrast),
                units(*saturation),
                units(*gamma)
            )),
            // The path was checked when the effect was set: absolute, and free of
            // every character that would end the option or the filter.
            Effect::Lut { path } => chain.push(format!("lut3d=file='{path}'")),
            Effect::Blur { radius } => chain.push(format!("gblur=sigma={:.3}", units(*radius))),
            Effect::Sharpen { amount } => {
                chain.push(format!("unsharp=5:5:{:.3}:5:5:0", units(*amount)))
            }
            Effect::Curves {
                shadows,
                midtones,
                highlights,
                red,
                green,
                blue,
            } => chain.push(tone_curve(
                Tone {
                    shadows: *shadows,
                    midtones: *midtones,
                    highlights: *highlights,
                },
                [*red, *green, *blue],
            )),
            Effect::Deinterlace
            | Effect::ColorSpace { .. }
            | Effect::Denoise { .. }
            | Effect::Stabilize
            | Effect::ChromaKey { .. }
            | Effect::Mask { .. }
            | Effect::Text { .. }
            | Effect::Pan { .. }
            | Effect::Loudness { .. } => {}
        }
    }
    if clip.keyframes.first().is_some_and(|k| k.color.is_some()) {
        // A colour that changes over the clip: the same filter a colour effect is,
        // with each number worked out again for every frame. Where a still grade
        // would have gone, so everything after it sees a graded picture either way.
        // `eq` counts its frames from nought.
        let frame = format!("(n+{})", piece.into);
        let grade = |pick: fn(crate::effect::Grade) -> Milli| {
            filter_value(&over_time(&clip.keyframes, &frame, |k| {
                units(pick(k.color.unwrap_or(crate::effect::Grade::NEUTRAL)))
            }))
        };
        chain.push(format!(
            "eq=brightness={}:contrast={}:saturation={}:gamma={}:eval=frame",
            grade(|g| g.brightness),
            grade(|g| g.contrast),
            grade(|g| g.saturation),
            grade(|g| g.gamma)
        ));
    }
    match table {
        // To RGB by the file's own matrix and range and at sixteen bits, because a
        // log picture squeezed into eight has lost what the grade is about to
        // stretch; with its alpha kept, since a picture with holes in it has to still
        // have them afterwards; through the table; and back to the video the rest of
        // the graph expects, as Rec. 709.
        Some((path, decoding)) => chain.push(format!(
            "scale={decoding},format=gbrap16le,lut3d=file='{}':interp=tetrahedral,\
             scale=out_color_matrix=bt709:out_range=tv",
            path.display()
        )),
        None => append_color_nodes(&mut chain, &clip.color_nodes),
    }
    chain.push("format=yuva420p".into());
    if let Some(Effect::ChromaKey {
        color,
        similarity,
        blend,
    }) = clip.effect(crate::effect::EffectKind::ChromaKey)
    {
        chain.push(format!(
            "chromakey=0x{:02X}{:02X}{:02X}:{:.3}:{:.3}",
            color.r,
            color.g,
            color.b,
            units(*similarity),
            units(*blend)
        ));
    }
    if let Some(effect) = clip.effect(EffectKind::Mask) {
        // After the key, on the same alpha channel, so what the key removed stays
        // removed and the mask takes away more.
        chain.push(mask(effect));
    }
    if let Some(effect) = clip.effect(crate::effect::EffectKind::Text) {
        // After the key, so lettering is not keyed, and before the turn and the
        // fades, so it turns and fades as part of the picture it is on.
        chain.push(draw_text(
            effect,
            f64::from(h) * sy,
            title_font().as_deref(),
        ));
    }
    chain.extend(motion(piece, w, h));
    if t.rotation != 0 {
        // rotw and roth grow the frame to hold the turned picture, and the corners it
        // leaves behind stay transparent, so the layers under this one still show.
        let rad = t.rotation_radians();
        chain.push(format!(
            "rotate={rad:.9}:ow=rotw({rad:.9}):oh=roth({rad:.9}):c=none"
        ));
    }
    if t.opacity != MILLI {
        chain.push(format!("colorchannelmixer=aa={:.6}", t.opacity_factor()));
    }
    // On the alpha channel, so a fade reveals what is under the clip rather than
    // passing through black on the way.
    let fades = piece.fades(false);
    if let Some(clock) = piece.clock(&fades, rate) {
        chain.push(format!("setpts={clock}"));
    }
    if fades.fade_in > 0 {
        chain.push(format!(
            "fade=t=in:st=0:d={}:alpha=1",
            seconds(rate, fades.fade_in)
        ));
    }
    if fades.fade_out > 0 {
        chain.push(format!(
            "fade=t=out:st={}:d={}:alpha=1",
            seconds(rate, fades.fade_out_from),
            seconds(rate, fades.fade_out)
        ));
    }
    // Rounded to a whole tick, because `setpts` cuts a fraction off rather than
    // rounding it: a start of twenty frames is 0.833333 seconds, a hair under twenty
    // ticks, and without this the clip was put on a frame early.
    chain.push(format!(
        "setpts=PTS-STARTPTS+round({}/TB)",
        seconds(rate, piece.at)
    ));
    graph.push_str(&chain.join(","));
}

/// The filters that bring a source recorded in another colour space to Rec. 709.
///
/// The standard dynamic range ones are a matrix and a transfer curve, which FFmpeg's
/// own `colorspace` does. It is told what the source is rather than left to read the
/// file's tags, because a file that needs this is very often one whose tags are
/// missing. High dynamic range has to be tone mapped as well, squeezed into the
/// range a Rec. 709 picture has, and that takes `zscale`, which not every build of
/// FFmpeg has: a build without it fails the render and says which filter is missing.
fn to_rec709(from: SourceSpace) -> Vec<String> {
    let standard = |space: &str| {
        vec![
            "format=yuv420p".to_string(),
            format!("colorspace=all=bt709:iall={space}"),
        ]
    };
    let high_range = |transfer: &str| {
        vec![
            // Told to the picture rather than to zscale: given as zscale's own
            // input options the same values are refused as having no path between
            // them, and the picture's bit depth is left as it was recorded.
            format!(
                "setparams=color_primaries=bt2020:color_trc={transfer}:colorspace=bt2020nc:range=tv"
            ),
            "zscale=t=linear:npl=100".to_string(),
            "format=gbrpf32le".to_string(),
            "zscale=p=bt709".to_string(),
            "tonemap=tonemap=hable:desat=0".to_string(),
            "zscale=t=bt709:m=bt709:r=tv".to_string(),
            "format=yuv420p".to_string(),
        ]
    };
    match from {
        SourceSpace::Rec601Ntsc => standard("bt601-6-525"),
        SourceSpace::Rec601Pal => standard("bt601-6-625"),
        SourceSpace::Rec2020 => standard("bt2020"),
        SourceSpace::Rec2020Hlg => high_range("arib-std-b67"),
        SourceSpace::Rec2020Pq => high_range("smpte2084"),
    }
}

fn append_color_nodes(chain: &mut Vec<String>, nodes: &[crate::color::ColorNode]) {
    for node in nodes.iter().filter(|n| n.enabled) {
        use crate::color::ColorOperation;
        match &node.operation {
            ColorOperation::Balance {
                shadows,
                midtones,
                highlights,
            } if [shadows, midtones, highlights]
                .iter()
                .any(|w| w.strength > 0) =>
            {
                // A wheel moves the matching tonal knot on each RGB curve.
                // Black and white remain anchored, as in the curve editor.
                let [shadows, midtones, highlights] =
                    [shadows, midtones, highlights].map(|wheel| wheel.channels());
                let channels = std::array::from_fn(|i| Tone {
                    shadows: shadows[i],
                    midtones: midtones[i],
                    highlights: highlights[i],
                });
                chain.push(tone_curve(Tone::default(), channels));
            }
            ColorOperation::Correction { grade } if *grade != crate::Grade::NEUTRAL => {
                chain.push(format!(
                    "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                    units(grade.brightness),
                    units(grade.contrast),
                    units(grade.saturation),
                    units(grade.gamma)
                ));
            }
            ColorOperation::Curves {
                master,
                red,
                green,
                blue,
            } if [master, red, green, blue].iter().any(|t| !t.is_flat()) => {
                // FFmpeg's all option supplies defaults for unspecified channels. A master
                // followed by independent RGB corrections needs two successive filters.
                if !master.is_flat() {
                    chain.push(tone_curve(*master, [Tone::default(); 3]));
                }
                if [red, green, blue].iter().any(|t| !t.is_flat()) {
                    chain.push(tone_curve(Tone::default(), [*red, *green, *blue]));
                }
            }
            ColorOperation::Lut { path } => chain.push(format!("lut3d=file='{path}'")),
            _ => {}
        }
    }
}

/// How far the far end of a tone control moves its part of the curve: a fifth of the
/// whole range, which is a strong move and still leaves the curve a curve.
const CURVE_REACH: f64 = 0.2;

/// A master curve through five points: black and white where they were, and the
/// quarter, half and three quarter points moved by the three controls.
///
/// The same curve again for each channel that has one of its own, which FFmpeg applies
/// after the master. A channel left flat is left out, so a curve with no channel moved
/// is the filter it always was.
fn tone_curve(master: Tone, channels: [Tone; 3]) -> String {
    let moved = |at: f64, by: Milli| (at + units(by) * CURVE_REACH).clamp(0.0, 1.0);
    let points = |tone: Tone| {
        filter_value(&format!(
            "0/0 0.25/{:.4} 0.5/{:.4} 0.75/{:.4} 1/1",
            moved(0.25, tone.shadows),
            moved(0.5, tone.midtones),
            moved(0.75, tone.highlights)
        ))
    };
    let mut options = vec![format!("all={}", points(master))];
    for (name, tone) in ["r", "g", "b"].into_iter().zip(channels) {
        if !tone.is_flat() {
            options.push(format!("{name}={}", points(tone)));
        }
    }
    format!("curves={}", options.join(":"))
}

/// The `geq` that multiplies a picture's alpha by a mask.
///
/// `d` is how far a pixel is from the centre of the shape, as a share of the way to
/// its edge: the larger of the two axes for a rectangle, the two together for an
/// ellipse. Inside the shape it is under one. The feather is the stretch of that, from
/// the edge inwards, over which the mask comes up from nothing.
fn mask(effect: &Effect) -> String {
    let Effect::Mask {
        shape,
        points,
        x,
        y,
        width,
        height,
        feather,
        invert,
    } = effect
    else {
        unreachable!("asked to cut a mask from an effect that is not one");
    };
    if *shape == MaskShape::Polygon {
        return polygon_mask(points, *invert);
    }
    let across = format!("abs(X-W*{:.4})/(W*{:.4})", units(*x), units(*width) / 2.0);
    let down = format!("abs(Y-H*{:.4})/(H*{:.4})", units(*y), units(*height) / 2.0);
    let d = match shape {
        MaskShape::Rectangle => format!("max({across},{down})"),
        MaskShape::Ellipse => format!("hypot({across},{down})"),
        MaskShape::Polygon => unreachable!("a polygon is cut from its points, above"),
    };
    let inside = if *feather == 0 {
        format!("lte({d},1)")
    } else {
        format!("clip((1-{d})/{:.4},0,1)", units(*feather))
    };
    let shown = if *invert {
        format!("(1-{inside})")
    } else {
        inside
    };
    // Every plane has to be named or `geq` makes it up from the others, so the
    // picture's own planes are passed through as they are.
    format!(
        "geq=lum={p}:cb={p}:cr={p}:a={a}",
        p = filter_value("p(X,Y)"),
        a = filter_value(&format!("alpha(X,Y)*{shown}"))
    )
}

/// The `geq` that keeps what is inside a polygon.
///
/// The even-odd rule: a pixel is inside when a line from it out to the left crosses the
/// outline an odd number of times. Each side contributes one when the pixel's row lies
/// between its two ends and the pixel is to the left of it there. A side that runs
/// along a row never counts, and is left out: its slope would be a division by nothing.
fn polygon_mask(points: &[crate::effect::Point], invert: bool) -> String {
    let mut crossings: Vec<String> = Vec::new();
    for (index, a) in points.iter().enumerate() {
        let b = points[(index + 1) % points.len()];
        if a.y == b.y {
            continue;
        }
        let (ax, ay, bx, by) = (units(a.x), units(a.y), units(b.x), units(b.y));
        crossings.push(format!(
            "abs(gt(H*{ay:.4},Y)-gt(H*{by:.4},Y))*lt(X,W*{ax:.4}+(Y-H*{ay:.4})*W*{:.4}/(H*{:.4}))",
            bx - ax,
            by - ay
        ));
    }
    let inside = if crossings.is_empty() {
        // Every point on one row: a line, which encloses nothing.
        "0".to_string()
    } else {
        format!("mod({},2)", crossings.join("+"))
    };
    let shown = if invert {
        format!("(1-{inside})")
    } else {
        inside
    };
    format!(
        "geq=lum={p}:cb={p}:cr={p}:a={a}",
        p = filter_value("p(X,Y)"),
        a = filter_value(&format!("alpha(X,Y)*{shown}"))
    )
}

/// The `drawtext` that puts a text effect on a picture.
///
/// Placed by expressions over the picture it is drawn on, whose size is not known
/// here: it is whatever the fit made of the source. Sized by a number and not an
/// expression, against `height`, the frame's height times the clip's own zoom, so a
/// title is the same size on every clip of a sequence whatever shape its media is and
/// grows when its clip does. `drawtext` does take an expression for a size, but with
/// some fonts (the system's Helvetica among them) it then fails to start at all.
fn draw_text(effect: &Effect, height: f64, font: Option<&Path>) -> String {
    let Effect::Text {
        text,
        size,
        color,
        x,
        y,
        plate,
        font: family,
    } = effect
    else {
        unreachable!("asked to draw an effect that is not text");
    };
    let mut options = Vec::new();
    if let Some(family) = family {
        // By name, and found by FFmpeg's own font matching among what is installed.
        // A hyphen in a font pattern starts a size, so one in a name is escaped for
        // the matcher before the whole is escaped for the filter.
        options.push(format!(
            "font={}",
            filter_value(&family.replace('-', "\\-"))
        ));
    } else if let Some(font) = font {
        options.push(format!(
            "fontfile={}",
            filter_value(&font.to_string_lossy())
        ));
    }
    options.push(format!("text={}", filter_value(text)));
    // Taken as written: without this `%{...}` in a title would be run as a function.
    options.push("expansion=none".into());
    let size = (height * units(*size)).round().max(1.0);
    options.push(format!("fontsize={size}"));
    options.push(format!(
        "fontcolor=0x{:02X}{:02X}{:02X}",
        color.r, color.g, color.b
    ));
    options.push(format!("x=(w-text_w)*{:.3}", units(*x)));
    options.push(format!("y=(h-text_h)*{:.3}", units(*y)));
    options.push(format!("line_spacing={}", (size * 0.2).round()));
    if *plate > 0 {
        let margin = (size * 0.3).round().max(1.0);
        options.push(format!(
            "box=1:boxcolor=0x000000@{:.3}:boxborderw={margin}",
            units(*plate)
        ));
    }
    format!("drawtext={}", options.join(":"))
}

/// A string as the value of a filter's option, so that the filter is handed exactly
/// these characters whatever they are.
///
/// A filter graph is read twice. The graph reads it first, taking `,` `;` `[` `]` as
/// its own and stripping one level of quotes and backslashes; the filter then reads
/// what is left, taking `:` as the end of an option and stripping another. So the
/// value is escaped for the filter, then that is escaped again for the graph. Every
/// character either reader gives a meaning to gets a backslash, rather than the whole
/// being quoted: inside quotes a quote cannot be written at all, and titles have
/// apostrophes in them.
fn filter_value(raw: &str) -> String {
    let once = backslashed(raw, &['\\', '\'', ':']);
    backslashed(&once, &['\\', '\'', ',', ';', '[', ']', ' ', '\n'])
}

fn backslashed(raw: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for c in raw.chars() {
        if special.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A font to draw text in: the one named by `STUDIO_FONT`, or the first of the
/// system's own plain sans serifs that is there. None leaves FFmpeg to find one,
/// which works only where it was built with a font configuration.
///
/// One font and not a choice of them, for now: a font named in the document has to be
/// on every machine that opens it, and that is a thing to solve on purpose (packaging
/// already collects media and could collect fonts) rather than by storing a path.
pub fn title_font() -> Option<PathBuf> {
    const KNOWN: &[&str] = &[
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "C:/Windows/Fonts/arial.ttf",
    ];
    std::env::var_os("STUDIO_FONT")
        .map(PathBuf::from)
        .into_iter()
        .chain(KNOWN.iter().map(PathBuf::from))
        .find(|font| font.is_file())
}

/// Everything done to one stretch of sound, up to but not including the mix.
///
/// `n` is a number no other stretch has, for the labels a ramp needs inside it.
fn audio_chain(graph: &mut String, piece: &Piece<'_>, rate: Rational, sr: u32, n: usize) {
    let clip = piece.clip;
    let mut chain = vec![
        format!("aresample={sr}"),
        "aformat=sample_fmts=fltp:channel_layouts=stereo".to_string(),
        "asetpts=PTS-STARTPTS".to_string(),
    ];
    if clip.ramp == 0 {
        chain.extend(tempo(clip.speed));
    } else {
        chain.push(ramped_sound(piece, rate, n));
    }
    if clip.speed != MILLI || clip.ramp != 0 {
        // The same over-read as the picture's, which for sound would be heard under
        // whatever comes next on the track.
        chain.push(format!("atrim=end={}", seconds(rate, piece.length)));
    }
    if clip.gain != 0 {
        chain.push(format!("volume={:.3}dB", units(clip.gain)));
    }
    for effect in &clip.effects {
        match effect {
            Effect::Pan { balance } => {
                // Turning to one side takes the other side down and leaves the near
                // side as it was, which is what a balance control does: nothing gets
                // louder, so nothing clips.
                let b = units(*balance);
                let (left, right) = ((1.0 - b).min(1.0), (1.0 + b).min(1.0));
                chain.push(format!("pan=stereo|c0={left:.3}*c0|c1={right:.3}*c1"));
            }
            Effect::Loudness { target_lufs } => {
                chain.push(format!(
                    "loudnorm=I={:.1}:TP=-1.5:LRA=11",
                    units(*target_lufs)
                ));
                // The normaliser works at 192 kHz and hands that back.
                chain.push(format!("aresample={sr}"));
            }
            Effect::Deinterlace
            | Effect::Denoise { .. }
            | Effect::Stabilize
            | Effect::Color { .. }
            | Effect::Lut { .. }
            | Effect::Blur { .. }
            | Effect::Sharpen { .. }
            | Effect::ColorSpace { .. }
            | Effect::Curves { .. }
            | Effect::Mask { .. }
            | Effect::ChromaKey { .. }
            | Effect::Text { .. } => {}
        }
    }
    let fades = piece.fades(true);
    let clock = piece.clock(&fades, rate);
    if let Some(clock) = &clock {
        chain.push(format!("asetpts={clock}"));
    }
    if fades.fade_in > 0 {
        chain.push(format!(
            "afade=t=in:st=0:d={}",
            seconds(rate, fades.fade_in)
        ));
    }
    if fades.fade_out > 0 {
        chain.push(format!(
            "afade=t=out:st={}:d={}",
            seconds(rate, fades.fade_out_from),
            seconds(rate, fades.fade_out)
        ));
    }
    if clock.is_some() {
        // The mix lines sounds up by their timestamps, so back onto the output's clock.
        chain.push("asetpts=PTS-STARTPTS".to_string());
    }
    chain.push(format!("adelay={}S:all=1", samples(rate, piece.at, sr)));
    graph.push_str(&chain.join(","));
}

/// The filters that change a sound's speed without changing its pitch.
///
/// The sound of a ramped stretch: cut into short lengths, each played at the speed
/// the clip has there, and joined again.
///
/// The filter that changes a sound's speed without changing its pitch takes one speed
/// for the whole of what it is given, so a speed that changes has to be handed over a
/// little at a time. A quarter of a second or so each: short enough that the steps
/// from one to the next are not heard as steps, and long enough for the filter to
/// work with. Each length is exactly the media the picture reads over the same
/// frames, so the two stay together to the frame however long the clip is.
fn ramped_sound(piece: &Piece<'_>, rate: Rational, n: usize) -> String {
    let clip = piece.clip;
    // Frames of timeline to a length, and no more than sixty-four lengths.
    let quarter = (rate.micros_to_frames_floor(250_000)).max(1);
    let step = quarter.max((piece.length + 63) / 64).max(1);
    let edges: Vec<Frame> = (0..piece.length)
        .step_by(usize::try_from(step).unwrap_or(1))
        .chain([piece.length])
        .collect();
    let lengths = edges.len() - 1;
    let read = |frames: Frame| {
        clip.source_frame_at(piece.into + frames) - clip.source_frame_at(piece.into)
    };
    let mut out = format!("asplit={lengths}");
    for index in 0..lengths {
        let _ = write!(out, "[rs{n}_{index}]");
    }
    let mut joined = String::new();
    for (index, pair) in edges.windows(2).enumerate() {
        let (from, to) = (read(pair[0]), read(pair[1]));
        // What this length has to be squeezed or stretched by to last as long on the
        // timeline as the frames it covers.
        let factor = rate.frames_to_seconds((to - from).max(1))
            / rate.frames_to_seconds((pair[1] - pair[0]).max(1));
        let speed = ((factor * f64::from(MILLI)).round() as Milli).max(1);
        // A length that happens to play at its own speed needs nothing done, and a
        // chain has to have something in it.
        let retime = match tempo(speed) {
            steps if steps.is_empty() => "anull".to_string(),
            steps => steps.join(","),
        };
        let _ = write!(
            out,
            ";[rs{n}_{index}]atrim=start={}:end={},asetpts=PTS-STARTPTS,{}[rt{n}_{index}]",
            seconds(rate, from),
            seconds(rate, to.max(from + 1)),
            retime
        );
        let _ = write!(joined, "[rt{n}_{index}]");
    }
    let _ = write!(out, ";{joined}concat=n={lengths}:v=0:a=1");
    out
}

/// One `atempo` is only trusted between half and double speed, so a larger change is
/// made of several: four times as fast is twice as fast, twice.
fn tempo(speed: Milli) -> Vec<String> {
    let mut left = units(speed);
    let mut out = Vec::new();
    if speed == MILLI {
        return out;
    }
    while left > 2.0 {
        out.push("atempo=2.0".to_string());
        left /= 2.0;
    }
    while left < 0.5 {
        out.push("atempo=0.5".to_string());
        left /= 0.5;
    }
    out.push(format!("atempo={left:.6}"));
    out
}

/// The height of a proxy's picture. Small enough to decode in real time on a laptop
/// from footage that would not, and large enough to judge focus and framing by.
pub const PROXY_HEIGHT: u32 = 540;

/// Arguments that make a proxy of one media file: a smaller, lighter copy with the
/// same length and frame rate, so that every frame of it is the same moment as the
/// same frame of the original and the viewer can play one for the other.
///
/// H.264 with a keyframe every half second or so, because a proxy is scrubbed far
/// more than it is played and a scrub can only land on a keyframe quickly. Never
/// larger than the original: a file already smaller than a proxy is left its size.
pub fn proxy_plan(
    media: &crate::model::MediaAsset,
    rate: Rational,
    output: &Path,
) -> Result<RenderPlan, RenderError> {
    if !media.path.starts_with('/') {
        return Err(RenderError::RelativePath(media.path.clone()));
    }
    if !output.is_absolute() {
        return Err(RenderError::RelativePath(output.display().to_string()));
    }
    if media.video.is_none() || media.kind == MediaKind::Image {
        return Err(invalid(
            "only media with a moving picture has a proxy: a still or a sound plays as it is",
        ));
    }
    let duration_us = media.duration_us.unwrap_or(0).max(1);
    let mut args = common_args();
    args.extend(strings(&["-progress", "pipe:1", "-nostats", "-i"]));
    args.push(format!("file:{}", media.path));
    args.extend(strings(&["-map", "0:v:0", "-map", "0:a?", "-vf"]));
    args.push(format!(
        "scale=-2:{}",
        filter_value(&format!("min({PROXY_HEIGHT},ih)"))
    ));
    args.extend(strings(&[
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "24",
        "-g",
        "12",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-movflags",
        "+faststart",
    ]));
    args.push(format!("file:{}", output.display()));
    Ok(RenderPlan {
        managed: None,
        args,
        duration_frames: rate.micros_to_frames_floor(duration_us),
        duration_us,
        cleanup: Vec::new(),
    })
}

fn common_args() -> Vec<String> {
    strings(&["-hide_banner", "-nostdin", "-v", "error", "-y"])
}

pub fn plan(
    project: &Project,
    sequence: &Sequence,
    settings: &RenderSettings,
    output: &Path,
) -> Result<RenderPlan, RenderError> {
    plan_picture(project, sequence, settings, output, false)
}

pub fn plan_picture(
    project: &Project,
    sequence: &Sequence,
    settings: &RenderSettings,
    output: &Path,
    review: bool,
) -> Result<RenderPlan, RenderError> {
    let window = window_of(sequence, settings.range)?;
    if !output.is_absolute() {
        return Err(RenderError::RelativePath(output.display().to_string()));
    }
    let encode = encoder_args(settings)?;
    let tags = metadata_args(settings, sequence.format.frame_rate)?;

    let rate = sequence.format.frame_rate;
    let length_s = seconds(rate, window.len());
    let fps = format!("{}/{}", rate.num, rate.den);
    let Graph {
        mut inputs,
        mut filters,
        mut video,
        managed,
        audio,
    } = build(
        project,
        sequence,
        window,
        true,
        review,
        !review && settings.codec.is_prores(),
    )?;

    let subtitles = match &settings.subtitles {
        Some(subtitles) if !subtitle_path_ok(&subtitles.path) => {
            return Err(invalid(
                "subtitles are an absolute path to an .srt, .vtt or .ass file",
            ));
        }
        other => other.as_ref(),
    };
    // The subtitle file's times are the timeline's. A range starts its output at
    // zero, so what is `start` frames into the timeline is at zero there.
    let offset = seconds(rate, window.start);
    let mut soft = None;
    match subtitles {
        Some(Subtitles { path, burn: true }) => {
            // Drawn on the finished picture, over every layer. The picture is put on
            // the timeline's clock for as long as it takes to find the right line,
            // and back on the output's straight after.
            let _ = write!(
                filters,
                "[{video}]setpts=PTS+round({offset}/TB),subtitles=filename={},setpts=PTS-round({offset}/TB)[subbed];",
                filter_value(path)
            );
            video = "subbed".to_string();
        }
        Some(Subtitles { path, burn: false }) => {
            // One more input, read from where the range starts, and mapped below as
            // a stream of its own.
            soft = Some(inputs.iter().filter(|a| *a == "-i").count());
            inputs.extend(strings(&["-ss", &offset, "-t", &length_s, "-i"]));
            inputs.push(format!("file:{path}"));
        }
        None => {}
    }

    let pix_fmt = if settings.codec.is_prores() {
        "yuv422p10le"
    } else {
        "yuv420p"
    };
    if managed.as_ref().is_some_and(|frames| frames.piped) {
        let _ = write!(filters, "[{video}]scale=out_color_matrix=bt709:in_range=pc:out_range=tv,format={pix_fmt}[vout];");
    } else {
        let _ = write!(filters, "[{video}]format={pix_fmt}[vout];");
    }
    let mix_inputs: String = audio.iter().map(|l| format!("[{l}]")).collect();
    let _ = write!(
        filters,
        "{mix_inputs}amix=inputs={}:duration=first:dropout_transition=0:normalize=0[aout]",
        audio.len()
    );

    let mut args = common_args();
    args.extend(strings(&["-progress", "pipe:1", "-nostats"]));
    args.extend(inputs);
    args.extend(strings(&["-filter_complex", &filters]));
    args.extend(strings(&["-map", "[vout]", "-map", "[aout]"]));
    if let Some(index) = soft {
        // mov_text is the one kind of subtitle MP4 and MOV both carry, and every
        // codec here is written to one of the two.
        args.extend(strings(&[
            "-map",
            &format!("{index}:s:0"),
            "-c:s",
            "mov_text",
        ]));
    }
    args.extend(strings(&["-r", &fps, "-t", &length_s]));
    args.extend(encode);
    args.extend(tags);
    if managed.is_some() {
        if settings.codec.is_prores() {
            args.extend(strings(&[
                "-bsf:v",
                "prores_metadata=color_primaries=bt709:color_trc=bt709:colorspace=bt709",
            ]));
        }
        args.extend(strings(&[
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
        ]));
    }
    args.push(format!("file:{}", output.display()));

    Ok(RenderPlan {
        managed,
        args,
        duration_frames: window.len(),
        duration_us: (rate.frames_to_seconds(window.len()) * 1_000_000.0).round() as Micros,
        cleanup: Vec::new(),
    })
}

/// Arguments that write one frame of the sequence to an image file.
///
/// The same graph as a render, over a window one frame long and without the sound, so
/// a still is the frame the render would have made rather than an approximation of it.
/// The format follows the extension: PNG, or JPEG for .jpg.
pub fn still_plan(
    project: &Project,
    sequence: &Sequence,
    frame: Frame,
    output: &Path,
) -> Result<Vec<String>, RenderError> {
    let plan = still_render_plan(project, sequence, frame, output)?;
    if plan.managed.as_ref().is_some_and(|frames| frames.piped) {
        return Err(invalid("managed stills require the color renderer"));
    }
    Ok(plan.args)
}

pub fn still_render_plan(
    project: &Project,
    sequence: &Sequence,
    frame: Frame,
    output: &Path,
) -> Result<RenderPlan, RenderError> {
    let total = sequence.duration();
    if total == 0 {
        return Err(RenderError::EmptyTimeline);
    }
    if !output.is_absolute() {
        return Err(RenderError::RelativePath(output.display().to_string()));
    }
    if frame < 0 || frame >= total {
        return Err(invalid("that frame is past the end of the timeline"));
    }
    let extension = output
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let image = match extension.as_str() {
        "png" => strings(&["-c:v", "png"]),
        "jpg" | "jpeg" => strings(&["-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj420p"]),
        _ => return Err(invalid("a still is a .png or a .jpg")),
    };
    let window = Window {
        start: frame,
        end: frame + 1,
    };
    let Graph {
        inputs,
        mut filters,
        video,
        managed,
        ..
    } = build(project, sequence, window, false, false, false)?;
    // Flattened onto the black canvas already, so the alpha is spent and plain RGB is
    // what an image file wants.
    let piped = managed.as_ref().is_some_and(|frames| frames.piped);
    let precision = if piped && extension == "png" {
        "rgb48be"
    } else {
        "rgb24"
    };
    let _ = write!(filters, "[{video}]format={precision}[vout]");

    let mut args = common_args();
    args.extend(inputs);
    args.extend(strings(&["-filter_complex", &filters]));
    args.extend(strings(&[
        "-map",
        "[vout]",
        "-frames:v",
        "1",
        "-update",
        "1",
    ]));
    args.extend(image);
    // Said in the file, so that what reads it reads it as what it is.
    if managed.is_some() {
        args.extend(strings(&[
            "-color_primaries",
            "bt709",
            "-color_trc",
            "iec61966-2-1",
        ]));
    }
    args.push(format!("file:{}", output.display()));
    Ok(RenderPlan {
        managed,
        args,
        duration_frames: 1,
        duration_us: sequence.format.frame_rate.frames_to_micros(1),
        cleanup: vec![],
    })
}

/// The encoder and its settings for one codec, quality and encoder choice.
fn encoder_args(settings: &RenderSettings) -> Result<Vec<String>, RenderError> {
    use Encoder::{Hardware, Software};
    use Quality::{Draft, High, Standard};
    if settings.codec.is_prores()
        && (settings.video_kbps.is_some()
            || settings.audio_kbps.is_some()
            || settings.keyframe_interval.is_some())
    {
        // Said, not ignored: a caller who asked for 8 megabits and got 180 would
        // find out from the size of the file.
        return Err(invalid(
            "ProRes has no bitrate or keyframe interval to set: its profile fixes the rate and every frame is a keyframe",
        ));
    }
    let within = |value: Option<u32>, low: u32, high: u32, what: &str| match value {
        Some(v) if !(low..=high).contains(&v) => {
            Err(invalid(format!("{what} is from {low} to {high}")))
        }
        other => Ok(other),
    };
    let video_kbps = within(
        settings.video_kbps,
        MIN_VIDEO_KBPS,
        MAX_VIDEO_KBPS,
        "videoKbps",
    )?;
    let audio_kbps = within(
        settings.audio_kbps,
        MIN_AUDIO_KBPS,
        MAX_AUDIO_KBPS,
        "audioKbps",
    )?;
    let keyframes = within(
        settings.keyframe_interval,
        1,
        MAX_KEYFRAME_INTERVAL,
        "keyframeInterval",
    )?;
    let audio_rate = match (audio_kbps, settings.quality) {
        (Some(kbps), _) => format!("{kbps}k"),
        (None, Draft) => "160k".to_string(),
        (None, Standard) => "256k".to_string(),
        (None, High) => "320k".to_string(),
    };
    // A rate in place of a quality: the average is the rate asked for, and the peak is
    // held to half as much again over a two second buffer, which is what a delivery
    // spec that names a bitrate means by one.
    let rate_args = |kbps: u32| {
        vec![
            "-b:v".to_string(),
            format!("{kbps}k"),
            "-maxrate".to_string(),
            format!("{}k", kbps + kbps / 2),
            "-bufsize".to_string(),
            format!("{}k", kbps * 2),
        ]
    };
    if settings.encoder == Hardware {
        if settings.codec.is_prores() {
            return Err(invalid(
                "ProRes is encoded in software; choose software, or H.264 or H.265",
            ));
        }
        if !cfg!(target_os = "macos") {
            return Err(invalid("hardware encoding needs a Mac"));
        }
    }
    let video: Vec<String> = match (settings.codec, settings.encoder) {
        (VideoCodec::H264, Software) => {
            let (preset, crf) = match settings.quality {
                Draft => ("veryfast", "28"),
                Standard => ("medium", "23"),
                High => ("medium", "18"),
            };
            let mut args = strings(&["-c:v", "libx264", "-preset", preset]);
            match video_kbps {
                Some(kbps) => args.extend(rate_args(kbps)),
                None => args.extend(strings(&["-crf", crf])),
            }
            args
        }
        (VideoCodec::Hevc, Software) => {
            let (preset, crf) = match settings.quality {
                Draft => ("veryfast", "30"),
                Standard => ("medium", "26"),
                High => ("medium", "22"),
            };
            // hvc1 rather than the encoder's own hev1: it is the tag QuickTime and
            // everything built on it will open.
            let mut args = strings(&["-c:v", "libx265", "-preset", preset]);
            match video_kbps {
                Some(kbps) => args.extend(rate_args(kbps)),
                None => args.extend(strings(&["-crf", crf])),
            }
            args.extend(strings(&["-tag:v", "hvc1"]));
            args
        }
        (codec @ (VideoCodec::H264 | VideoCodec::Hevc), Hardware) => {
            // VideoToolbox takes a quality from 1 to 100 rather than a rate factor.
            let q = match settings.quality {
                Draft => "40",
                Standard => "55",
                High => "70",
            };
            let mut args = if codec == VideoCodec::H264 {
                strings(&["-c:v", "h264_videotoolbox"])
            } else {
                strings(&["-c:v", "hevc_videotoolbox", "-tag:v", "hvc1"])
            };
            match video_kbps {
                Some(kbps) => args.extend(rate_args(kbps)),
                None => args.extend(strings(&["-q:v", q])),
            }
            args
        }
        (VideoCodec::ProRes422Hq, _) => {
            strings(&["-c:v", "prores_ks", "-profile:v", "3", "-vendor", "apl0"])
        }
        (VideoCodec::ProRes422Proxy, _) => {
            strings(&["-c:v", "prores_ks", "-profile:v", "0", "-vendor", "apl0"])
        }
    };
    let mut args = video;
    if let Some(interval) = keyframes {
        // Scene-cut keyframes are left on: this is the longest gap, not the only one.
        args.extend(strings(&["-g", &interval.to_string()]));
    }
    if settings.codec.is_prores() {
        args.extend(strings(&["-c:a", "pcm_s24le"]));
    } else {
        args.extend(strings(&[
            "-c:a",
            "aac",
            "-b:a",
            &audio_rate,
            "-movflags",
            "+faststart",
        ]));
    }
    Ok(args)
}

/// What is written into the file beside the picture and the sound.
fn metadata_args(settings: &RenderSettings, rate: Rational) -> Result<Vec<String>, RenderError> {
    let mut args = Vec::new();
    if let Some(title) = settings
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        if title.chars().count() > 256 || title.chars().any(char::is_control) {
            return Err(invalid("a title is at most 256 characters, on one line"));
        }
        // One argument, so nothing in the title can be read as another option.
        args.extend(strings(&["-metadata", &format!("title={title}")]));
    }
    if let Some(timecode) = settings
        .start_timecode
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        if parse_timecode(timecode, rate).is_none() {
            return Err(invalid(format!(
                "{timecode} is not a timecode; write it as 01:00:00:00"
            )));
        }
        args.extend(strings(&["-timecode", timecode]));
    }
    Ok(args)
}

/// Parse one line of FFmpeg `-progress` output into microseconds written so far.
pub fn parse_progress(line: &str) -> Option<Micros> {
    let value = line.strip_prefix("out_time_us=")?;
    value.trim().parse().ok().filter(|us: &Micros| *us >= 0)
}

/// How far the picture's centre sits from the middle of the frame, in frame pixels.
///
/// `position` places the clip's anchor, Premiere's convention, so moving the anchor
/// alone moves the picture. Scale and rotation turn about that anchor, but FFmpeg's
/// `rotate` turns about the picture's own centre, so the difference between the two is
/// worked out here and the overlay does the moving.
fn centre_offset(t: Transform) -> (f64, f64) {
    let (sx, sy) = t.scale_factor();
    let (ax, ay) = t.anchor_px();
    let (px, py) = t.position_px();
    // The anchor travels with the picture when it is scaled.
    let (gx, gy) = (ax * sx, ay * sy);
    // Clockwise, because y counts downwards here.
    let (sin, cos) = t.rotation_radians().sin_cos();
    (px - (gx * cos - gy * sin), py - (gx * sin + gy * cos))
}

/// An overlay coordinate: centred in the frame, then shifted by the transform.
///
/// The picture's size is left to FFmpeg (`w`, `h`) rather than worked out here, because
/// the real size after a camera's rotation metadata is only known once the file is
/// decoded, and the stored dimensions would fit a sideways clip wrong.
fn placed(frame: &str, picture: &str, delta: f64) -> String {
    if delta == 0.0 {
        format!("({frame}-{picture})/2")
    } else {
        format!("({frame}-{picture})/2{delta:+.3}")
    }
}

/// Seconds with microsecond precision. Floats only exist here, at the tool boundary.
fn seconds(rate: Rational, frames: Frame) -> String {
    format!("{:.6}", rate.frames_to_seconds(frames))
}

/// Exact sample offset for a frame, so audio lines up with video on any frame rate.
fn samples(rate: Rational, frames: Frame, sample_rate: u32) -> i64 {
    let value =
        i128::from(frames) * i128::from(rate.den) * i128::from(sample_rate) / i128::from(rate.num);
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::EditCommand;
    use crate::ids::ClipId;
    use crate::model::{Offset, Scale};
    use crate::testing::sample_edit;

    fn h264() -> RenderSettings {
        RenderSettings::new(VideoCodec::H264)
    }

    #[test]
    fn plans_one_input_per_enabled_clip() {
        let project = sample_edit();
        let plan = plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("/out/cut.mp4"),
        )
        .unwrap();
        // Two lavfi bases plus two video and two audio clip inputs.
        assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 6);
        assert_eq!(plan.duration_frames, 124);
        assert_eq!(plan.args.last().unwrap(), "file:/out/cut.mp4");
        let graph = &plan.args[plan
            .args
            .iter()
            .position(|a| a == "-filter_complex")
            .unwrap()
            + 1];
        assert!(
            graph.contains("setpts=PTS-STARTPTS+round(0.500000/TB)"),
            "{graph}"
        );
        assert!(graph.contains("adelay=24000S:all=1"), "{graph}");
        assert!(graph.contains("amix=inputs=3"));
    }

    #[test]
    fn seeks_to_source_start() {
        let project = sample_edit();
        let plan = plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("/out/cut.mp4"),
        )
        .unwrap();
        let seeks: Vec<_> = plan
            .args
            .windows(2)
            .filter(|w| w[0] == "-ss")
            .map(|w| w[1].as_str())
            .collect();
        assert_eq!(seeks, vec!["0.250000", "0.000000", "0.250000", "0.000000"]);
    }

    #[test]
    fn disabled_tracks_are_left_out() {
        let mut project = sample_edit();
        project.first_sequence_mut().tracks[1].enabled = false;
        let plan = plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("/out/cut.mp4"),
        )
        .unwrap();
        assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 4);
    }

    #[test]
    fn empty_timeline_is_an_error() {
        let project = crate::testing::project_with(vec![]);
        assert_eq!(
            plan(
                &project,
                project.first_sequence(),
                &h264(),
                Path::new("/out/x.mp4")
            ),
            Err(RenderError::EmptyTimeline)
        );
    }

    #[test]
    fn ntsc_sample_offsets_are_exact() {
        // 24 frames at 24000/1001 last exactly 1.001 s, which is 48_048 samples at 48 kHz.
        assert_eq!(samples(Rational::new(24000, 1001), 24, 48_000), 48_048);
    }

    /// The filter graph for `sample_edit` after transforming its first V1 clip. The
    /// command is built from the clip id, because ids are fresh on every fixture.
    fn with_transform(build: impl FnOnce(ClipId) -> EditCommand) -> String {
        let project = sample_edit();
        let command = build(project.first_sequence().tracks[0].clips[0].id);
        let project = crate::edit::apply(&project, &command).unwrap().0;
        let plan = plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("/out/cut.mp4"),
        )
        .unwrap();
        let i = plan
            .args
            .iter()
            .position(|a| a == "-filter_complex")
            .unwrap();
        plan.args[i + 1].clone()
    }

    /// A command that changes nothing, for checking the untransformed graph.
    fn untouched(clip: ClipId) -> EditCommand {
        EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: None,
        }
    }

    #[test]
    fn an_untransformed_clip_runs_the_filters_it_always_did() {
        let graph = with_transform(untouched);
        assert!(!graph.contains("rotate="), "{graph}");
        assert!(!graph.contains("colorchannelmixer"), "{graph}");
        // One scale per video clip: the fit, and no transform pass on top of it.
        assert_eq!(graph.matches("scale=").count(), 2, "{graph}");
        assert!(graph.contains("overlay=x=(W-w)/2:y=(H-h)/2:"), "{graph}");
    }

    #[test]
    fn a_clip_is_overlaid_at_its_own_size_so_the_layer_under_it_shows() {
        // The old graph padded every clip out to the frame with opaque black, which made
        // the highest track cover everything below it. Nothing may pad any more.
        let graph = with_transform(untouched);
        assert!(!graph.contains("pad="), "{graph}");
    }

    #[test]
    fn scale_rotation_and_opacity_each_add_their_filter() {
        let graph = with_transform(|clip| EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: None,
            scale: Some(Scale { x: 500, y: 250 }),
            rotation: Some(30 * MILLI),
            anchor: None,
            opacity: Some(800),
        });
        assert!(graph.contains("trunc(iw*0.500000/2)*2"), "{graph}");
        assert!(graph.contains("trunc(ih*0.250000/2)*2"), "{graph}");
        assert!(graph.contains("rotate=0.523598776"), "{graph}");
        assert!(graph.contains("c=none"), "transparent corners: {graph}");
        assert!(graph.contains("colorchannelmixer=aa=0.800000"), "{graph}");
    }

    #[test]
    fn position_shifts_the_overlay_from_the_centre() {
        let graph = with_transform(|clip| EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: Some(Offset {
                x: 40 * MILLI,
                y: -10 * MILLI,
            }),
            scale: None,
            rotation: None,
            anchor: None,
            opacity: None,
        });
        assert!(
            graph.contains("overlay=x=(W-w)/2+40.000:y=(H-h)/2-10.000:"),
            "{graph}"
        );
    }

    #[test]
    fn rotation_turns_about_the_anchor_not_the_centre() {
        // An anchor 100 px right of centre, scaled by half, is 50 px out in the scaled
        // picture. Turning 30 degrees clockwise about it moves the picture's centre by
        // (50cos30, 50sin30) = (43.3, 25), and the overlay takes that back off.
        let graph = with_transform(|clip| EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: None,
            scale: Some(Scale { x: 500, y: 500 }),
            rotation: Some(30 * MILLI),
            anchor: Some(Offset {
                x: 100 * MILLI,
                y: 0,
            }),
            opacity: None,
        });
        assert!(
            graph.contains("overlay=x=(W-w)/2-43.301:y=(H-h)/2-25.000:"),
            "{graph}"
        );
    }

    #[test]
    fn an_anchor_alone_moves_the_picture() {
        // Premiere's convention: position places the anchor, so pulling the anchor to
        // the right slides the picture left to keep the anchor where position put it.
        let graph = with_transform(|clip| EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: None,
            scale: None,
            rotation: None,
            anchor: Some(Offset {
                x: 100 * MILLI,
                y: 0,
            }),
            opacity: None,
        });
        assert!(graph.contains("overlay=x=(W-w)/2-100.000:"), "{graph}");
    }

    // ---- speed, fades, level, effects and render controls ----

    use crate::effect::{Effect, Rgb};

    const OUT: &str = "/out/cut.mp4";

    /// `sample_edit` after the commands `build` returns, which gets the ids of the
    /// first picture clip and the first sound clip (both 12..60 on the timeline).
    fn edited(build: impl FnOnce(ClipId, ClipId) -> Vec<EditCommand>) -> Project {
        let mut project = sample_edit();
        let tracks = &project.first_sequence().tracks;
        let (video, audio) = (tracks[0].clips[0].id, tracks[1].clips[0].id);
        for command in build(video, audio) {
            project = crate::edit::apply(&project, &command)
                .unwrap_or_else(|e| panic!("{command:?}: {e}"))
                .0;
        }
        project
    }

    fn planned(project: &Project, settings: &RenderSettings) -> RenderPlan {
        plan(project, project.first_sequence(), settings, Path::new(OUT)).unwrap()
    }

    fn graph_of(plan: &RenderPlan) -> String {
        let i = plan
            .args
            .iter()
            .position(|a| a == "-filter_complex")
            .unwrap();
        plan.args[i + 1].clone()
    }

    fn graph(project: &Project) -> String {
        graph_of(&planned(project, &h264()))
    }

    /// What the filter chain between `from` and the label that ends it is, such as
    /// `[2:v]` to `[v2]`: the filters one clip goes through before it is stacked or
    /// mixed.
    fn chain<'a>(graph: &'a str, from: &str, to: &str) -> &'a str {
        let begin = graph
            .find(from)
            .unwrap_or_else(|| panic!("{from} in {graph}"))
            + from.len();
        let end = begin
            + graph[begin..]
                .find(to)
                .unwrap_or_else(|| panic!("{to} in {graph}"));
        &graph[begin..end]
    }

    /// The first picture clip's chain (input 2) and the first sound clip's (input 4).
    fn video_chain_of(graph: &str) -> &str {
        chain(graph, "[2:v]", "[v2]")
    }

    fn audio_chain_of(graph: &str) -> &str {
        chain(graph, "[4:a]", "[a4]")
    }

    fn joined(plan: &RenderPlan) -> String {
        plan.args.join(" ")
    }

    fn speed(clip: ClipId, speed: Milli) -> EditCommand {
        EditCommand::SetClipsSpeed {
            clip_ids: vec![clip],
            speed,
        }
    }

    fn set_effect(clip: ClipId, effect: Effect) -> EditCommand {
        EditCommand::SetClipsEffect {
            clip_ids: vec![clip],
            effect,
        }
    }

    fn settings_with(build: impl FnOnce(&mut RenderSettings)) -> RenderSettings {
        let mut settings = h264();
        build(&mut settings);
        settings
    }

    fn invalid_settings(result: Result<RenderPlan, RenderError>) -> String {
        match result {
            Err(RenderError::InvalidSettings(why)) => why,
            other => panic!("expected InvalidSettings, got {other:?}"),
        }
    }

    #[test]
    fn the_graph_of_a_project_nothing_was_done_to_is_exactly_the_one_it_always_was() {
        let graph = graph(&sample_edit());
        let picture = |input: usize, at: &str| {
            format!(
                "[{input}:v]fps=24/1,scale=1920:1080:force_original_aspect_ratio=decrease,\
                 setsar=1,format=yuva420p,setpts=PTS-STARTPTS+round({at}/TB)[v{input}];"
            )
        };
        let sound = |input: usize, delay: u32| {
            format!(
                "[{input}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,\
                 asetpts=PTS-STARTPTS,adelay={delay}S:all=1[a{input}];"
            )
        };
        let overlay = |under: &str, input: usize| {
            format!(
                "[{under}][v{input}]overlay=x=(W-w)/2:y=(H-h)/2:eval=init:eof_action=pass:\
                 format=auto[s{input}];"
            )
        };
        let expected = format!(
            "{}{}{}{}{}{}[s3]format=yuv420p[vout];\
             [1:a][a4][a5]amix=inputs=3:duration=first:dropout_transition=0:normalize=0[aout]",
            picture(2, "0.500000"),
            overlay("0:v", 2),
            picture(3, "4.166667"),
            overlay("s2", 3),
            sound(4, 24_000),
            sound(5, 200_000),
        );
        assert_eq!(graph, expected);
    }

    #[test]
    fn nothing_new_appears_in_the_graph_of_a_clip_that_asks_for_nothing() {
        let graph = graph(&sample_edit());
        for filter in [
            "setpts=(PTS",
            "fade=",
            "afade",
            "volume",
            "atempo",
            "yadif",
            "hqdn3d",
            "deshake",
            "eq=",
            "lut3d",
            "gblur",
            "unsharp",
            "chromakey",
            "pan=",
            "loudnorm",
        ] {
            assert!(!graph.contains(filter), "{filter} in {graph}");
        }
    }

    #[test]
    fn a_clip_at_normal_speed_after_a_retime_back_is_the_old_graph_again() {
        let base = graph(&sample_edit());
        let project = edited(|video, _| vec![speed(video, 2 * MILLI), speed(video, MILLI)]);
        assert_eq!(graph(&project), base);
    }

    #[test]
    fn speed_retimes_the_picture_with_setpts_before_the_frame_rate_conform() {
        for (factor, expected) in [
            (2 * MILLI, "0.500000"),
            (MILLI / 2, "2.000000"),
            (MILLI / 4, "4.000000"),
            (4 * MILLI, "0.250000"),
            (16 * MILLI, "0.062500"),
        ] {
            let project = edited(|video, _| vec![speed(video, factor)]);
            let graph = graph(&project);
            let picture = video_chain_of(&graph);
            assert!(
                picture.starts_with(&format!("setpts=(PTS-STARTPTS)*{expected},fps=24/1")),
                "{factor}: {picture}"
            );
        }
    }

    #[test]
    fn speed_does_not_retime_a_still_image() {
        let mut project = crate::testing::project_with(vec![crate::testing::still_image()]);
        let (media, sequence, v1) = (
            project.media[0].id,
            project.first_sequence().id,
            project.first_sequence().tracks[0].id,
        );
        project = crate::edit::apply(
            &project,
            &EditCommand::InsertMedia {
                sequence_id: sequence,
                media_id: media,
                start: 0,
                source_start: 0,
                duration: Some(48),
                video_track: crate::edit::TrackChoice::Track(v1),
                audio_track: crate::edit::TrackChoice::Skip,
            },
        )
        .unwrap()
        .0;
        let clip = project.first_sequence().tracks[0].clips[0].id;
        project = crate::edit::apply(&project, &speed(clip, 4 * MILLI))
            .unwrap()
            .0;
        let graph =
            graph_of(&plan(&project, project.first_sequence(), &h264(), Path::new(OUT)).unwrap());
        assert!(!graph.contains("setpts=(PTS"), "{graph}");
    }

    #[test]
    fn speed_chains_atempo_so_that_each_stays_between_half_and_double() {
        let cases: [(Milli, Vec<&str>); 6] = [
            (MILLI / 4, vec!["atempo=0.5", "atempo=0.500000"]),
            (MILLI / 2, vec!["atempo=0.500000"]),
            (2 * MILLI, vec!["atempo=2.000000"]),
            (4 * MILLI, vec!["atempo=2.0", "atempo=2.000000"]),
            (
                16 * MILLI,
                vec!["atempo=2.0", "atempo=2.0", "atempo=2.0", "atempo=2.000000"],
            ),
            (1500, vec!["atempo=1.500000"]),
        ];
        for (factor, expected) in cases {
            let project = edited(|video, _| vec![speed(video, factor)]);
            let graph = graph(&project);
            let sound = audio_chain_of(&graph);
            let found: Vec<&str> = sound
                .split(',')
                .filter(|f| f.starts_with("atempo"))
                .collect();
            assert_eq!(found, expected, "{factor}: {sound}");
            // After the timestamps are reset and before the delay that places it.
            let tempo = sound.find("atempo").unwrap();
            assert!(
                sound.find("asetpts=PTS-STARTPTS").unwrap() < tempo,
                "{sound}"
            );
            assert!(tempo < sound.find("adelay").unwrap(), "{sound}");
        }
    }

    #[test]
    fn no_atempo_at_normal_speed() {
        let project = edited(|video, _| vec![speed(video, 2 * MILLI), speed(video, MILLI)]);
        assert!(!graph(&project).contains("atempo"));
    }

    #[test]
    fn a_retimed_clip_reads_the_media_it_shows_and_places_it_by_its_timeline_length() {
        // 48 frames from media frame 6 at 2x: 24 frames on the timeline starting at 12,
        // reading 2 s of media from 0.25 s.
        let project = edited(|video, _| vec![speed(video, 2 * MILLI)]);
        let plan = planned(&project, &h264());
        let first = plan.args.iter().position(|a| a == "-ss").unwrap();
        assert_eq!(
            &plan.args[first..first + 4],
            ["-ss", "0.250000", "-t", "2.000000"]
        );
        let graph = graph_of(&plan);
        assert!(
            video_chain_of(&graph).ends_with("setpts=PTS-STARTPTS+round(0.500000/TB)"),
            "still placed at 12 frames"
        );
        // The mix runs to the end of the longest clip, which is the other one.
        assert_eq!(plan.duration_frames, 124);
    }

    #[test]
    fn gain_adds_a_volume_in_decibels_to_the_sound_only() {
        let project = edited(|_, audio| {
            vec![EditCommand::SetClipsGain {
                clip_ids: vec![audio],
                gain: -6000,
            }]
        });
        let graph = graph(&project);
        let sound = audio_chain_of(&graph);
        assert!(sound.contains(",volume=-6.000dB,"), "{sound}");
        assert!(!video_chain_of(&graph).contains("volume"));
        // Only the first sound clip was changed.
        assert_eq!(graph.matches("volume").count(), 1, "{graph}");

        let project = edited(|_, audio| {
            vec![EditCommand::SetClipsGain {
                clip_ids: vec![audio],
                gain: 3500,
            }]
        });
        assert!(audio_chain_of(&graph_of(&planned(&project, &h264()))).contains("volume=3.500dB"));
    }

    #[test]
    fn gain_comes_after_the_retime_and_before_the_effects() {
        let project = edited(|video, audio| {
            vec![
                speed(video, 2 * MILLI),
                EditCommand::SetClipsGain {
                    clip_ids: vec![audio],
                    gain: -3000,
                },
                set_effect(audio, Effect::Pan { balance: 400 }),
            ]
        });
        let graph = graph(&project);
        let sound = audio_chain_of(&graph);
        let at = |needle: &str| {
            sound
                .find(needle)
                .unwrap_or_else(|| panic!("{needle}: {sound}"))
        };
        assert!(at("atempo") < at("volume"));
        assert!(at("volume") < at("pan="));
    }

    #[test]
    fn fades_are_written_on_the_alpha_of_the_picture_and_the_level_of_the_sound() {
        // 48 frames, 12 in and 6 out: a half second in, and the last quarter second
        // starting at 1.75 s.
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(12),
                fade_out: Some(6),
            }]
        });
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        assert!(
            picture.contains("fade=t=in:st=0:d=0.500000:alpha=1,fade=t=out:st=1.750000:d=0.250000:alpha=1,setpts=PTS-STARTPTS+round(0.500000/TB)"),
            "{picture}"
        );
        let sound = audio_chain_of(&graph);
        assert!(
            sound.contains(
                "afade=t=in:st=0:d=0.500000,afade=t=out:st=1.750000:d=0.250000,adelay=24000S"
            ),
            "{sound}"
        );
        // The other clips have none.
        assert_eq!(graph.matches("alpha=1").count(), 2, "{graph}");
        assert_eq!(graph.matches("afade").count(), 2, "{graph}");
    }

    #[test]
    fn a_fade_in_alone_leaves_out_the_fade_out_and_the_other_way_round() {
        let only_in = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(24),
                fade_out: None,
            }]
        });
        let g = graph(&only_in);
        assert!(g.contains("fade=t=in:st=0:d=1.000000:alpha=1"));
        assert!(!g.contains("fade=t=out"));
        let only_out = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: None,
                fade_out: Some(24),
            }]
        });
        let g = graph(&only_out);
        assert!(g.contains("fade=t=out:st=1.000000:d=1.000000:alpha=1"));
        assert!(!g.contains("fade=t=in"));
        assert!(g.contains("afade=t=out:st=1.000000:d=1.000000"));
    }

    #[test]
    fn a_fade_is_timed_in_the_clip_and_then_the_clip_is_placed() {
        // Placed last: a fade at "0 s" has to mean the clip's own first frame, not the
        // frame the timeline's first clip begins on.
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(12),
                fade_out: None,
            }]
        });
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        assert!(picture.find("fade=").unwrap() < picture.rfind("setpts=PTS-STARTPTS+").unwrap());
    }

    #[test]
    fn each_effect_adds_its_own_filter_with_the_expected_numbers() {
        let cases: Vec<(Effect, &str)> = vec![
            (Effect::Deinterlace, "yadif"),
            (
                Effect::Denoise { strength: 500 },
                "hqdn3d=4.000:3.000:6.000:4.500",
            ),
            (Effect::Stabilize, "deshake"),
            (
                Effect::Color {
                    brightness: 300,
                    contrast: 1200,
                    saturation: 0,
                    gamma: 1500,
                },
                "eq=brightness=0.300:contrast=1.200:saturation=0.000:gamma=1.500",
            ),
            (
                Effect::Lut {
                    path: "/luts/Film Look.cube".into(),
                },
                "lut3d=file='/luts/Film Look.cube'",
            ),
            (Effect::Blur { radius: 2500 }, "gblur=sigma=2.500"),
            (Effect::Sharpen { amount: 1500 }, "unsharp=5:5:1.500:5:5:0"),
            (
                Effect::ChromaKey {
                    color: Rgb { r: 0, g: 255, b: 0 },
                    similarity: 300,
                    blend: 100,
                },
                "chromakey=0x00FF00:0.300:0.100",
            ),
        ];
        for (effect, filter) in cases {
            let project = edited(|video, _| vec![set_effect(video, effect.clone())]);
            let graph = graph(&project);
            let picture = video_chain_of(&graph);
            assert!(
                picture.split(',').any(|f| f == filter),
                "{effect:?}: {filter} not in {picture}"
            );
            // Only on the clip it was set on.
            assert_eq!(graph.matches(filter).count(), 1, "{effect:?}");
        }
    }

    #[test]
    fn the_key_colour_is_written_in_upper_case_hex_with_every_digit() {
        let project = edited(|video, _| {
            vec![set_effect(
                video,
                Effect::ChromaKey {
                    color: Rgb {
                        r: 1,
                        g: 171,
                        b: 15,
                    },
                    similarity: 1000,
                    blend: 0,
                },
            )]
        });
        assert!(graph(&project).contains("chromakey=0x01AB0F:1.000:0.000"));
    }

    #[test]
    fn the_sound_effects_add_their_own_filters() {
        let cases = [
            (
                Effect::Pan { balance: -500 },
                "pan=stereo|c0=1.000*c0|c1=0.500*c1",
            ),
            (
                Effect::Pan { balance: 250 },
                "pan=stereo|c0=0.750*c0|c1=1.000*c1",
            ),
            (
                Effect::Pan { balance: 1000 },
                "pan=stereo|c0=0.000*c0|c1=1.000*c1",
            ),
        ];
        for (effect, filter) in cases {
            let project = edited(|_, audio| vec![set_effect(audio, effect.clone())]);
            let graph = graph(&project);
            assert!(
                audio_chain_of(&graph).split(',').any(|f| f == filter),
                "{effect:?}: {}",
                audio_chain_of(&graph)
            );
        }
        let project = edited(|_, audio| {
            vec![set_effect(
                audio,
                Effect::Loudness {
                    target_lufs: -14_000,
                },
            )]
        });
        let graph = graph(&project);
        // The normaliser hands back 192 kHz, so the rate is set again straight after.
        assert!(
            audio_chain_of(&graph)
                .contains("loudnorm=I=-14.0:TP=-1.5:LRA=11,aresample=48000,adelay"),
            "{}",
            audio_chain_of(&graph)
        );
    }

    #[test]
    fn picture_effects_apply_in_the_documented_order_whatever_order_they_were_set_in() {
        let all = vec![
            Effect::ChromaKey {
                color: Rgb { r: 0, g: 255, b: 0 },
                similarity: 300,
                blend: 100,
            },
            Effect::Sharpen { amount: 1000 },
            Effect::Blur { radius: 2000 },
            Effect::Lut {
                path: "/luts/a.cube".into(),
            },
            Effect::Color {
                brightness: 100,
                contrast: 1000,
                saturation: 1000,
                gamma: 1000,
            },
            Effect::Stabilize,
            Effect::Denoise { strength: 400 },
            Effect::Deinterlace,
        ];
        let mut reversed = all.clone();
        reversed.reverse();
        let order = [
            "yadif",
            "fps=",
            "hqdn3d",
            "deshake",
            "scale=",
            "setsar=1",
            "eq=",
            "lut3d",
            "gblur",
            "unsharp",
            "format=yuva420p",
            "chromakey",
            "setpts=PTS-STARTPTS+",
        ];
        let mut graphs = Vec::new();
        for effects in [all, reversed] {
            let project = edited(|video, _| {
                effects
                    .iter()
                    .map(|e| set_effect(video, e.clone()))
                    .collect()
            });
            let graph = graph(&project);
            let picture = video_chain_of(&graph);
            let mut last = 0;
            for needle in order {
                let at = picture[last..]
                    .find(needle)
                    .unwrap_or_else(|| panic!("{needle} after {last} in {picture}"));
                last += at + needle.len();
            }
            graphs.push(graph);
        }
        assert_eq!(graphs[0], graphs[1], "the same document, the same graph");
    }

    #[test]
    fn the_key_comes_before_a_rotation_and_fades_come_after_it() {
        let project = edited(|video, _| {
            vec![
                set_effect(
                    video,
                    Effect::ChromaKey {
                        color: Rgb { r: 0, g: 255, b: 0 },
                        similarity: 300,
                        blend: 100,
                    },
                ),
                EditCommand::SetClipsTransform {
                    clip_ids: vec![video],
                    position: None,
                    scale: None,
                    rotation: Some(10 * MILLI),
                    anchor: None,
                    opacity: Some(800),
                },
                EditCommand::SetClipsFade {
                    clip_ids: vec![video],
                    fade_in: Some(6),
                    fade_out: None,
                },
            ]
        });
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        let at = |needle: &str| {
            picture
                .find(needle)
                .unwrap_or_else(|| panic!("{needle}: {picture}"))
        };
        assert!(at("chromakey") < at("rotate="));
        assert!(at("rotate=") < at("colorchannelmixer"));
        assert!(at("colorchannelmixer") < at("fade=t=in"));
    }

    #[test]
    fn sound_effects_come_before_the_fades_that_shape_them() {
        let project = edited(|video, audio| {
            vec![
                EditCommand::SetClipsFade {
                    clip_ids: vec![video],
                    fade_in: Some(6),
                    fade_out: None,
                },
                set_effect(audio, Effect::Pan { balance: 300 }),
            ]
        });
        let graph = graph(&project);
        let sound = audio_chain_of(&graph);
        assert!(
            sound.find("pan=").unwrap() < sound.find("afade").unwrap(),
            "{sound}"
        );
    }

    #[test]
    fn a_range_renders_only_the_clips_that_overlap_it() {
        let project = sample_edit();
        // The first pair is 12..60 and the second 100..124.
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 30, end: 70 });
        });
        let plan = planned(&project, &settings);
        // Two lavfi bases and the first pair's two inputs.
        assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 4);
        assert_eq!(plan.duration_frames, 40);
        assert_eq!(plan.duration_us, 1_666_667);
        let graph = graph_of(&plan);
        assert!(graph.contains("amix=inputs=2"), "{graph}");
        assert!(!graph.contains("[5:a]"), "{graph}");
    }

    #[test]
    fn a_range_reports_its_own_length_not_the_timelines() {
        let project = sample_edit();
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 24, end: 48 });
        });
        let plan = planned(&project, &settings);
        assert_eq!((plan.duration_frames, plan.duration_us), (24, 1_000_000));
        let joined = joined(&plan);
        // The black canvas, the silent bed and the output are all one second long.
        assert!(joined.contains("d=1.000000"), "{joined}");
        assert!(joined.contains("-t 1.000000 -i anullsrc"), "{joined}");
        assert!(joined.contains("-r 24/1 -t 1.000000"), "{joined}");
    }

    #[test]
    fn a_range_that_starts_inside_a_clip_seeks_into_its_media_and_places_it_at_zero() {
        let project = sample_edit();
        // 12..60 starting at media frame 6; the range begins 18 frames in and takes the
        // rest of the clip.
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 30, end: 70 });
        });
        let plan = planned(&project, &settings);
        let seeks: Vec<_> = plan
            .args
            .windows(4)
            .filter(|w| w[0] == "-ss")
            .map(|w| (w[1].as_str(), w[3].as_str()))
            .collect();
        // Media frame 6 + 18 = 24 is one second; the 30 frames left last 1.25 s.
        assert_eq!(
            seeks,
            vec![("1.000000", "1.250000"), ("1.000000", "1.250000")]
        );
        let graph = graph_of(&plan);
        assert!(
            video_chain_of(&graph).ends_with("setpts=PTS-STARTPTS+round(0.000000/TB)"),
            "{graph}"
        );
        assert!(
            // Only one picture clip is in range, so the sound is the next input.
            chain(&graph, "[3:a]", "[a3]").ends_with("adelay=0S:all=1"),
            "{graph}"
        );
    }

    #[test]
    fn a_range_that_reaches_a_later_clip_places_it_relative_to_the_range() {
        let project = sample_edit();
        let settings = settings_with(|s| {
            s.range = Some(FrameRange {
                start: 50,
                end: 110,
            });
        });
        let plan = planned(&project, &settings);
        let graph = graph_of(&plan);
        // The first clip's last ten frames, then the second clip's first ten, 50 frames
        // after the range begins.
        assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 6);
        let seeks: Vec<_> = plan
            .args
            .windows(4)
            .filter(|w| w[0] == "-ss")
            .map(|w| (w[1].as_str(), w[3].as_str()))
            .collect();
        // 6 + 38 = 44 frames is 1.833333 s; ten frames last 0.416667 s.
        assert_eq!(seeks[0], ("1.833333", "0.416667"),);
        assert_eq!(seeks[1], ("0.000000", "0.416667"));
        assert!(
            graph.contains("setpts=PTS-STARTPTS+round(2.083333/TB)"),
            "{graph}"
        );
        assert!(graph.contains("adelay=100000S:all=1"), "{graph}");
    }

    #[test]
    fn a_range_past_the_last_clip_is_cut_short_at_the_end_of_the_timeline() {
        let project = sample_edit();
        let settings = settings_with(|s| {
            s.range = Some(FrameRange {
                start: 100,
                end: 1_000_000,
            });
        });
        let plan = planned(&project, &settings);
        assert_eq!(plan.duration_frames, 24);
    }

    #[test]
    fn a_range_of_the_whole_timeline_is_the_same_render_as_none() {
        let project = sample_edit();
        let whole = settings_with(|s| s.range = Some(FrameRange { start: 0, end: 124 }));
        assert_eq!(planned(&project, &whole), planned(&project, &h264()));
    }

    #[test]
    fn a_range_that_cuts_a_fade_times_it_on_the_clips_own_clock() {
        // A fade in 12 frames long, entered 6 frames in, has to start half way up, so the
        // stretch's first frame is put 6 frames into the clip for the fade to count from.
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(12),
                fade_out: Some(12),
            }]
        });
        // The clip is 12..60; the range takes 18..54, 6 frames in and 36 long.
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 18, end: 54 });
        });
        let graph = graph_of(&planned(&project, &settings));
        let picture = video_chain_of(&graph);
        // The fade out begins 36 frames into the clip, which is 1.5 s, whatever the range.
        assert!(
            picture.contains(
                "setpts=PTS-STARTPTS+round(0.250000/TB),fade=t=in:st=0:d=0.500000:alpha=1,\
                 fade=t=out:st=1.500000:d=0.500000:alpha=1,setpts=PTS-STARTPTS+round(0.000000/TB)"
            ),
            "{picture}"
        );
        // Only one picture clip is in range, so the sound is the next input. It is put
        // back on the output's clock before it is delayed, because the mix reads that.
        let sound = chain(&graph, "[3:a]", "[a3]");
        assert!(
            sound.contains(
                "asetpts=PTS-STARTPTS+round(0.250000/TB),afade=t=in:st=0:d=0.500000,\
                 afade=t=out:st=1.500000:d=0.500000,asetpts=PTS-STARTPTS,adelay=0S:all=1"
            ),
            "{sound}"
        );
    }

    #[test]
    fn a_range_that_begins_inside_a_fade_out_fades_what_is_left_of_it() {
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: None,
                fade_out: Some(12),
            }]
        });
        // The clip is 12..60 and its fade out is 48..60. The range 50..60 is inside it.
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 50, end: 60 });
        });
        let graph = graph_of(&planned(&project, &settings));
        let picture = video_chain_of(&graph);
        assert!(
            picture.contains(
                "setpts=PTS-STARTPTS+round(1.583333/TB),fade=t=out:st=1.500000:d=0.500000:alpha=1"
            ),
            "{picture}"
        );
        assert!(!picture.contains("fade=t=in"), "{picture}");
    }

    #[test]
    fn a_still_inside_a_fade_is_timed_on_the_clips_own_clock() {
        // Frame 20 is 8 frames into a clip whose fade in lasts 12, so the one frame of
        // the still has to be a third of a second into the fade, not at its start.
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(12),
                fade_out: None,
            }]
        });
        let joined = still_of(&project, 20, "/out/a.png").unwrap().join(" ");
        assert!(
            joined.contains(
                "setpts=PTS-STARTPTS+round(0.333333/TB),fade=t=in:st=0:d=0.500000:alpha=1"
            ),
            "{joined}"
        );
        // Past the fade there is nothing to time.
        let joined = still_of(&project, 30, "/out/a.png").unwrap().join(" ");
        assert!(!joined.contains("fade="), "{joined}");
    }

    #[test]
    fn a_range_that_does_not_reach_a_fade_leaves_it_out() {
        let project = edited(|video, _| {
            vec![EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(6),
                fade_out: Some(6),
            }]
        });
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 30, end: 40 });
        });
        let graph = graph_of(&planned(&project, &settings));
        assert!(!graph.contains("fade"), "{graph}");
    }

    #[test]
    fn a_range_of_a_retimed_clip_reads_the_media_that_stretch_of_timeline_shows() {
        // 12..36 at 2x from media frame 6. The range is 18..30: 6 frames in, 12 long,
        // so it begins at media frame 6 + 12 = 18 (0.75 s) and reads 24 frames (1 s).
        let project = edited(|video, _| vec![speed(video, 2 * MILLI)]);
        let settings = settings_with(|s| {
            s.range = Some(FrameRange { start: 18, end: 30 });
        });
        let plan = planned(&project, &settings);
        let first = plan.args.iter().position(|a| a == "-ss").unwrap();
        assert_eq!(
            &plan.args[first..first + 4],
            ["-ss", "0.750000", "-t", "1.000000"]
        );
    }

    #[test]
    fn a_range_that_makes_no_sense_is_refused() {
        let project = sample_edit();
        let cases = [
            (
                FrameRange { start: -1, end: 10 },
                "has to end after it starts",
            ),
            (
                FrameRange { start: 10, end: 10 },
                "has to end after it starts",
            ),
            (
                FrameRange { start: 20, end: 10 },
                "has to end after it starts",
            ),
            (
                FrameRange {
                    start: 124,
                    end: 200,
                },
                "after the end",
            ),
            (
                FrameRange {
                    start: 5000,
                    end: 6000,
                },
                "after the end",
            ),
        ];
        for (range, why) in cases {
            let settings = settings_with(|s| s.range = Some(range));
            let result = plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new(OUT),
            );
            let message = invalid_settings(result);
            assert!(message.contains(why), "{range:?}: {message}");
        }
    }

    #[test]
    fn an_empty_timeline_is_refused_even_with_a_range() {
        let project = crate::testing::project_with(vec![]);
        let settings = settings_with(|s| s.range = Some(FrameRange { start: 0, end: 10 }));
        assert_eq!(
            plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new(OUT)
            ),
            Err(RenderError::EmptyTimeline)
        );
    }

    #[test]
    fn an_output_path_that_is_not_absolute_is_refused() {
        let project = sample_edit();
        assert!(matches!(
            plan(
                &project,
                project.first_sequence(),
                &h264(),
                Path::new("cut.mp4")
            ),
            Err(RenderError::RelativePath(_))
        ));
    }

    #[test]
    fn a_media_path_that_is_not_absolute_is_refused() {
        let mut project = sample_edit();
        project.media[0].path = "shot.mov".into();
        assert_eq!(
            plan(&project, project.first_sequence(), &h264(), Path::new(OUT)),
            Err(RenderError::RelativePath("shot.mov".into()))
        );
    }

    #[test]
    fn hardware_encoding_of_prores_is_refused_with_a_reason() {
        let project = sample_edit();
        for codec in [VideoCodec::ProRes422Hq, VideoCodec::ProRes422Proxy] {
            let settings = settings_with(|s| {
                s.codec = codec;
                s.encoder = Encoder::Hardware;
            });
            let why = invalid_settings(plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new("/out/cut.mov"),
            ));
            assert!(why.contains("ProRes"), "{why}");
        }
    }

    #[test]
    fn a_title_is_written_as_one_metadata_argument() {
        let project = sample_edit();
        let settings = settings_with(|s| s.title = Some("  Final cut; -y /etc/x  ".into()));
        let plan = planned(&project, &settings);
        let at = plan.args.iter().position(|a| a == "-metadata").unwrap();
        assert_eq!(plan.args[at + 1], "title=Final cut; -y /etc/x");
        // Before the output, never after it.
        assert!(at < plan.args.len() - 1);
        assert_eq!(plan.args.last().unwrap(), "file:/out/cut.mp4");
    }

    #[test]
    fn no_title_or_a_blank_one_writes_no_metadata() {
        let project = sample_edit();
        for title in [None, Some(String::new()), Some("   ".to_string())] {
            let settings = settings_with(|s| s.title = title.clone());
            assert!(!planned(&project, &settings)
                .args
                .contains(&"-metadata".to_string()));
        }
    }

    #[test]
    fn a_title_with_a_line_break_or_other_control_character_is_refused() {
        let project = sample_edit();
        for title in ["two\nlines", "carriage\rreturn", "tab\there", "nul\0byte"] {
            let settings = settings_with(|s| s.title = Some(title.into()));
            let result = plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new(OUT),
            );
            invalid_settings(result);
        }
    }

    #[test]
    fn a_title_is_at_most_256_characters_not_bytes() {
        let project = sample_edit();
        let fits = settings_with(|s| s.title = Some("é".repeat(256)));
        planned(&project, &fits);
        let long = settings_with(|s| s.title = Some("a".repeat(257)));
        invalid_settings(plan(
            &project,
            project.first_sequence(),
            &long,
            Path::new(OUT),
        ));
    }

    #[test]
    fn a_start_timecode_is_written_for_the_container() {
        let project = sample_edit();
        let settings = settings_with(|s| s.start_timecode = Some(" 01:00:00:00 ".into()));
        let plan = planned(&project, &settings);
        let at = plan.args.iter().position(|a| a == "-timecode").unwrap();
        assert_eq!(plan.args[at + 1], "01:00:00:00");
    }

    #[test]
    fn a_blank_start_timecode_writes_none() {
        let project = sample_edit();
        let settings = settings_with(|s| s.start_timecode = Some("  ".into()));
        assert!(!planned(&project, &settings)
            .args
            .contains(&"-timecode".to_string()));
    }

    #[test]
    fn a_start_timecode_that_is_not_one_is_refused() {
        let project = sample_edit();
        // The sequence runs at 24 frames a second, so frame 24 does not exist.
        for bad in [
            "1:00",
            "00:00:00:24",
            "abc",
            "00:60:00:00",
            "00:00:00:00:00",
            "-",
        ] {
            let settings = settings_with(|s| s.start_timecode = Some(bad.into()));
            let why = invalid_settings(plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new(OUT),
            ));
            assert!(why.contains(bad), "{bad}: {why}");
        }
    }

    /// The encoder arguments of a plan: everything after the output rate and length.
    fn encoder_of(plan: &RenderPlan) -> String {
        let at = plan.args.iter().rposition(|a| a == "-t").unwrap();
        // Skip the output's "-t <length>", stop before the output file.
        plan.args[at + 2..plan.args.len() - 1].join(" ")
    }

    #[test]
    fn software_h264_follows_the_quality() {
        let project = sample_edit();
        let cases = [
            (
                Quality::Draft,
                "-c:v libx264 -preset veryfast -crf 28 -c:a aac -b:a 160k -movflags +faststart",
            ),
            (
                Quality::Standard,
                "-c:v libx264 -preset medium -crf 23 -c:a aac -b:a 256k -movflags +faststart",
            ),
            (
                Quality::High,
                "-c:v libx264 -preset medium -crf 18 -c:a aac -b:a 320k -movflags +faststart",
            ),
        ];
        for (quality, expected) in cases {
            let settings = settings_with(|s| s.quality = quality);
            assert_eq!(encoder_of(&planned(&project, &settings)), expected);
        }
    }

    #[test]
    fn a_bitrate_takes_the_place_of_the_quality_and_caps_the_peak() {
        let project = sample_edit();
        let args_for = |settings: RenderSettings| {
            plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new("/out/cut.mp4"),
            )
            .unwrap()
            .args
        };
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let args = args_for(RenderSettings {
                video_kbps: Some(8000),
                audio_kbps: Some(192),
                keyframe_interval: Some(48),
                ..RenderSettings::new(codec)
            });
            assert!(
                !args.contains(&"-crf".to_string()),
                "no rate factor as well"
            );
            let after = |flag: &str| args[args.iter().position(|a| a == flag).unwrap() + 1].clone();
            assert_eq!(after("-b:v"), "8000k");
            assert_eq!(after("-maxrate"), "12000k");
            assert_eq!(after("-bufsize"), "16000k");
            assert_eq!(after("-b:a"), "192k");
            assert_eq!(after("-g"), "48");
        }
        // Left out, nothing about the encode changes.
        let plain = args_for(h264());
        assert!(plain.contains(&"-crf".to_string()));
        assert!(!plain.contains(&"-g".to_string()) && !plain.contains(&"-b:v".to_string()));
    }

    #[test]
    fn a_rate_out_of_range_or_asked_of_prores_is_refused_with_a_reason() {
        let project = sample_edit();
        let refuse = |settings: RenderSettings| {
            invalid_settings(plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new("/out/cut.mov"),
            ))
        };
        assert!(refuse(settings_with(|s| s.video_kbps = Some(50))).contains("videoKbps"));
        assert!(refuse(settings_with(|s| s.audio_kbps = Some(4000))).contains("audioKbps"));
        assert!(
            refuse(settings_with(|s| s.keyframe_interval = Some(0))).contains("keyframeInterval")
        );
        let prores = RenderSettings {
            video_kbps: Some(8000),
            ..RenderSettings::new(VideoCodec::ProRes422Hq)
        };
        assert!(refuse(prores).contains("ProRes has no bitrate"));
    }

    #[test]
    fn software_hevc_follows_the_quality_and_is_tagged_for_quicktime() {
        let project = sample_edit();
        let cases = [
            (Quality::Draft, "-c:v libx265 -preset veryfast -crf 30 -tag:v hvc1 -c:a aac -b:a 160k -movflags +faststart"),
            (Quality::Standard, "-c:v libx265 -preset medium -crf 26 -tag:v hvc1 -c:a aac -b:a 256k -movflags +faststart"),
            (Quality::High, "-c:v libx265 -preset medium -crf 22 -tag:v hvc1 -c:a aac -b:a 320k -movflags +faststart"),
        ];
        for (quality, expected) in cases {
            let settings = settings_with(|s| {
                s.codec = VideoCodec::Hevc;
                s.quality = quality;
            });
            assert_eq!(encoder_of(&planned(&project, &settings)), expected);
        }
    }

    #[test]
    fn prores_picks_its_profile_and_ignores_the_quality() {
        let project = sample_edit();
        for quality in [Quality::Draft, Quality::Standard, Quality::High] {
            for (codec, profile) in [
                (VideoCodec::ProRes422Hq, "3"),
                (VideoCodec::ProRes422Proxy, "0"),
            ] {
                let settings = settings_with(|s| {
                    s.codec = codec;
                    s.quality = quality;
                });
                let plan = plan(
                    &project,
                    project.first_sequence(),
                    &settings,
                    Path::new("/out/cut.mov"),
                )
                .unwrap();
                assert_eq!(
                    encoder_of(&plan),
                    format!("-c:v prores_ks -profile:v {profile} -vendor apl0 -c:a pcm_s24le")
                );
                assert!(graph_of(&plan).contains("[s3]format=yuv422p10le[vout]"));
            }
        }
    }

    #[test]
    fn the_picture_is_converted_to_the_format_the_codec_wants() {
        let project = sample_edit();
        assert!(graph(&project).contains("[s3]format=yuv420p[vout]"));
    }

    #[test]
    fn hardware_encoding_uses_videotoolbox_on_a_mac_and_is_refused_elsewhere() {
        let project = sample_edit();
        for (codec, quality, expected) in [
            (
                VideoCodec::H264,
                Quality::Draft,
                "-c:v h264_videotoolbox -q:v 40",
            ),
            (
                VideoCodec::H264,
                Quality::Standard,
                "-c:v h264_videotoolbox -q:v 55",
            ),
            (
                VideoCodec::H264,
                Quality::High,
                "-c:v h264_videotoolbox -q:v 70",
            ),
            (
                VideoCodec::Hevc,
                Quality::Draft,
                "-c:v hevc_videotoolbox -tag:v hvc1 -q:v 40",
            ),
            (
                VideoCodec::Hevc,
                Quality::High,
                "-c:v hevc_videotoolbox -tag:v hvc1 -q:v 70",
            ),
        ] {
            let settings = settings_with(|s| {
                s.codec = codec;
                s.quality = quality;
                s.encoder = Encoder::Hardware;
            });
            let result = plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new(OUT),
            );
            if cfg!(target_os = "macos") {
                let plan = result.unwrap();
                assert!(
                    encoder_of(&plan).starts_with(expected),
                    "{}",
                    encoder_of(&plan)
                );
                assert!(encoder_of(&plan).contains("-c:a aac"));
            } else {
                assert!(invalid_settings(result).contains("Mac"));
            }
        }
    }

    #[test]
    fn the_container_follows_the_codec() {
        assert_eq!(VideoCodec::H264.extension(), "mp4");
        assert_eq!(VideoCodec::Hevc.extension(), "mp4");
        assert_eq!(VideoCodec::ProRes422Hq.extension(), "mov");
        assert_eq!(VideoCodec::ProRes422Proxy.extension(), "mov");
    }

    #[test]
    fn settings_left_out_of_a_request_take_their_defaults() {
        let settings: RenderSettings = serde_json::from_str(r#"{"codec":"hevc"}"#).unwrap();
        assert_eq!(
            settings,
            RenderSettings {
                codec: VideoCodec::Hevc,
                ..RenderSettings::new(VideoCodec::Hevc)
            }
        );
        assert_eq!(settings.quality, Quality::High);
        assert_eq!(settings.encoder, Encoder::Software);
        assert_eq!(settings.range, None);
        let settings: RenderSettings = serde_json::from_str(
            r#"{"codec":"proRes422Proxy","quality":"draft","encoder":"hardware",
                "range":{"start":1,"end":9},"title":"t","startTimecode":"01:00:00:00"}"#,
        )
        .unwrap();
        assert_eq!(settings.codec, VideoCodec::ProRes422Proxy);
        assert_eq!(settings.range, Some(FrameRange { start: 1, end: 9 }));
        assert_eq!(settings.start_timecode.as_deref(), Some("01:00:00:00"));
    }

    fn still_of(project: &Project, frame: Frame, output: &str) -> Result<Vec<String>, RenderError> {
        still_plan(project, project.first_sequence(), frame, Path::new(output))
    }

    #[test]
    fn a_still_is_one_frame_of_the_same_graph_with_no_sound() {
        let project = sample_edit();
        // Frame 20 is 8 frames into the first clip, which starts at media frame 6.
        let args = still_of(&project, 20, "/out/frame.png").unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("-frames:v 1"), "{joined}");
        assert!(joined.contains("-update 1"), "{joined}");
        assert!(!joined.contains("anullsrc"), "no silent bed: {joined}");
        assert!(!joined.contains("[aout]"), "{joined}");
        assert!(!joined.contains("amix"), "{joined}");
        assert!(!joined.contains(":a]"), "no sound clip: {joined}");
        assert!(joined.contains("-map [vout]"), "{joined}");
        assert!(joined.contains("format=rgb24[vout]"), "{joined}");
        // The black canvas and the one picture clip under the frame.
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 2);
        // Media frame 14 is 0.583333 s, and one frame lasts 0.041667 s.
        assert!(
            joined.contains("-ss 0.583333 -t 0.041667 -i file:/footage/shot.mov"),
            "{joined}"
        );
        assert!(
            joined.contains("color=c=black:s=1920x1080:r=24/1:d=0.041667"),
            "{joined}"
        );
        assert_eq!(args.last().unwrap(), "file:/out/frame.png");
    }

    #[test]
    fn a_still_in_a_gap_has_only_the_black_canvas() {
        let project = sample_edit();
        let args = still_of(&project, 70, "/out/gap.png").unwrap();
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);
        assert!(args.join(" ").contains("[0:v]format=rgb24[vout]"));
    }

    #[test]
    fn a_still_follows_the_extension_for_its_format() {
        let project = sample_edit();
        let png = still_of(&project, 20, "/out/a.png").unwrap().join(" ");
        assert!(png.contains("-c:v png"), "{png}");
        for name in ["/out/a.jpg", "/out/a.JPEG", "/out/a.Jpg"] {
            let jpg = still_of(&project, 20, name).unwrap().join(" ");
            assert!(
                jpg.contains("-c:v mjpeg -q:v 2 -pix_fmt yuvj420p"),
                "{name}: {jpg}"
            );
        }
        assert!(still_of(&project, 20, "/out/a.PNG")
            .unwrap()
            .join(" ")
            .contains("-c:v png"));
    }

    #[test]
    fn a_still_refuses_an_extension_it_cannot_write() {
        let project = sample_edit();
        for name in ["/out/a.gif", "/out/a.mp4", "/out/a", "/out/.png.txt"] {
            let result = still_of(&project, 20, name);
            assert!(
                matches!(result, Err(RenderError::InvalidSettings(_))),
                "{name}: {result:?}"
            );
        }
    }

    #[test]
    fn a_still_refuses_a_frame_that_is_not_on_the_timeline() {
        let project = sample_edit();
        // The timeline is 124 frames long, so 123 is its last.
        assert!(still_of(&project, 123, "/out/a.png").is_ok());
        assert!(still_of(&project, 0, "/out/a.png").is_ok());
        for frame in [-1, 124, 5000] {
            let result = still_of(&project, frame, "/out/a.png");
            assert!(
                matches!(result, Err(RenderError::InvalidSettings(_))),
                "{frame}: {result:?}"
            );
        }
    }

    #[test]
    fn a_still_refuses_a_relative_path_and_an_empty_timeline() {
        let project = sample_edit();
        assert!(matches!(
            still_of(&project, 20, "a.png"),
            Err(RenderError::RelativePath(_))
        ));
        let empty = crate::testing::project_with(vec![]);
        assert_eq!(
            still_of(&empty, 0, "/out/a.png"),
            Err(RenderError::EmptyTimeline)
        );
    }

    #[test]
    fn a_still_carries_the_effects_and_speed_of_the_frame_it_is_taken_from() {
        let project = edited(|video, _| {
            vec![
                speed(video, 2 * MILLI),
                set_effect(video, Effect::Blur { radius: 2000 }),
            ]
        });
        // Frame 18 is 6 frames into a clip at 2x from media frame 6: media frame 18,
        // which is 0.75 s in.
        let joined = still_of(&project, 18, "/out/a.png").unwrap().join(" ");
        assert!(joined.contains("gblur=sigma=2.000"), "{joined}");
        assert!(joined.contains("-ss 0.750000"), "{joined}");
    }
    #[test]
    fn parses_progress_lines() {
        assert_eq!(parse_progress("out_time_us=1500000"), Some(1_500_000));
        assert_eq!(parse_progress("out_time_us=N/A"), None);
        assert_eq!(parse_progress("frame=10"), None);
    }
}
