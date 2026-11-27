//! The project document. `docs/schema.md` describes these types and their invariants;
//! keep the two in step.

use crate::effect::Effect;
use crate::ids::{ClipId, LinkId, MediaId, ProjectId, SceneId, SequenceId, TrackId};
use crate::scene::Scene;
use crate::time::{Frame, Micros, Rational};
// Re-exported so the document's scalar reads as part of the schema where it is used,
// while `units` stays a leaf everything may depend on.
pub use crate::units::{units, Milli, MILLI};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Bump when a persisted type changes, and add a migration in `persist.rs`.
pub const SCHEMA_VERSION: u32 = 28;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Project {
    pub schema_version: u32,
    pub id: ProjectId,
    pub name: String,
    pub media: Vec<MediaAsset>,
    /// The 3D scenes, shown in the bin beside media. A clip plays one through
    /// `ClipSource::Scene` and holds nothing but the reference (ADR-0011).
    pub scenes: Vec<Scene>,
    /// At least one, in the order they appear in the bin. A command names the sequence
    /// it acts on, so nothing here records which one a window happens to show (ADR-0004).
    pub sequences: Vec<Sequence>,
}

impl Project {
    /// A new project with one empty video track and one empty audio track.
    pub fn new(name: impl Into<String>, format: SequenceFormat) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: ProjectId::new(),
            name: name.into(),
            media: Vec::new(),
            scenes: Vec::new(),
            sequences: vec![Sequence::new("Sequence 1", format)],
        }
    }

    /// The sequence a command named. Ids are unique project wide, so this cannot be
    /// ambiguous.
    pub fn sequence(&self, id: SequenceId) -> Option<&Sequence> {
        self.sequences.iter().find(|s| s.id == id)
    }

    pub fn sequence_mut(&mut self, id: SequenceId) -> Option<&mut Sequence> {
        self.sequences.iter_mut().find(|s| s.id == id)
    }

    /// The sequence to show when nothing has said which, such as a project just opened.
    /// Validation guarantees there is at least one.
    pub fn first_sequence(&self) -> &Sequence {
        self.sequences.first().expect("a project has a sequence")
    }

    /// Mutable counterpart of `first_sequence`, for fixtures and tests that work with
    /// the sequence a new project starts with. Commands name their sequence instead.
    pub fn first_sequence_mut(&mut self) -> &mut Sequence {
        self.sequences
            .first_mut()
            .expect("a project has a sequence")
    }

    /// The sequence holding a track. A command that names a track does not need to name
    /// a sequence as well: ids are unique, so the track already says which one.
    pub fn sequence_of_track(&self, id: TrackId) -> Option<&Sequence> {
        self.sequences
            .iter()
            .find(|s| s.tracks.iter().any(|t| t.id == id))
    }

    pub fn sequence_of_track_mut(&mut self, id: TrackId) -> Option<&mut Sequence> {
        self.sequences
            .iter_mut()
            .find(|s| s.tracks.iter().any(|t| t.id == id))
    }

    /// The sequence holding a clip, and so the rate its frame counts are measured in.
    pub fn sequence_of_clip(&self, id: ClipId) -> Option<&Sequence> {
        self.sequences
            .iter()
            .find(|s| s.clips().any(|(_, c)| c.id == id))
    }

    /// Every track in the project, mutably.
    pub fn tracks_mut(&mut self) -> impl Iterator<Item = &mut Track> {
        self.sequences.iter_mut().flat_map(|s| s.tracks.iter_mut())
    }

    pub fn media(&self, id: MediaId) -> Option<&MediaAsset> {
        self.media.iter().find(|m| m.id == id)
    }

    /// The file a clip plays, or `None` for a clip of a scene, which has no media of
    /// its own (ADR-0011) or whose file is not in the bin.
    pub fn media_for(&self, source: &ClipSource) -> Option<&MediaAsset> {
        self.media(source.media_id()?)
    }

    pub fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    pub fn scene_mut(&mut self, id: SceneId) -> Option<&mut Scene> {
        self.scenes.iter_mut().find(|s| s.id == id)
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.sequences
            .iter_mut()
            .flat_map(|s| s.tracks.iter_mut())
            .find(|t| t.id == id)
    }

    /// Every track in the project, across sequences.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.sequences.iter().flat_map(|s| s.tracks.iter())
    }

    /// The clip and the track that holds it.
    pub fn find_clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks()
            .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// Clip ids of the clip's link group, including the clip itself.
    pub fn link_group(&self, id: ClipId) -> Vec<ClipId> {
        let Some((_, clip)) = self.find_clip(id) else {
            return Vec::new();
        };
        match clip.link {
            None => vec![id],
            Some(link) => self
                .all_clips()
                .filter(|(_, c)| c.link == Some(link))
                .map(|(_, c)| c.id)
                .collect(),
        }
    }

    pub fn all_clips(&self) -> impl Iterator<Item = (&Track, &Clip)> {
        self.tracks()
            .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum MediaKind {
    /// Has a video stream, and possibly audio.
    Video,
    /// Audio only.
    Audio,
    /// A single still frame with no inherent duration.
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MediaAsset {
    pub id: MediaId,
    /// Display name, initially the file name.
    pub name: String,
    /// Absolute path on the machine that imported it.
    pub path: String,
    pub kind: MediaKind,
    /// `None` for still images.
    #[ts(type = "number | null")]
    pub duration_us: Option<Micros>,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
    /// Detects a file replaced on disk since import.
    pub fingerprint: Fingerprint,
    /// Absolute path to a smaller copy of the file, for the viewer to play in place
    /// of the original when the original is too heavy to play smoothly. Only ever
    /// looked at: every export, and every measurement, reads `path`. `None` for
    /// media that has none, and a proxy whose file is missing is simply not used.
    pub proxy: Option<String>,
}

impl MediaAsset {
    pub fn has_video(&self) -> bool {
        self.video.is_some()
    }

    /// What this file's picture is taken to have been shot in: where a clip of it
    /// starts its first colour space transform. A file that says nothing is taken as
    /// what it will be delivered as, so its transforms convert nothing.
    pub fn source_encoding(&self) -> crate::color_management::Encoding {
        crate::color_management::source_of(
            self.video
                .as_ref()
                .and_then(|video| video.color)
                .and_then(|color| color.profile()),
        )
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// Length in frames at `rate`, or `None` when the media has no inherent duration.
    pub fn frames_at(&self, rate: Rational) -> Option<Frame> {
        match self.kind {
            MediaKind::Image => None,
            _ => self.duration_us.map(|d| rate.micros_to_frames_floor(d)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VideoInfo {
    /// Counter-clockwise display rotation from the stream's display matrix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rotation: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<crate::color_management::SourceColor>,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub codec: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u32,
    pub codec: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Fingerprint {
    #[ts(type = "number")]
    pub size_bytes: u64,
    #[ts(type = "number")]
    pub modified_unix_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Sequence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub timeline_color: Option<crate::color_management::TimelineColor>,
    pub id: SequenceId,
    pub name: String,
    pub format: SequenceFormat,
    /// Video tracks bottom to top, then audio tracks top to bottom, in one list. Order
    /// within a kind is stacking order: a later video track covers an earlier one.
    pub tracks: Vec<Track>,
}

impl Sequence {
    /// A sequence with one empty video track and one empty audio track.
    pub fn new(name: impl Into<String>, format: SequenceFormat) -> Self {
        Self {
            id: SequenceId::new(),
            timeline_color: None,
            name: name.into(),
            format,
            tracks: vec![
                Track::new(TrackKind::Video, "V1"),
                Track::new(TrackKind::Audio, "A1"),
            ],
        }
    }

    pub fn clips(&self) -> impl Iterator<Item = (&Track, &Clip)> {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
    }

    /// Frame after the last clip on any track; zero for an empty sequence.
    pub fn duration(&self) -> Frame {
        self.clips().map(|(_, c)| c.end()).max().unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SequenceFormat {
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub sample_rate: u32,
}

impl Default for SequenceFormat {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(24, 1),
            sample_rate: 48_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    /// Disabled tracks are not rendered, heard or exported as active.
    pub enabled: bool,
    /// Locked tracks reject every edit that would change their clips.
    pub locked: bool,
    /// Sorted by `start`, never overlapping.
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn new(kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id: TrackId::new(),
            kind,
            name: name.into(),
            enabled: true,
            locked: false,
            clips: Vec::new(),
        }
    }
}

/// The transform a clip has at one of its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Keyframe {
    /// Frames from the clip's first frame.
    #[ts(type = "number")]
    pub at: Frame,
    /// Where the picture is, how large, how turned and how opaque at that frame.
    pub transform: Transform,
    /// How the picture leaves this keyframe for the next: at a steady rate, or
    /// starting and ending gently.
    pub ease: Ease,
    /// The grade at that frame, when the clip's colour changes over it. Every
    /// keyframe of a clip has one or none does, and a clip whose keyframes do has no
    /// colour effect of its own: its colour is what its keyframes say.
    pub color: Option<crate::effect::Grade>,
}

/// How a picture travels from one keyframe to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Ease {
    /// At a steady rate, in a straight line.
    #[default]
    Linear,
    /// Slowly away, quickly through the middle, slowly in: what a move made by hand
    /// looks like. The curve is 3t² - 2t³, the usual one.
    Smooth,
}

impl Ease {
    /// How far along a leg the picture is after `done` of its `of` frames, as a
    /// fraction: the numerator and the denominator.
    pub fn progress(self, done: Frame, of: Frame) -> (i128, i128) {
        let (done, of) = (i128::from(done), i128::from(of.max(1)));
        match self {
            Ease::Linear => (done, of),
            Ease::Smooth => (done * done * (3 * of - 2 * done), of * of * of),
        }
    }
}

/// More than anybody sets by hand, and few enough that the expressions a renderer
/// builds from them stay a size it will read.
pub const MAX_KEYFRAMES: usize = 32;

/// A value part of the way from `a` to `b`, to the nearest whole thousandth.
pub(crate) fn between(a: Milli, b: Milli, done: i128, of: i128) -> Milli {
    let (a, b) = (i128::from(a), i128::from(b));
    let travelled = (b - a) * done;
    // Rounded half away from zero, so going from a to b and from b to a pass
    // through the same values.
    let step = (2 * travelled.abs() + of) / (2 * of) * travelled.signum();
    Milli::try_from(a + step).unwrap_or(if b > a { Milli::MAX } else { Milli::MIN })
}

impl Transform {
    /// The transform part of the way from this one to `to`: every number moved the
    /// same share of its own distance. A turn goes the way the numbers say, so 0 to
    /// 720 degrees is two whole turns and not none.
    pub fn toward(self, to: Transform, (done, of): (i128, i128)) -> Transform {
        let mix = |a, b| between(a, b, done, of);
        Transform {
            position: Offset {
                x: mix(self.position.x, to.position.x),
                y: mix(self.position.y, to.position.y),
            },
            scale: Scale {
                x: mix(self.scale.x, to.scale.x),
                y: mix(self.scale.y, to.scale.y),
            },
            rotation: mix(self.rotation, to.rotation),
            anchor: Offset {
                x: mix(self.anchor.x, to.anchor.x),
                y: mix(self.anchor.y, to.anchor.y),
            },
            opacity: mix(self.opacity, to.opacity),
        }
    }
}

/// One way of getting from a clip to the one after it.
///
/// A wipe is an edge crossing the frame the way its name says with the second picture
/// behind it, a push is the second picture coming in that way and pushing the first
/// out, a dip goes through the colour, and the iris opens the second picture out of
/// the middle in a circle.
// Each is one of the `xfade` transitions FFmpeg ships, which is the library they are
// drawn from: adding another is a variant here and its name there. The variants are
// described above rather than one by one because each description is paid for again
// in every tool list an agent is sent (AGENTS.md, invariant 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TransitionKind {
    #[default]
    CrossDissolve,
    DipToBlack,
    DipToWhite,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    PushLeft,
    PushRight,
    PushUp,
    PushDown,
    Iris,
}

impl TransitionKind {
    /// Every kind, in the order a list of them reads best.
    pub const ALL: [TransitionKind; 12] = [
        Self::CrossDissolve,
        Self::DipToBlack,
        Self::DipToWhite,
        Self::WipeLeft,
        Self::WipeRight,
        Self::WipeUp,
        Self::WipeDown,
        Self::PushLeft,
        Self::PushRight,
        Self::PushUp,
        Self::PushDown,
        Self::Iris,
    ];

    /// FFmpeg's name for it as an `xfade` transition, or none for the cross dissolve,
    /// which needs no filter: the later clip fades in on its alpha over the earlier.
    pub fn xfade(self) -> Option<&'static str> {
        match self {
            Self::CrossDissolve => None,
            Self::DipToBlack => Some("fadeblack"),
            Self::DipToWhite => Some("fadewhite"),
            Self::WipeLeft => Some("wipeleft"),
            Self::WipeRight => Some("wiperight"),
            Self::WipeUp => Some("wipeup"),
            Self::WipeDown => Some("wipedown"),
            Self::PushLeft => Some("slideleft"),
            Self::PushRight => Some("slideright"),
            Self::PushUp => Some("slideup"),
            Self::PushDown => Some("slidedown"),
            Self::Iris => Some("circleopen"),
        }
    }

    /// What a person calls it.
    pub fn title(self) -> &'static str {
        match self {
            Self::CrossDissolve => "Cross Dissolve",
            Self::DipToBlack => "Dip to Black",
            Self::DipToWhite => "Dip to White",
            Self::WipeLeft => "Wipe Left",
            Self::WipeRight => "Wipe Right",
            Self::WipeUp => "Wipe Up",
            Self::WipeDown => "Wipe Down",
            Self::PushLeft => "Push Left",
            Self::PushRight => "Push Right",
            Self::PushUp => "Push Up",
            Self::PushDown => "Push Down",
            Self::Iris => "Iris",
        }
    }
}

/// Where a transition sits against the cut it was put on: half each side of it,
/// which is what every editor does unless told, or all of it after, or all before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TransitionAlign {
    #[default]
    Center,
    Start,
    End,
}

/// A transition into a clip from the one before it, as long as the clip's fade in.
// The document holds one form of it: the later clip begins where the transition
// begins, and the earlier one is held on past its own end for the length of it. A
// transition centred on a cut is that same thing with the edit rolled back by half
// its length, which is how it is made, and `cut` remembers how far, so that taking
// the transition off puts the cut back where it was and an interchange file can say
// which side of the cut each part of it falls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Frames from the clip's first frame to the cut it was put on: zero when it
    /// starts on the cut.
    #[ts(type = "number")]
    pub cut: Frame,
}

impl Transition {
    /// How it sits against its cut, read back from where the cut is in it.
    pub fn align(self, frames: Frame) -> TransitionAlign {
        if self.cut <= 0 {
            TransitionAlign::Start
        } else if self.cut >= frames {
            TransitionAlign::End
        } else {
            TransitionAlign::Center
        }
    }
}

/// How a clip's picture is combined with what is under it.
///
/// Each mode but `normal` works on the colours of the two pictures, channel by
/// channel, where the clip covers the layers below, and the clip's opacity then says
/// how much of the result is used. They are the modes every editor has, with the
/// names and the arithmetic every editor gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BlendMode {
    /// The clip covers what is under it.
    #[default]
    Normal,
    /// Darkens: white in the clip changes nothing, black gives black.
    Multiply,
    /// Lightens: black in the clip changes nothing, white gives white.
    Screen,
    /// Multiplies where the layers under are dark and screens where they are light,
    /// for more contrast.
    Overlay,
    /// A gentler overlay.
    SoftLight,
    /// Adds the two, as light does. For flares, fire and glows shot on black.
    Add,
    /// Keeps whichever of the two is darker.
    Darken,
    /// Keeps whichever of the two is lighter.
    Lighten,
    /// How far apart the two are. Identical pictures give black, which is how two
    /// versions of a shot are checked against each other.
    Difference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    /// First frame on the timeline.
    #[ts(type = "number")]
    pub start: Frame,
    /// Length on the timeline, at least one frame.
    #[ts(type = "number")]
    pub duration: Frame,
    pub enabled: bool,
    /// Clips sharing a link move, trim, split and delete together and must share
    /// `start`, `duration` and source range. A transform is not shared: it belongs to
    /// the picture, and the audio half of a pair has none.
    pub link: Option<LinkId>,
    /// Where the picture sits in the frame. Identity on an audio clip.
    pub transform: Transform,
    /// How the picture is combined with the layers under it. `normal` on an audio
    /// clip, which has no picture to combine.
    pub blend: BlendMode,
    /// The transform at chosen frames of the clip, for a picture that moves, grows,
    /// turns or fades over time. Empty for a clip that sits still, which is most of
    /// them; then `transform` is the whole story. Otherwise sorted by frame, and
    /// `transform` is kept equal to the first, so that a reader who knows nothing of
    /// keyframes still draws the clip where it starts.
    pub keyframes: Vec<Keyframe>,
    /// How fast the media plays, in thousandths: `MILLI` is its own speed, 2000 twice
    /// as fast. `duration` is always the length on the timeline, so a faster clip
    /// reads more of its media in the same number of frames.
    pub speed: Milli,
    /// How the speed changes across the clip, in thousandths, from `-MAX_RAMP` to
    /// `MAX_RAMP`. Nought plays at `speed` throughout. Otherwise `speed` is the
    /// average, and the clip starts at `speed * (1 - ramp)` and ends at `speed * (1 +
    /// ramp)`, changing steadily between: 500 starts at half the average and ends at
    /// one and a half times it. The clip reads the same stretch of media in the same
    /// time whatever this is; only how it travels through that stretch changes, which
    /// is what lets everything that asks how long a clip is go on not caring.
    pub ramp: Milli,
    /// Frames over which the clip comes up from nothing at its head: the picture from
    /// transparent, the sound from silence. Zero is a cut.
    #[ts(type = "number")]
    pub fade_in: Frame,
    /// The transition the fade in is, when it is one from the clip before it on the
    /// same track rather than a fade up from nothing. The clip before keeps playing
    /// for as long as the fade in lasts, from media past its own end, and the two are
    /// mixed across those frames the way the transition's kind says. Only ever there
    /// on a clip that begins exactly where another ends and has a fade in.
    pub transition_in: Option<Transition>,
    /// Frames over which it goes down to nothing at its tail.
    #[ts(type = "number")]
    pub fade_out: Frame,
    /// How loud the sound is, in thousandths of a decibel from unchanged. Zero on a
    /// video-track clip, which has no sound of its own.
    pub gain: Milli,
    /// What is done to the picture or the sound: at most one of each kind, held in
    /// the order they apply (see [`crate::effect`]).
    pub effects: Vec<Effect>,
    /// Serial corrections, applied from first to last.
    pub color_nodes: Vec<crate::color::ColorNode>,
    pub source: ClipSource,
}

/// Slowest and fastest a clip may play: a tenth of its speed to sixteen times it.
pub const MIN_SPEED: Milli = MILLI / 10;
pub const MAX_SPEED: Milli = 16 * MILLI;
/// The most a clip's speed may lean one way or the other across it: nine tenths, so
/// that the slow end still moves and the clip never stops or runs backwards.
pub const MAX_RAMP: Milli = 900;
/// Quietest and loudest a clip may be set: 60 dB down, which is silence for every
/// practical purpose, to 24 dB up.
pub const MIN_GAIN: Milli = -60 * MILLI;
pub const MAX_GAIN: Milli = 24 * MILLI;

/// How many frames of media a stretch of timeline reads at a given speed.
///
/// Rounded up, so a clip never claims fewer source frames than it will show: the
/// check that a clip stays inside its media has to hold for the last frame too.
pub fn source_frames(timeline: Frame, speed: Milli) -> Frame {
    let (speed, unit) = (Frame::from(speed), Frame::from(MILLI));
    // Saturating, because this runs on a document before it has been validated: a
    // hand-edited file with an absurd duration must be refused, not overflow.
    timeline
        .saturating_mul(speed)
        .saturating_add(unit - 1)
        .div_euclid(unit)
}

/// How many frames of timeline a stretch of media fills at a given speed. Rounded
/// down, the inverse of [`source_frames`], so the two never disagree about whether a
/// clip fits.
pub fn timeline_frames(source: Frame, speed: Milli) -> Frame {
    source
        .saturating_mul(Frame::from(MILLI))
        .div_euclid(Frame::from(speed.max(1)))
}

impl Clip {
    /// The transform the clip has `into` frames from its first: the one transform it
    /// has, or the one its keyframes give at that frame. Between two keyframes the
    /// picture moves in a straight line at a steady rate; before the first and after
    /// the last it holds.
    pub fn transform_at(&self, into: Frame) -> Transform {
        let keys = &self.keyframes;
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return self.transform;
        };
        if into <= first.at {
            return first.transform;
        }
        if into >= last.at {
            return last.transform;
        }
        let next = keys.partition_point(|k| k.at <= into);
        let (a, b) = (keys[next - 1], keys[next]);
        a.transform
            .toward(b.transform, a.ease.progress(into - a.at, b.at - a.at))
    }

    /// The grade the clip has `into` frames from its first, when its keyframes carry
    /// one: between two it goes from one to the other as the transform does, and it
    /// holds before the first and after the last. None for a clip whose colour does
    /// not change, whose grade (if it has one) is an ordinary effect.
    pub fn color_at(&self, into: Frame) -> Option<crate::effect::Grade> {
        let keys = &self.keyframes;
        let (first, last) = (keys.first()?, keys.last()?);
        let (from, to) = (first.color?, last.color?);
        if into <= first.at {
            return Some(from);
        }
        if into >= last.at {
            return Some(to);
        }
        let next = keys.partition_point(|k| k.at <= into);
        let (a, b) = (keys[next - 1], keys[next]);
        let (ga, gb) = (a.color?, b.color?);
        let (done, of) = a.ease.progress(into - a.at, b.at - a.at);
        let mix = |x, y| between(x, y, done, of);
        Some(crate::effect::Grade {
            brightness: mix(ga.brightness, gb.brightness),
            contrast: mix(ga.contrast, gb.contrast),
            saturation: mix(ga.saturation, gb.saturation),
            gamma: mix(ga.gamma, gb.gamma),
        })
    }

    /// The keyframes of the stretch of this clip that starts `from` frames in and
    /// lasts `length`, counted from that stretch's own first frame: what a clip made
    /// by cutting this one down to that stretch has to have to move as this one did.
    ///
    /// A key is put on each end of the stretch, at whatever the clip was doing there,
    /// so a cut through the middle of a move leaves both halves moving as before.
    pub fn keyframes_within(&self, from: Frame, length: Frame) -> Vec<Keyframe> {
        if self.keyframes.is_empty() || length < 1 {
            return Vec::new();
        }
        let last = length - 1;
        // The leg a frame is on, for the ease the new end keyframes take: each half
        // of a cut move then leaves its first frame as the whole left its keyframe.
        // A cut through a smooth move is the one case that cannot come out the same:
        // each half eases on its own, where the whole eased once.
        let ease_at = |into: Frame| {
            let before = self.keyframes.partition_point(|k| k.at <= into);
            self.keyframes[before.saturating_sub(1)].ease
        };
        let mut out = vec![Keyframe {
            at: 0,
            transform: self.transform_at(from),
            ease: ease_at(from),
            color: self.color_at(from),
        }];
        out.extend(
            self.keyframes
                .iter()
                .filter(|k| k.at > from && k.at < from + last)
                .map(|k| Keyframe {
                    at: k.at - from,
                    ..*k
                }),
        );
        if last > 0 {
            out.push(Keyframe {
                at: last,
                transform: self.transform_at(from + last),
                ease: ease_at(from + last),
                color: self.color_at(from + last),
            });
        }
        out
    }

    /// A clip as it is first placed: at the media's own speed and level, with no fades
    /// and no effects.
    pub fn placed(
        name: impl Into<String>,
        start: Frame,
        duration: Frame,
        link: Option<LinkId>,
        source: ClipSource,
    ) -> Self {
        Self {
            id: ClipId::new(),
            name: name.into(),
            start,
            duration,
            enabled: true,
            link,
            transform: Transform::IDENTITY,
            blend: BlendMode::Normal,
            keyframes: Vec::new(),
            speed: MILLI,
            ramp: 0,
            fade_in: 0,
            transition_in: None,
            fade_out: 0,
            gain: 0,
            effects: Vec::new(),
            color_nodes: Vec::new(),
            source,
        }
    }

    /// Frame after the clip's last frame.
    pub fn end(&self) -> Frame {
        self.start.saturating_add(self.duration)
    }

    /// How many frames of its media the clip reads, in sequence frames.
    pub fn source_duration(&self) -> Frame {
        source_frames(self.duration, self.speed)
    }

    /// The first frame of media the clip does not read.
    pub fn source_end(&self) -> Frame {
        self.source
            .source_start()
            .saturating_add(self.source_duration())
    }

    /// Which frame of its media is showing `offset` frames into the clip.
    pub fn source_frame_at(&self, offset: Frame) -> Frame {
        self.source
            .source_start()
            .saturating_add(self.source_travelled(offset))
    }

    /// How many frames of media the clip has got through `offset` frames in.
    ///
    /// At a steady speed that is the offset times the speed. With a ramp the clip
    /// covers the same media by its end but not at an even rate: after a share `u` of
    /// its length it has covered `u + r(u² - u)` of its media, which is what a speed
    /// going steadily from `1 - r` to `1 + r` of the average adds up to. Past its own
    /// end, where the clip before a dissolve is held on, it carries on at the speed it
    /// ended at.
    fn source_travelled(&self, offset: Frame) -> Frame {
        let steady = |frames: Frame, speed: i128| -> Frame {
            let got = i128::from(frames) * speed / i128::from(MILLI);
            Frame::try_from(got).unwrap_or(Frame::MAX)
        };
        if self.ramp == 0 || self.duration < 1 {
            return steady(offset, i128::from(self.speed));
        }
        let (d, r) = (i128::from(self.duration), i128::from(self.ramp));
        let total = i128::from(self.source_duration());
        if offset >= self.duration {
            let ending = i128::from(self.speed) * (i128::from(MILLI) + r) / i128::from(MILLI);
            let past = steady(offset - self.duration, ending);
            return Frame::try_from(total)
                .unwrap_or(Frame::MAX)
                .saturating_add(past);
        }
        let o = i128::from(offset.max(0));
        let unit = i128::from(MILLI);
        // total * (u + r(u² - u)), with u = o / d, kept whole until the last division.
        let got = total * (o * d * unit + r * (o * o - o * d)) / (d * d * unit);
        Frame::try_from(got).unwrap_or(Frame::MAX)
    }

    /// How far into the clip the frame `source_into` frames into its stretch of media
    /// is showing: the other way through [`Clip::source_frame_at`]. The last frame of
    /// the clip that has not yet gone past that point of the media.
    pub fn timeline_offset_for(&self, source_into: Frame) -> Frame {
        if self.ramp == 0 {
            return timeline_frames(source_into, self.speed);
        }
        // The media covered only ever grows along the clip, so the place is found by
        // halving, against the same arithmetic that says what is showing.
        let (mut low, mut high) = (0, self.duration.max(0));
        while low < high {
            let middle = low + (high - low + 1) / 2;
            if self.source_travelled(middle) <= source_into {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        low
    }

    /// The media a stretch of the clip reads: where it starts and how many frames.
    pub fn source_span(&self, into: Frame, length: Frame) -> (Frame, Frame) {
        let from = self.source_frame_at(into);
        if self.ramp == 0 {
            return (from, source_frames(length, self.speed));
        }
        (from, (self.source_frame_at(into + length) - from).max(1))
    }

    /// The speed and the ramp a clip cut down to the stretch from `from` lasting
    /// `length` has to have, to play that stretch exactly as this clip does.
    ///
    /// A piece of a ramp is a ramp: it starts and ends at the speeds the whole had at
    /// its two ends, so its average is different and it leans less. The speed is the
    /// one whose rounding gives exactly the media that stretch covered. When there is
    /// no such speed in range, which takes a cut a frame or two from the end of an
    /// extreme ramp, the piece plays at the clip's own speed without a ramp rather
    /// than not being cut at all.
    pub fn retimed_within(&self, from: Frame, length: Frame) -> (Milli, Milli) {
        if self.ramp == 0 || length < 1 || self.duration < 1 {
            return (self.speed, 0);
        }
        let covered = self.source_travelled(from + length) - self.source_travelled(from);
        let speed = i128::from(covered) * i128::from(MILLI) / i128::from(length);
        let speed = Milli::try_from(speed).unwrap_or(Milli::MAX);
        let fits =
            (MIN_SPEED..=MAX_SPEED).contains(&speed) && source_frames(length, speed) == covered;
        if !fits {
            return (self.speed, 0);
        }
        let (d, r, unit) = (
            i128::from(self.duration),
            i128::from(self.ramp),
            i128::from(MILLI),
        );
        let (from, length) = (i128::from(from), i128::from(length));
        // The average of 1 + r(2u - 1) over the stretch, times d, in thousandths.
        let average = d * unit + r * (2 * from + length - d);
        let ramp = if average > 0 {
            r * length * unit / average
        } else {
            0
        };
        (
            speed,
            Milli::try_from(ramp)
                .unwrap_or(0)
                .clamp(-MAX_RAMP, MAX_RAMP),
        )
    }

    /// The effect of one kind, when the clip has it.
    pub fn effect(&self, kind: crate::effect::EffectKind) -> Option<&Effect> {
        self.effects.iter().find(|e| e.kind() == kind)
    }

    pub fn contains(&self, frame: Frame) -> bool {
        frame >= self.start && frame < self.end()
    }
}

/// A point in the frame, as an offset from its centre in thousandths of a pixel.
///
/// Centre relative rather than absolute, which is how Resolve measures pan and tilt and
/// unlike Premiere's Position. Two reasons: the identity transform is then all zeros, and
/// a centred clip stays centred when the sequence is resized, so no default has to be
/// recomputed when the format changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Offset {
    /// Positive is right.
    pub x: Milli,
    /// Positive is down.
    pub y: Milli,
}

/// Horizontal and vertical size as thousandths of the fitted picture.
///
/// Its own type rather than an `Offset`: the unit is a factor, not a pixel, and one is
/// the identity rather than zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Scale {
    pub x: Milli,
    pub y: Milli,
}

/// Where a clip's picture sits in the sequence frame, and how opaque it is.
///
/// Applied after the clip has been fitted to the frame the way the renderer fits it
/// (scaled to fit without cropping, centred), so the same numbers mean the same picture
/// whatever the source resolution is, and an identity transform is exactly today's
/// behaviour. Order: scale, then rotate, both about `anchor`, then translate by
/// `position`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Transform {
    /// Where the anchor lands, from the centre of the frame.
    pub position: Offset,
    /// Size as a factor of the fitted picture: `MILLI` leaves it alone. Always positive,
    /// so there is no flip here; that is its own effect when it arrives.
    pub scale: Scale,
    /// Clockwise rotation in thousandths of a degree.
    pub rotation: Milli,
    /// The point scale and rotation turn about, from the centre of the fitted picture.
    pub anchor: Offset,
    /// `MILLI` is opaque, zero invisible.
    pub opacity: Milli,
}

impl Transform {
    /// The picture the renderer drew before transforms existed: fitted, centred, opaque.
    pub const IDENTITY: Self = Self {
        position: Offset { x: 0, y: 0 },
        scale: Scale { x: MILLI, y: MILLI },
        rotation: 0,
        anchor: Offset { x: 0, y: 0 },
        opacity: MILLI,
    };

    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    /// True when the clip fills the frame and hides whatever is under it, which lets a
    /// compositor skip the layers below. Conservative: it answers no whenever a
    /// transform is present at all, because a scaled or rotated clip may still cover the
    /// frame and proving it is not worth the arithmetic.
    pub fn is_opaque_fill(self) -> bool {
        self.is_identity()
    }

    /// Position in frame pixels, right and down from the centre.
    pub fn position_px(self) -> (f64, f64) {
        (units(self.position.x), units(self.position.y))
    }

    /// Anchor in pixels of the fitted picture, right and down from its centre.
    pub fn anchor_px(self) -> (f64, f64) {
        (units(self.anchor.x), units(self.anchor.y))
    }

    /// Size as a plain factor, where 1.0 is the fitted picture.
    pub fn scale_factor(self) -> (f64, f64) {
        (units(self.scale.x), units(self.scale.y))
    }

    pub fn rotation_degrees(self) -> f64 {
        units(self.rotation)
    }

    pub fn rotation_radians(self) -> f64 {
        self.rotation_degrees().to_radians()
    }

    /// Alpha as a plain factor, where 1.0 is opaque.
    pub fn opacity_factor(self) -> f64 {
        units(self.opacity)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// What a clip plays. A file from the bin, or a 3D scene the project owns. Generated (AI)
/// sources are planned as a further variant. Anything that is not a file bakes to media
/// before export so interchange stays media-only (ADR-0011).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ClipSource {
    Media {
        media_id: MediaId,
        /// Offset into the media where the clip begins, in sequence frames.
        #[ts(type = "number")]
        source_start: Frame,
    },
    Scene {
        scene_id: SceneId,
        /// The scene frame the clip begins on. A scene has no length of its own, so
        /// this is only a place to start, like a still's, and any length is allowed.
        #[ts(type = "number")]
        source_start: Frame,
    },
}

impl ClipSource {
    /// The file this clip plays, or `None` for a clip of a scene.
    pub fn media_id(&self) -> Option<MediaId> {
        match self {
            ClipSource::Media { media_id, .. } => Some(*media_id),
            ClipSource::Scene { .. } => None,
        }
    }

    /// The scene this clip plays, or `None` for a clip of a file.
    pub fn scene_id(&self) -> Option<SceneId> {
        match self {
            ClipSource::Scene { scene_id, .. } => Some(*scene_id),
            ClipSource::Media { .. } => None,
        }
    }

    pub fn source_start(&self) -> Frame {
        match self {
            ClipSource::Media { source_start, .. } | ClipSource::Scene { source_start, .. } => {
                *source_start
            }
        }
    }

    pub fn with_source_start(&self, value: Frame) -> Self {
        match self {
            ClipSource::Media { media_id, .. } => ClipSource::Media {
                media_id: *media_id,
                source_start: value,
            },
            ClipSource::Scene { scene_id, .. } => ClipSource::Scene {
                scene_id: *scene_id,
                source_start: value,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::EffectKind;

    fn clip_at(speed: Milli, source_start: Frame, duration: Frame) -> Clip {
        let mut clip = Clip::placed(
            "c",
            10,
            duration,
            None,
            ClipSource::Media {
                media_id: MediaId::new(),
                source_start,
            },
        );
        clip.speed = speed;
        clip
    }

    #[test]
    fn a_stretch_of_timeline_reads_the_media_it_needs_rounded_up() {
        assert_eq!(source_frames(24, 2000), 48);
        assert_eq!(source_frames(24, 500), 12);
        assert_eq!(source_frames(5, 1500), 8, "7.5 frames needs 8");
        assert_eq!(
            source_frames(1, MIN_SPEED),
            1,
            "a tenth of a frame needs one"
        );
        assert_eq!(source_frames(3, MILLI), 3);
        assert_eq!(source_frames(0, 2000), 0);
    }

    #[test]
    fn a_stretch_of_media_fills_the_timeline_it_can_rounded_down() {
        assert_eq!(timeline_frames(48, 2000), 24);
        assert_eq!(timeline_frames(12, 500), 24);
        assert_eq!(timeline_frames(7, 1500), 4, "4.67 frames fills 4");
        assert_eq!(timeline_frames(1, MAX_SPEED), 0);
        assert_eq!(timeline_frames(0, 2000), 0);
        assert_eq!(timeline_frames(5, MILLI), 5);
    }

    #[test]
    fn a_speed_of_zero_does_not_divide_by_zero() {
        // Never a valid speed, but a document is checked after the arithmetic runs.
        assert_eq!(timeline_frames(5, 0), 5 * Frame::from(MILLI));
        assert_eq!(timeline_frames(5, -7), 5 * Frame::from(MILLI));
    }

    #[test]
    fn the_two_roundings_never_disagree_about_whether_a_clip_fits() {
        let speeds = [
            MIN_SPEED, 101, 250, 333, 500, 999, MILLI, 1001, 1500, 1999, 2000, 3333, 4000, 7777,
            15_999, MAX_SPEED,
        ];
        let frames: Vec<Frame> = (0..=130).chain([1000, 4799, 86_400, 1_000_000]).collect();
        for speed in speeds {
            for &source in &frames {
                // Filling the timeline with some media never takes more media than
                // there was to take.
                let fills = timeline_frames(source, speed);
                assert!(
                    source_frames(fills, speed) <= source,
                    "{source} frames at {speed}: fills {fills}"
                );
            }
            for &timeline in &frames {
                // And the media a stretch of timeline reads is always enough to fill
                // it, so a clip that fits its media is never found too long.
                let reads = source_frames(timeline, speed);
                assert!(
                    timeline_frames(reads, speed) >= timeline,
                    "{timeline} frames at {speed}: reads {reads}"
                );
            }
        }
    }

    #[test]
    fn normal_speed_maps_frames_one_to_one() {
        for frames in [0, 1, 2, 47, 100_000] {
            assert_eq!(source_frames(frames, MILLI), frames);
            assert_eq!(timeline_frames(frames, MILLI), frames);
        }
    }

    #[test]
    fn a_new_clip_is_at_normal_speed_with_nothing_done_to_it() {
        let clip = clip_at(MILLI, 0, 5);
        assert_eq!(clip.speed, MILLI);
        assert_eq!((clip.fade_in, clip.fade_out, clip.gain), (0, 0, 0));
        assert!(clip.effects.is_empty());
        assert!(clip.transform.is_identity());
    }

    #[test]
    fn the_frame_a_clip_shows_at_an_offset_follows_its_speed() {
        let normal = clip_at(MILLI, 30, 24);
        assert_eq!(normal.source_frame_at(0), 30);
        assert_eq!(normal.source_frame_at(7), 37);

        let double = clip_at(2000, 30, 24);
        assert_eq!(double.source_frame_at(0), 30);
        assert_eq!(double.source_frame_at(7), 44);

        let half = clip_at(500, 30, 24);
        assert_eq!(half.source_frame_at(6), 33);
        assert_eq!(half.source_frame_at(7), 33, "3.5 rounds down");
        assert_eq!(half.source_frame_at(8), 34);
    }

    #[test]
    fn the_end_of_what_a_clip_reads_is_its_source_start_plus_what_its_length_needs() {
        assert_eq!(clip_at(MILLI, 30, 24).source_end(), 54);
        assert_eq!(clip_at(2000, 30, 24).source_end(), 78);
        assert_eq!(clip_at(500, 30, 24).source_end(), 42);
        assert_eq!(clip_at(1500, 0, 5).source_duration(), 8);
        assert_eq!(clip_at(1500, 0, 5).source_end(), 8);
    }

    #[test]
    fn a_clip_ends_on_the_timeline_by_its_own_length_not_what_it_reads() {
        let clip = clip_at(2000, 0, 24);
        assert_eq!(clip.end(), 34);
        assert!(clip.contains(10) && clip.contains(33) && !clip.contains(34));
    }

    #[test]
    fn an_effect_is_found_by_its_kind() {
        let mut clip = clip_at(MILLI, 0, 5);
        clip.effects = vec![Effect::Deinterlace, Effect::Blur { radius: 2000 }];
        assert_eq!(
            clip.effect(EffectKind::Blur),
            Some(&Effect::Blur { radius: 2000 })
        );
        assert_eq!(
            clip.effect(EffectKind::Deinterlace),
            Some(&Effect::Deinterlace)
        );
        assert_eq!(clip.effect(EffectKind::Sharpen), None);
    }
}
