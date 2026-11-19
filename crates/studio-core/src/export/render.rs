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

use crate::effect::Effect;
use crate::model::{
    source_frames, units, Clip, MediaKind, Milli, Project, Sequence, TrackKind, Transform, MILLI,
};
use crate::time::{parse_timecode, Frame, Micros, Rational};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::path::Path;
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
}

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
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub args: Vec<String>,
    pub duration_frames: Frame,
    /// Total output length, for turning FFmpeg's `out_time_us` into a fraction.
    pub duration_us: Micros,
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
}

impl<'a> Piece<'a> {
    fn of(clip: &'a Clip, window: Window) -> Option<Self> {
        let begin = clip.start.max(window.start);
        let end = clip.end().min(window.end);
        (end > begin).then(|| Self {
            clip,
            into: begin - clip.start,
            length: end - begin,
            at: begin - window.start,
        })
    }

    /// Where in the media this stretch starts, and how much of the media it reads.
    fn source(&self) -> (Frame, Frame) {
        (
            self.clip.source_frame_at(self.into),
            source_frames(self.length, self.clip.speed),
        )
    }

    /// The fades of the clip that this stretch of it reaches, timed on the clip's own
    /// clock rather than the stretch's.
    ///
    /// A range that begins part way through a fade has to begin part way up it, so the
    /// fade is described as the clip has it (from frame 0 of the clip, to its tail) and
    /// [`Piece::clock`] says how far into the clip the first frame of the stretch is.
    /// Timing the fade against the stretch instead would start it again from nothing at
    /// the first frame, which for a still is the whole picture.
    fn fades(&self) -> Fades {
        let clip = self.clip;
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
            .then(|| format!("PTS-STARTPTS+{}/TB", seconds(rate, self.into)))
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

/// The inputs and the filter graph for the window, without an encoder.
struct Graph {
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
) -> Result<Graph, RenderError> {
    let format = sequence.format;
    let rate = format.frame_rate;
    let length_s = seconds(rate, window.len());
    let fps = format!("{}/{}", rate.num, rate.den);
    let (w, h, sr) = (format.width, format.height, format.sample_rate);

    let mut inputs = strings(&["-f", "lavfi", "-i"]);
    inputs.push(format!("color=c=black:s={w}x{h}:r={fps}:d={length_s}"));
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
        for clip in track.clips.iter().filter(|c| c.enabled) {
            let Some(piece) = Piece::of(clip, window) else {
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
            if still {
                inputs.extend(strings(&["-loop", "1", "-framerate", &fps]));
                inputs.extend(strings(&["-t", &seconds(rate, piece.length), "-i"]));
            } else {
                inputs.extend(strings(&["-ss", &seconds(rate, source_start)]));
                inputs.extend(strings(&["-t", &seconds(rate, source_length), "-i"]));
            }
            inputs.push(format!("file:{}", media.path));

            match track.kind {
                TrackKind::Video => {
                    let fitted = format!("v{input}");
                    let stacked = format!("s{input}");
                    let _ = write!(filters, "[{input}:v]");
                    video_chain(&mut filters, &piece, still, &fps, w, h, rate);
                    let (dx, dy) = centre_offset(clip.transform);
                    // No pad: the picture is overlaid at its own size, so everywhere it
                    // does not cover, the layer underneath shows through.
                    let _ = write!(
                        filters,
                        "[{fitted}];[{video}][{fitted}]overlay=x={x}:y={y}:eval=init:\
                         eof_action=pass:format=auto[{stacked}];",
                        x = placed("W", "w", dx),
                        y = placed("H", "h", dy),
                    );
                    video = stacked;
                }
                TrackKind::Audio => {
                    let label = format!("a{input}");
                    let _ = write!(filters, "[{input}:a]");
                    audio_chain(&mut filters, &piece, rate, sr);
                    let _ = write!(filters, "[{label}];");
                    audio.push(label);
                }
            }
            input += 1;
        }
    }

    Ok(Graph {
        inputs,
        filters,
        video,
        audio,
    })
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
    w: u32,
    h: u32,
    rate: Rational,
) {
    let clip = piece.clip;
    let t = clip.transform;
    let mut chain: Vec<String> = Vec::new();

    if clip
        .effect(crate::effect::EffectKind::Deinterlace)
        .is_some()
    {
        chain.push("yadif".into());
    }
    // A still is one frame held for as long as it is asked for; it has no speed.
    if clip.speed != MILLI && !still {
        chain.push(format!(
            "setpts=(PTS-STARTPTS)*{:.6}",
            1.0 / units(clip.speed)
        ));
    }
    chain.push(format!("fps={fps}"));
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
            _ => {}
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
    for effect in &clip.effects {
        match effect {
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
            _ => {}
        }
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
    let fades = piece.fades();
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
    chain.push(format!(
        "setpts=PTS-STARTPTS+{}/TB",
        seconds(rate, piece.at)
    ));
    graph.push_str(&chain.join(","));
}

/// Everything done to one stretch of sound, up to but not including the mix.
fn audio_chain(graph: &mut String, piece: &Piece<'_>, rate: Rational, sr: u32) {
    let clip = piece.clip;
    let mut chain = vec![
        format!("aresample={sr}"),
        "aformat=sample_fmts=fltp:channel_layouts=stereo".to_string(),
        "asetpts=PTS-STARTPTS".to_string(),
    ];
    chain.extend(tempo(clip.speed));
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
            _ => {}
        }
    }
    let fades = piece.fades();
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

fn common_args() -> Vec<String> {
    strings(&["-hide_banner", "-nostdin", "-v", "error", "-y"])
}

pub fn plan(
    project: &Project,
    sequence: &Sequence,
    settings: &RenderSettings,
    output: &Path,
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
        inputs,
        mut filters,
        video,
        audio,
    } = build(project, sequence, window, true)?;

    let pix_fmt = if settings.codec.is_prores() {
        "yuv422p10le"
    } else {
        "yuv420p"
    };
    let _ = write!(filters, "[{video}]format={pix_fmt}[vout];");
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
    args.extend(strings(&[
        "-map", "[vout]", "-map", "[aout]", "-r", &fps, "-t", &length_s,
    ]));
    args.extend(encode);
    args.extend(tags);
    args.push(format!("file:{}", output.display()));

    Ok(RenderPlan {
        args,
        duration_frames: window.len(),
        duration_us: (rate.frames_to_seconds(window.len()) * 1_000_000.0).round() as Micros,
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
        ..
    } = build(project, sequence, window, false)?;
    // Flattened onto the black canvas already, so the alpha is spent and plain RGB is
    // what an image file wants.
    let _ = write!(filters, "[{video}]format=rgb24[vout]");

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
    args.push(format!("file:{}", output.display()));
    Ok(args)
}

/// The encoder and its settings for one codec, quality and encoder choice.
fn encoder_args(settings: &RenderSettings) -> Result<Vec<String>, RenderError> {
    use Encoder::{Hardware, Software};
    use Quality::{Draft, High, Standard};
    let audio_rate = match settings.quality {
        Draft => "160k",
        Standard => "256k",
        High => "320k",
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
            strings(&["-c:v", "libx264", "-preset", preset, "-crf", crf])
        }
        (VideoCodec::Hevc, Software) => {
            let (preset, crf) = match settings.quality {
                Draft => ("veryfast", "30"),
                Standard => ("medium", "26"),
                High => ("medium", "22"),
            };
            // hvc1 rather than the encoder's own hev1: it is the tag QuickTime and
            // everything built on it will open.
            strings(&[
                "-c:v", "libx265", "-preset", preset, "-crf", crf, "-tag:v", "hvc1",
            ])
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
            args.extend(strings(&["-q:v", q]));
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
    if settings.codec.is_prores() {
        args.extend(strings(&["-c:a", "pcm_s24le"]));
    } else {
        args.extend(strings(&[
            "-c:a",
            "aac",
            "-b:a",
            audio_rate,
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
        assert!(graph.contains("setpts=PTS-STARTPTS+0.500000/TB"), "{graph}");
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

    #[test]
    fn parses_progress_lines() {
        assert_eq!(parse_progress("out_time_us=1500000"), Some(1_500_000));
        assert_eq!(parse_progress("out_time_us=N/A"), None);
        assert_eq!(parse_progress("frame=10"), None);
    }
}
