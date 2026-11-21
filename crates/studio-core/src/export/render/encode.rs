//! The request as FFmpeg's own arguments: the encoder, its options, and the metadata.
//!
//! The last step, and the only one that knows what a codec is called. Kept apart from
//! `settings` so that adding a codec is one table rather than a search.

use super::graph::strings;
use super::{invalid, RenderError};
use crate::time::{parse_timecode, Rational};

use super::settings::*;

/// The encoder and its settings for one codec, quality and encoder choice.
pub(crate) fn encoder_args(settings: &RenderSettings) -> Result<Vec<String>, RenderError> {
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
pub(crate) fn metadata_args(
    settings: &RenderSettings,
    rate: Rational,
) -> Result<Vec<String>, RenderError> {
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
