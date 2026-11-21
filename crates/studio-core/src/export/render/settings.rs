//! What a caller asks for: the codec, the quality, the range, the metadata.
//!
//! Only the request. Nothing here knows how FFmpeg is told about it, which is
//! `encode`'s, or what the picture passes through on the way, which is `video`'s.

use crate::time::Frame;
use serde::{Deserialize, Serialize};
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

    pub(crate) fn is_prores(self) -> bool {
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
pub(crate) fn subtitle_path_ok(path: &str) -> bool {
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
