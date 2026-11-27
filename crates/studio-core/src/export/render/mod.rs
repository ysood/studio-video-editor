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
use crate::model::{MediaKind, Project, Sequence};
use crate::time::{Frame, Micros, Rational};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

mod audio;
mod effects;
mod encode;
mod graph;
mod settings;
mod video;

pub use settings::{
    Encoder, FrameRange, Quality, RenderSettings, Subtitles, VideoCodec, MAX_AUDIO_KBPS,
    MAX_KEYFRAME_INTERVAL, MAX_VIDEO_KBPS, MIN_AUDIO_KBPS, MIN_VIDEO_KBPS,
};
pub use video::title_font;

use encode::{encoder_args, metadata_args};
use graph::*;
use settings::subtitle_path_ok;
use video::*;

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

pub(crate) fn common_args() -> Vec<String> {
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
    // The graph's picture is Rec. 709 video, which is what a render tags its movie as.
    // Nothing on the frames says so by this point (the black canvas they were laid on
    // has no tags), and left to guess, the conversion to RGB reads them as 601 and
    // every saturated colour shifts. The managed renderer's frames are its own.
    let to_rgb = if managed.is_none() {
        "scale=in_color_matrix=bt709,"
    } else {
        ""
    };
    let _ = write!(filters, "[{video}]{to_rgb}format={precision}[vout]");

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

/// Parse one line of FFmpeg `-progress` output into microseconds written so far.
pub fn parse_progress(line: &str) -> Option<Micros> {
    let value = line.strip_prefix("out_time_us=")?;
    value.trim().parse().ok().filter(|us: &Micros| *us >= 0)
}

#[cfg(test)]
mod tests;
