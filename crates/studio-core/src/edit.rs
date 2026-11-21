//! Edit commands: the only way the document changes.
//!
//! [`apply`] runs a command against a copy of the project, normalizes links, validates the
//! result, and returns the new project. If any step fails the original is untouched, so a
//! rejected command is always a no-op. The UI, keyboard shortcuts and a future agent all
//! issue these same commands.
//!
//! Placement onto occupied frames uses overwrite semantics, as in an NLE overwrite edit:
//! clips underneath are trimmed, split or removed to make room. A linked video and audio
//! pair underneath is overwritten whole and stays linked, unless part of it sits on a
//! track the edit does not touch.

use crate::effect::{Effect, EffectKind};
use crate::ids::{ClipId, LinkId, MediaId, SequenceId, TrackId};
use crate::model::{
    timeline_frames, BlendMode, Clip, ClipSource, Ease, Keyframe, MediaAsset, Milli, Offset,
    Project, Scale, Sequence, SequenceFormat, Track, TrackKind, Transform, MAX_GAIN, MAX_KEYFRAMES,
    MAX_SPEED, MILLI, MIN_GAIN, MIN_SPEED,
};
use crate::time::Frame;
use crate::validate::{ValidationError, MAX_NAME_LEN, MAX_OFFSET, MAX_ROTATION, MAX_SCALE};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use ts_rs::TS;

/// Default length of a still image dropped on the timeline.
pub const DEFAULT_IMAGE_SECONDS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum ClipEdge {
    Start,
    End,
}

/// Where one stream of inserted media goes.
///
/// Explicit on purpose: "this media has no such stream, or I do not want it placed" and
/// "I wanted to place this stream but found no track for it" are different intents, and
/// a single "no track" value cannot tell them apart. Inferring one from the other is how
/// a drop onto a sequence whose only audio track is locked lays down the picture and
/// loses the sound with nothing on screen to say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", content = "trackId", rename_all = "camelCase")]
#[ts(export)]
pub enum TrackChoice {
    /// Place on this track: it must be in the target sequence, of the matching kind and
    /// unlocked.
    Track(TrackId),
    /// Add a track of the matching kind to the target sequence and place there.
    New,
    /// Leave this stream off the timeline.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum EditCommand {
    /// Sets the color space a sequence is graded in, which turns on color nodes for its clips. Nothing is converted for it: nodes work on the numbers that reach them, and exposure and white balance read what those numbers are from here. Null restores the original effect-based rendering.
    SetSequenceColor {
        /// The sequence to change.
        sequence_id: SequenceId,
        /// The timeline color space and gamma, usually DaVinci Wide Gamut and DaVinci Intermediate, or null for the original rendering.
        configuration: Option<crate::color_management::TimelineColor>,
    },
    /// Records what a media asset was shot in, when the file does not say or says it wrongly. It converts nothing by itself: it is what a clip's first color space transform is filled in with when its nodes are set up. Clear it to go back to what the file says.
    SetMediaInputProfile {
        /// The asset in the media bin.
        media_id: MediaId,
        /// What the asset was shot in, or null for what the file says.
        profile: Option<crate::color_management::InputProfile>,
    },
    /// Renames the project. The name is trimmed and must be 1 to 256 characters.
    RenameProject {
        /// The new name, 1 to 256 characters.
        name: String,
    },
    /// The frame rate can change only while that sequence is empty, because every
    /// frame count stored in it is relative to the rate.
    SetSequenceFormat {
        /// The sequence to change.
        sequence_id: SequenceId,
        /// The whole format: frame size in pixels (even, at most 8192), frame rate as
        /// a fraction such as 24000/1001, and sample rate (44100, 48000 or 96000).
        format: SequenceFormat,
    },
    /// A new empty sequence, which becomes the last in the bin.
    AddSequence {
        /// What to call it, 1 to 256 characters.
        name: String,
        /// Frame size in pixels (even, at most 8192), frame rate as a fraction such as
        /// 24/1, and sample rate (44100, 48000 or 96000).
        format: SequenceFormat,
    },
    /// Removes one sequence and everything on its timeline. The media it used stays in
    /// the bin. Rejected for the last sequence: a project always has one.
    RemoveSequence {
        /// The sequence to remove, with everything on its timeline.
        sequence_id: SequenceId,
    },
    /// Renames one sequence. The name is trimmed and must be 1 to 256 characters.
    RenameSequence {
        /// The sequence to rename.
        sequence_id: SequenceId,
        /// The new name, 1 to 256 characters.
        name: String,
    },
    /// Adds probed assets to the bin. An asset whose path is already in the bin is skipped.
    ImportMedia { assets: Vec<MediaAsset> },
    /// Names a smaller copy of a media file for the viewer to play in place of the
    /// original, or with no path takes it away. Changes nothing about what is
    /// exported: a render always reads the original.
    SetMediaProxy {
        /// The media, as it is in the bin.
        media_id: MediaId,
        /// Absolute path to the smaller copy. Left out, the media has no proxy.
        path: Option<String>,
    },
    /// Takes one asset out of the bin. The file on disk is not touched. Rejected
    /// while any clip on any timeline still uses the media.
    RemoveMedia {
        /// The asset to take out of the bin.
        media_id: MediaId,
    },
    /// Adds an empty track of this kind, named from the kind and how many of that kind
    /// there already are (V1, V2, A1). It goes last among its own kind, which puts a new
    /// video track on top of the stack and a new audio track at the bottom. The new
    /// track's id comes back in the report.
    AddTrack {
        /// The sequence to add the track to.
        sequence_id: SequenceId,
        /// `video` or `audio`.
        kind: TrackKind,
    },
    /// Removes a track and every clip on it. Rejected while the track is locked. A
    /// track knows its own sequence, so the command does not name one.
    RemoveTrack {
        /// The track to remove, with every clip on it.
        track_id: TrackId,
    },
    /// Turns a track's output on or off, and locks or unlocks it against editing. A
    /// field left out keeps the value it had, so either can be set without sending
    /// the other back unchanged. A disabled track still holds its clips; it is left out
    /// of playback and of the render. Locking changes what may be edited, not what
    /// plays.
    SetTrackState {
        /// The track to change.
        track_id: TrackId,
        /// False leaves the track out of playback and the render. Left out, unchanged.
        enabled: Option<bool>,
        /// True refuses every edit to the track's clips. Left out, unchanged.
        locked: Option<bool>,
    },
    /// Places media on the timeline. `videoTrack` and `audioTrack` each say where that
    /// stream goes, or that it is left out; two streams placed together are linked.
    InsertMedia {
        /// The sequence to place it in.
        sequence_id: SequenceId,
        /// The asset in the bin to place.
        media_id: MediaId,
        /// Where on the timeline the clip begins. `end` appends after everything.
        #[ts(type = "number")]
        start: Frame,
        /// How far into the media the clip begins. Zero, or `start`, is its first
        /// frame.
        #[ts(type = "number")]
        source_start: Frame,
        /// How long the clip is, in frames of the timeline. Left out, the rest of the
        /// media, or five seconds for a still image.
        #[ts(type = "number | null")]
        duration: Option<Frame>,
        /// Where the picture goes.
        video_track: TrackChoice,
        /// Where the sound goes.
        audio_track: TrackChoice,
    },
    /// Moves a clip and its link group in time. `trackId` moves only this clip to
    /// another track of the same kind.
    MoveClip {
        /// The clip to move.
        clip_id: ClipId,
        /// Where its first frame goes.
        #[ts(type = "number")]
        start: Frame,
        /// Another track of the same kind to move this clip to. Left out, it stays on
        /// its track.
        track_id: Option<TrackId>,
    },
    /// Moves one edge of a clip and its link group to `frame`, clamped so the clip stays
    /// at least one frame long, inside its media, and clear of neighbouring clips.
    TrimClip {
        /// The clip to trim.
        clip_id: ClipId,
        /// Which edge moves: `start` or `end`.
        edge: ClipEdge,
        /// Where on the timeline that edge goes.
        #[ts(type = "number")]
        frame: Frame,
    },
    /// Splits every listed clip (and its link group) that spans `at`.
    SplitClips {
        /// The clips to cut. One that does not span the frame is left alone.
        clip_ids: Vec<ClipId>,
        /// The frame to cut at, which becomes the first frame of each right half.
        #[ts(type = "number")]
        at: Frame,
    },
    /// Removes each listed clip and the rest of its link group, so deleting a picture
    /// takes its sound with it. Rejected if any of them sits on a locked track.
    DeleteClips {
        /// The clips to remove.
        clip_ids: Vec<ClipId>,
    },
    /// Takes clips out of playback and the render while leaving them in place on the
    /// timeline. Reaches the whole link group, and is rejected if any of them sits on a
    /// locked track.
    SetClipsEnabled {
        /// The clips to turn on or off.
        clip_ids: Vec<ClipId>,
        /// False takes them out of playback and the render; true puts them back.
        enabled: bool,
    },
    /// Renames one clip. Unlike the commands that change timing, this does not reach
    /// the link group: a picture and its sound can be named separately. The name is
    /// trimmed and must be 1 to 256 characters, and the clip's track must be unlocked.
    RenameClip {
        /// The clip to rename.
        clip_id: ClipId,
        /// The new name, 1 to 256 characters.
        name: String,
    },
    /// Moves, scales, rotates or fades the picture of each listed clip. A field left
    /// out keeps the value it had, so a panel commits one number at a time without
    /// having to send the rest back unchanged. Out of range values are clamped, and
    /// rotation wraps, so this command cannot produce a transform the document would
    /// reject.
    ///
    /// Unlike the timing commands this does not reach the link group: a transform
    /// belongs to the picture, and the audio half of a pair has none.
    ///
    /// Every number is a whole count of thousandths, never a fraction: 1000 is one
    /// pixel, one degree, or a factor of one. Half opacity is 500, not 0.5.
    SetClipsTransform {
        /// The clips to change. They have to be on video tracks.
        clip_ids: Vec<ClipId>,
        /// Where the picture sits, as x and y in thousandths of a pixel right and down
        /// from the centre of the frame. Zero for both is centred.
        position: Option<Offset>,
        /// Size, as x and y in thousandths of the size the picture has when fitted to
        /// the frame. 1000 for both is unchanged; 500 is half size.
        scale: Option<Scale>,
        /// Clockwise turn in thousandths of a degree, so 90000 is a quarter turn.
        rotation: Option<Milli>,
        /// The point the picture scales and turns about, as x and y in thousandths of
        /// a pixel from the centre of the picture.
        anchor: Option<Offset>,
        /// 1000 is opaque and 0 is invisible.
        opacity: Option<Milli>,
    },
    /// Makes clips play faster or slower. Each clip keeps the stretch of media it was
    /// showing and changes length on the timeline to fit: twice as fast is half as
    /// long. A clip that would grow into the one after it stops there instead, and
    /// shows less. Reaches the whole link group, so a picture and its sound stay in
    /// step, and the pitch of the sound is kept.
    SetClipsSpeed {
        /// The clips to retime.
        clip_ids: Vec<ClipId>,
        /// Thousandths of normal speed: 1000 is unchanged, 2000 twice as fast, 500
        /// half speed. From 100 to 16000.
        speed: Milli,
    },
    /// Makes clips change speed across themselves instead of playing at one speed:
    /// a ramp. The clip still reads the same stretch of media in the same time, so
    /// nothing else on the timeline moves; it starts slower and ends faster than its
    /// speed, or the other way. Reaches the whole link group, and the pitch of the
    /// sound is kept. A still has no speed to ramp.
    SetClipsRamp {
        /// The clips to ramp.
        clip_ids: Vec<ClipId>,
        /// Thousandths, from -900 to 900. 0 is one steady speed. 500 starts at half
        /// the clip's speed and ends at one and a half times it; -500 is the reverse,
        /// fast then slow.
        ramp: Milli,
    },
    /// Brings clips up from nothing at their head, or down to nothing at their tail:
    /// the picture from or to transparent, the sound from or to silence. A field left
    /// out keeps the value it had. Reaches the whole link group. The two fades
    /// together are never longer than the clip.
    SetClipsFade {
        /// The clips to fade.
        clip_ids: Vec<ClipId>,
        /// Frames the fade in lasts. Zero is a cut.
        #[ts(type = "number | null")]
        fade_in: Option<Frame>,
        /// Frames the fade out lasts. Zero is a cut.
        #[ts(type = "number | null")]
        fade_out: Option<Frame>,
    },
    /// Dissolves into clips from the clip before each one on its track: over the given
    /// number of frames the earlier clip keeps playing underneath, from media past its
    /// own end, while the later one comes up over it, so picture and sound are mixed
    /// across the cut instead of cutting. Each clip has to begin exactly where another
    /// ends. Zero frames puts the cut back. Reaches the whole link group. The dissolve
    /// is as long as asked only if the earlier clip has that much media left after its
    /// end; with less, the earlier clip runs out part way through and the rest of the
    /// dissolve is over whatever is under it.
    SetClipsDissolve {
        /// The clips to dissolve into: the later clip of each pair.
        clip_ids: Vec<ClipId>,
        /// How many frames the dissolve lasts. Zero removes it.
        #[ts(type = "number")]
        frames: Frame,
    },
    /// Sets what a clip's picture is doing at one frame, so that it moves, grows,
    /// turns or fades over time: between two such frames the picture goes from one
    /// to the other in a straight line, at a steady rate or (`ease`: `smooth`)
    /// starting and ending gently, and before the first and
    /// after the last it holds. A field left out keeps the value the clip already has
    /// at that frame, so setting one thing at a frame does not disturb the others.
    /// One keyframe alone is not a move: the clip holds it from start to end. A move
    /// takes two, so to go from where a clip is to somewhere new, set a keyframe with
    /// nothing changed at the frame the move starts, then one at the frame it ends.
    /// Once a clip has keyframes, clip.set_transform no longer applies to it; this
    /// does.
    SetClipKeyframe {
        /// The clip. It has to be on a video track.
        clip_id: ClipId,
        /// The frame of the timeline to set it at, inside the clip.
        #[ts(type = "number")]
        frame: Frame,
        /// Where the picture sits, as x and y in thousandths of a pixel right and down
        /// from the centre of the frame.
        position: Option<Offset>,
        /// Size, as x and y in thousandths of the fitted size: 1000 is unchanged.
        scale: Option<Scale>,
        /// Clockwise turn in thousandths of a degree, from -360000 to 360000. 0 at one
        /// keyframe and 360000 at the next is one whole turn between them. Anything
        /// past a whole turn is wrapped round to what it looks like.
        rotation: Option<Milli>,
        /// The point the picture scales and turns about, in thousandths of a pixel
        /// from the centre of the picture.
        anchor: Option<Offset>,
        /// 1000 is opaque and 0 is invisible.
        opacity: Option<Milli>,
        /// How the picture leaves this keyframe for the next: `linear`, at a steady
        /// rate, or `smooth`, starting and ending gently. Left out, a new keyframe is
        /// linear and an existing one keeps what it had.
        ease: Option<Ease>,
        /// The grade at this frame, to make the clip's colour change over time:
        /// brightness, contrast, saturation and gamma, as the colour effect has them.
        /// The first time one is given, every keyframe of the clip takes the colour
        /// the clip had, so nothing else changes; from then on the clip's colour is
        /// what its keyframes say, and clip.set_effect with a colour no longer
        /// applies to it. Left out, a keyframe keeps the colour the clip has there.
        color: Option<crate::effect::Grade>,
    },
    /// Takes keyframes off a clip: the one at a frame, or all of them. With none left
    /// the clip sits still again, where its first keyframe had it.
    RemoveClipKeyframes {
        /// The clip.
        clip_id: ClipId,
        /// The frame of the timeline whose keyframe to remove. Left out, every one.
        #[ts(type = "number | null")]
        frame: Option<Frame>,
    },
    /// Chooses how the picture of clips is combined with the layers under them:
    /// covering them, which is `normal`, or darkening, lightening or adding to them.
    /// The clips have to be on video tracks, and the track under them is what they
    /// are combined with. Opacity still applies, to the combined result.
    SetClipsBlend {
        /// The clips to change. They have to be on video tracks.
        clip_ids: Vec<ClipId>,
        /// `normal`, `multiply`, `screen`, `overlay`, `softLight`, `add`, `darken`,
        /// `lighten` or `difference`.
        mode: BlendMode,
    },
    /// Makes the sound of clips louder or quieter. The clips have to be on audio
    /// tracks. Does not reach the link group: the level belongs to the sound.
    SetClipsGain {
        /// The clips to change. They have to be on audio tracks.
        clip_ids: Vec<ClipId>,
        /// Thousandths of a decibel from unchanged: 0 is as recorded, -6000 is 6 dB
        /// quieter, 6000 is 6 dB louder. From -60000 to 24000.
        gain: Milli,
    },
    /// Replaces the ordered color nodes on a picture clip. The numbers the file decodes to go through the nodes in order and what leaves the last one goes in the file, so a clip usually starts with a color space transform from what it was shot in to the timeline color space and ends with one to Rec.709. Each node has its own id within the clip. Disabled nodes retain their settings.
    SetClipColorNodes {
        /// The picture clip whose grade to edit.
        clip_id: ClipId,
        /// The complete list of up to 64 nodes in processing order.
        nodes: Vec<crate::color::ColorNode>,
        /// The previously read chain, if the edit should refuse intervening changes.
        expected: Option<Vec<crate::color::ColorNode>>,
    },
    /// Puts an effect on clips, or changes the one of that kind they already have: a
    /// clip has at most one of each. Picture effects go on clips on video tracks and
    /// sound effects on clips on audio tracks. Numbers out of range are clamped.
    /// Effects are applied in a fixed order whatever order they are set in.
    SetClipsEffect {
        /// The clips to affect.
        clip_ids: Vec<ClipId>,
        /// The effect and its settings.
        effect: Effect,
    },
    /// Takes one kind of effect off clips. A clip that does not have it is left alone.
    RemoveClipsEffect {
        /// The clips to take it off.
        clip_ids: Vec<ClipId>,
        /// Which effect to remove.
        kind: EffectKind,
    },
    /// Breaks the link between a picture and its sound so that each can then be moved,
    /// trimmed and deleted on its own. Unlinking any clip unlinks the whole group it
    /// belonged to.
    UnlinkClips {
        /// Any clip of each pair to separate.
        clip_ids: Vec<ClipId>,
    },
}

impl EditCommand {
    /// The name serde writes in the `type` tag, which is also how a caller names this
    /// command. Kept beside `label` so both matches fail to compile when a variant is
    /// added, rather than a new command quietly having no name to be called by.
    pub fn variant(&self) -> &'static str {
        match self {
            EditCommand::SetSequenceColor { .. } => "SetSequenceColor",
            EditCommand::SetMediaInputProfile { .. } => "SetMediaInputProfile",
            EditCommand::RenameProject { .. } => "RenameProject",
            EditCommand::SetSequenceFormat { .. } => "SetSequenceFormat",
            EditCommand::AddSequence { .. } => "AddSequence",
            EditCommand::RemoveSequence { .. } => "RemoveSequence",
            EditCommand::RenameSequence { .. } => "RenameSequence",
            EditCommand::ImportMedia { .. } => "ImportMedia",
            EditCommand::SetMediaProxy { .. } => "SetMediaProxy",
            EditCommand::RemoveMedia { .. } => "RemoveMedia",
            EditCommand::AddTrack { .. } => "AddTrack",
            EditCommand::RemoveTrack { .. } => "RemoveTrack",
            EditCommand::SetTrackState { .. } => "SetTrackState",
            EditCommand::InsertMedia { .. } => "InsertMedia",
            EditCommand::MoveClip { .. } => "MoveClip",
            EditCommand::TrimClip { .. } => "TrimClip",
            EditCommand::SplitClips { .. } => "SplitClips",
            EditCommand::DeleteClips { .. } => "DeleteClips",
            EditCommand::SetClipsEnabled { .. } => "SetClipsEnabled",
            EditCommand::RenameClip { .. } => "RenameClip",
            EditCommand::SetClipsTransform { .. } => "SetClipsTransform",
            EditCommand::SetClipsSpeed { .. } => "SetClipsSpeed",
            EditCommand::SetClipsRamp { .. } => "SetClipsRamp",
            EditCommand::SetClipsFade { .. } => "SetClipsFade",
            EditCommand::SetClipsDissolve { .. } => "SetClipsDissolve",
            EditCommand::SetClipKeyframe { .. } => "SetClipKeyframe",
            EditCommand::RemoveClipKeyframes { .. } => "RemoveClipKeyframes",
            EditCommand::SetClipsBlend { .. } => "SetClipsBlend",
            EditCommand::SetClipsGain { .. } => "SetClipsGain",
            EditCommand::SetClipColorNodes { .. } => "SetClipColorNodes",
            EditCommand::SetClipsEffect { .. } => "SetClipsEffect",
            EditCommand::RemoveClipsEffect { .. } => "RemoveClipsEffect",
            EditCommand::UnlinkClips { .. } => "UnlinkClips",
        }
    }

    /// Short human label for undo history and logs.
    pub fn label(&self) -> &'static str {
        match self {
            EditCommand::SetSequenceColor { .. } => "Change sequence color",
            EditCommand::SetMediaInputProfile { .. } => "Assign input color profile",
            EditCommand::RenameProject { .. } => "Rename project",
            EditCommand::SetSequenceFormat { .. } => "Change sequence settings",
            EditCommand::AddSequence { .. } => "Add sequence",
            EditCommand::RemoveSequence { .. } => "Remove sequence",
            EditCommand::RenameSequence { .. } => "Rename sequence",
            EditCommand::ImportMedia { .. } => "Import media",
            EditCommand::SetMediaProxy { .. } => "Change proxy",
            EditCommand::RemoveMedia { .. } => "Remove media",
            EditCommand::AddTrack { .. } => "Add track",
            EditCommand::RemoveTrack { .. } => "Remove track",
            EditCommand::SetTrackState { .. } => "Change track",
            EditCommand::InsertMedia { .. } => "Insert clip",
            EditCommand::MoveClip { .. } => "Move clip",
            EditCommand::TrimClip { .. } => "Trim clip",
            EditCommand::SplitClips { .. } => "Split",
            EditCommand::DeleteClips { .. } => "Delete",
            EditCommand::SetClipsEnabled { .. } => "Enable or disable clips",
            EditCommand::RenameClip { .. } => "Rename clip",
            EditCommand::SetClipsTransform { .. } => "Change transform",
            EditCommand::SetClipsSpeed { .. } => "Change speed",
            EditCommand::SetClipsRamp { .. } => "Change speed ramp",
            EditCommand::SetClipsFade { .. } => "Change fade",
            EditCommand::SetClipsDissolve { .. } => "Change dissolve",
            EditCommand::SetClipKeyframe { .. } => "Set keyframe",
            EditCommand::RemoveClipKeyframes { .. } => "Remove keyframes",
            EditCommand::SetClipsBlend { .. } => "Change blend mode",
            EditCommand::SetClipsGain { .. } => "Change level",
            EditCommand::SetClipColorNodes { .. } => "Edit color nodes",
            EditCommand::SetClipsEffect { .. } => "Change effect",
            EditCommand::RemoveClipsEffect { .. } => "Remove effect",
            EditCommand::UnlinkClips { .. } => "Unlink",
        }
    }
}

/// What a successful command created, so the UI can select it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EditReport {
    pub created_clips: Vec<ClipId>,
    pub created_media: Vec<MediaId>,
    pub created_tracks: Vec<TrackId>,
    pub created_sequence: Option<SequenceId>,
}

#[derive(Debug, Clone, PartialEq, Error, Serialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "code",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum EditError {
    #[error("{what} {id} not found")]
    NotFound { what: String, id: String },
    #[error("track {track} is locked")]
    TrackLocked { track: TrackId },
    #[error("track kind does not match")]
    WrongTrackKind,
    #[error("media {media} is used by clips on the timeline")]
    MediaInUse { media: MediaId },
    #[error("{reason}")]
    InvalidArgument { reason: String },
    #[error("edit would leave the project invalid: {source}")]
    Invalid { source: ValidationError },
}

impl From<ValidationError> for EditError {
    fn from(source: ValidationError) -> Self {
        EditError::Invalid { source }
    }
}

fn not_found(what: &str, id: impl ToString) -> EditError {
    EditError::NotFound {
        what: what.into(),
        id: id.to_string(),
    }
}

fn invalid(reason: &str) -> EditError {
    EditError::InvalidArgument {
        reason: reason.into(),
    }
}

/// Apply `command` to a copy of `project`. Returns the new project only if it validates.
pub fn apply(project: &Project, command: &EditCommand) -> Result<(Project, EditReport), EditError> {
    let mut next = project.clone();
    let report = apply_in_place(&mut next, command)?;
    normalize_links(&mut next);
    normalize_fades(&mut next);
    next.validate()?;
    Ok((next, report))
}

fn apply_in_place(p: &mut Project, command: &EditCommand) -> Result<EditReport, EditError> {
    let mut report = EditReport::default();
    match command {
        EditCommand::SetSequenceColor {
            sequence_id,
            configuration,
        } => {
            p.sequence_mut(*sequence_id)
                .ok_or_else(|| not_found("sequence", sequence_id))?
                .timeline_color = *configuration;
        }
        EditCommand::SetMediaInputProfile { media_id, profile } => {
            let asset = p
                .media
                .iter_mut()
                .find(|asset| asset.id == *media_id)
                .ok_or_else(|| not_found("media", media_id))?;
            let video = asset
                .video
                .as_mut()
                .ok_or_else(|| invalid("a source color profile requires a video or still image"))?;
            let mut color = video.color.unwrap_or_default();
            color.input_override = *profile;
            video.color = (color != Default::default()).then_some(color);
        }
        EditCommand::RenameProject { name } => {
            p.name = checked_name(name)?;
        }
        EditCommand::SetSequenceFormat {
            sequence_id,
            format,
        } => {
            let sequence = p
                .sequence_mut(*sequence_id)
                .ok_or_else(|| not_found("sequence", sequence_id))?;
            // Only this sequence's own clips matter: another sequence's frame counts
            // are measured against its own rate and are unaffected.
            if format.frame_rate != sequence.format.frame_rate && sequence.clips().next().is_some()
            {
                return Err(invalid(
                    "frame rate can change only while the sequence is empty",
                ));
            }
            sequence.format = *format;
        }
        EditCommand::AddSequence { name, format } => {
            let sequence = Sequence::new(checked_name(name)?, *format);
            report.created_sequence = Some(sequence.id);
            p.sequences.push(sequence);
        }
        EditCommand::RemoveSequence { sequence_id } => {
            if p.sequence(*sequence_id).is_none() {
                return Err(not_found("sequence", sequence_id));
            }
            if p.sequences.len() == 1 {
                return Err(invalid("a project keeps at least one sequence"));
            }
            p.sequences.retain(|s| s.id != *sequence_id);
        }
        EditCommand::RenameSequence { sequence_id, name } => {
            let name = checked_name(name)?;
            let sequence = p
                .sequence_mut(*sequence_id)
                .ok_or_else(|| not_found("sequence", sequence_id))?;
            sequence.name = name;
        }
        EditCommand::ImportMedia { assets } => {
            for asset in assets {
                if let Some(existing) = p.media.iter().find(|m| m.path == asset.path) {
                    report.created_media.push(existing.id);
                    continue;
                }
                report.created_media.push(asset.id);
                p.media.push(asset.clone());
            }
        }
        EditCommand::SetMediaProxy { media_id, path } => {
            if let Some(path) = path {
                if !path.starts_with('/')
                    || path.len() > crate::effect::MAX_PATH_LEN
                    || path.chars().any(char::is_control)
                {
                    return Err(invalid("a proxy is named by an absolute path"));
                }
            }
            let media = p
                .media
                .iter_mut()
                .find(|m| m.id == *media_id)
                .ok_or_else(|| not_found("media", media_id))?;
            if path.as_deref() == Some(media.path.as_str()) {
                return Err(invalid("a file cannot be its own proxy"));
            }
            media.proxy = path.clone();
        }
        EditCommand::RemoveMedia { media_id } => {
            if p.media(*media_id).is_none() {
                return Err(not_found("media", media_id));
            }
            if p.all_clips().any(|(_, c)| c.source.media_id() == *media_id) {
                return Err(EditError::MediaInUse { media: *media_id });
            }
            p.media.retain(|m| m.id != *media_id);
        }
        EditCommand::AddTrack { sequence_id, kind } => {
            if p.sequence(*sequence_id).is_none() {
                return Err(not_found("sequence", sequence_id));
            }
            report
                .created_tracks
                .push(add_track(p, *sequence_id, *kind));
        }
        EditCommand::RemoveTrack { track_id } => {
            ensure_unlocked(p, *track_id)?;
            // The track says which sequence it is in, so the command does not have to.
            if let Some(sequence) = p.sequence_of_track_mut(*track_id) {
                sequence.tracks.retain(|t| t.id != *track_id);
            }
        }
        EditCommand::SetTrackState {
            track_id,
            enabled,
            locked,
        } => {
            let track = p
                .track_mut(*track_id)
                .ok_or_else(|| not_found("track", track_id))?;
            if let Some(enabled) = enabled {
                track.enabled = *enabled;
            }
            if let Some(locked) = locked {
                track.locked = *locked;
            }
        }
        EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start,
            source_start,
            duration,
            video_track,
            audio_track,
        } => {
            let (clips, tracks) = insert_media(
                p,
                *sequence_id,
                *media_id,
                *start,
                *source_start,
                *duration,
                *video_track,
                *audio_track,
            )?;
            report.created_clips = clips;
            report.created_tracks = tracks;
        }
        EditCommand::MoveClip {
            clip_id,
            start,
            track_id,
        } => move_clip(p, *clip_id, *start, *track_id)?,
        EditCommand::TrimClip {
            clip_id,
            edge,
            frame,
        } => trim_clip(p, *clip_id, *edge, *frame)?,
        EditCommand::SplitClips { clip_ids, at } => {
            report.created_clips = split_clips(p, clip_ids, *at)?;
        }
        EditCommand::DeleteClips { clip_ids } => {
            let ids = expand_groups(p, clip_ids)?;
            ensure_clips_unlocked(p, &ids)?;
            for id in ids {
                remove_clip(p, id);
            }
        }
        EditCommand::SetClipsEnabled { clip_ids, enabled } => {
            let ids = expand_groups(p, clip_ids)?;
            ensure_clips_unlocked(p, &ids)?;
            for_each_clip_mut(p, &ids, |c| c.enabled = *enabled);
        }
        EditCommand::RenameClip { clip_id, name } => {
            let name = checked_name(name)?;
            ensure_clips_unlocked(p, &[*clip_id])?;
            for_each_clip_mut(p, &[*clip_id], |c| c.name = name.clone());
        }
        EditCommand::SetClipsTransform {
            clip_ids,
            position,
            scale,
            rotation,
            anchor,
            opacity,
        } => set_clips_transform(p, clip_ids, *position, *scale, *rotation, *anchor, *opacity)?,
        EditCommand::SetClipsSpeed { clip_ids, speed } => set_clips_speed(p, clip_ids, *speed)?,
        EditCommand::SetClipsRamp { clip_ids, ramp } => {
            let ids = expand_groups(p, clip_ids)?;
            ensure_clips_unlocked(p, &ids)?;
            let ramp = (*ramp).clamp(-crate::model::MAX_RAMP, crate::model::MAX_RAMP);
            // A still is one frame held: there is no speed for it to change.
            let still = |p: &Project, id: &ClipId| {
                p.find_clip(*id).is_some_and(|(_, c)| {
                    p.media(c.source.media_id())
                        .is_some_and(|m| m.kind == crate::model::MediaKind::Image)
                })
            };
            if ramp != 0 && ids.iter().any(|id| still(p, id)) {
                return Err(invalid("a still image has no speed to ramp"));
            }
            for_each_clip_mut(p, &ids, |c| c.ramp = ramp);
        }
        EditCommand::SetClipsFade {
            clip_ids,
            fade_in,
            fade_out,
        } => {
            let ids = expand_groups(p, clip_ids)?;
            ensure_clips_unlocked(p, &ids)?;
            if fade_in.is_some_and(|f| f < 0) || fade_out.is_some_and(|f| f < 0) {
                return Err(invalid("a fade cannot be shorter than nothing"));
            }
            // Longer than the clip is clamped by `normalize_fades`, with the fade in
            // taking precedence, the same as for a clip trimmed under its fades.
            for_each_clip_mut(p, &ids, |c| {
                if let Some(frames) = fade_in {
                    c.fade_in = *frames;
                }
                if let Some(frames) = fade_out {
                    c.fade_out = *frames;
                }
            });
        }
        EditCommand::SetClipsDissolve { clip_ids, frames } => {
            let ids = expand_groups(p, clip_ids)?;
            ensure_clips_unlocked(p, &ids)?;
            if *frames < 0 {
                return Err(invalid("a dissolve cannot be shorter than nothing"));
            }
            if *frames > 0 {
                for id in &ids {
                    let (track, clip) = p.find_clip(*id).expect("expanded ids exist");
                    if !track.clips.iter().any(|c| c.end() == clip.start) {
                        return Err(invalid(
                            "there is no clip ending where this one begins to dissolve from; \
                             move the two together first",
                        ));
                    }
                }
            }
            for_each_clip_mut(p, &ids, |c| {
                c.fade_in = *frames;
                c.dissolve_in = *frames > 0;
            });
        }
        EditCommand::SetClipKeyframe {
            clip_id,
            frame,
            position,
            scale,
            rotation,
            anchor,
            opacity,
            ease,
            color,
        } => {
            let ids = [*clip_id];
            ensure_kind(p, &ids, TrackKind::Video)?;
            ensure_clips_unlocked(p, &ids)?;
            let (_, clip) = p.find_clip(*clip_id).expect("checked above");
            if !(clip.start..clip.end()).contains(frame) {
                return Err(invalid(
                    "that frame is not inside the clip; a keyframe is set at a frame the clip is showing",
                ));
            }
            let at = *frame - clip.start;
            let patch = TransformPatch {
                position: *position,
                scale: *scale,
                rotation: *rotation,
                anchor: *anchor,
                opacity: *opacity,
            };
            let transform = patch.onto(clip.transform_at(at));
            let was = clip.keyframes.iter().find(|k| k.at == at).map(|k| k.ease);
            let exists = was.is_some();
            let ease = ease.or(was).unwrap_or_default();
            if !exists && clip.keyframes.len() >= MAX_KEYFRAMES {
                return Err(invalid("a clip has at most 32 keyframes"));
            }
            let color = color.map(crate::effect::Grade::clamped);
            for_each_clip_mut(p, &ids, |c| {
                // The first colour a keyframe is given turns the clip's colour from
                // an effect into something its keyframes say. Every keyframe starts
                // from the colour the clip had, so that only the one being set moves.
                let keyed = c.keyframes.first().is_some_and(|k| k.color.is_some());
                if color.is_some() && !keyed {
                    let had = match c.effect(EffectKind::Color) {
                        Some(Effect::Color {
                            brightness,
                            contrast,
                            saturation,
                            gamma,
                        }) => crate::effect::Grade {
                            brightness: *brightness,
                            contrast: *contrast,
                            saturation: *saturation,
                            gamma: *gamma,
                        },
                        _ => crate::effect::Grade::NEUTRAL,
                    };
                    for key in &mut c.keyframes {
                        key.color = Some(had);
                    }
                    c.effects.retain(|e| e.kind() != EffectKind::Color);
                    c.keyframes.retain(|k| k.at != at);
                    c.keyframes.push(Keyframe {
                        at,
                        transform,
                        ease,
                        color,
                    });
                } else {
                    // Otherwise what the clip already has there, coloured or not.
                    let here = color.or_else(|| c.color_at(at));
                    c.keyframes.retain(|k| k.at != at);
                    c.keyframes.push(Keyframe {
                        at,
                        transform,
                        ease,
                        color: here,
                    });
                }
                c.keyframes.sort_by_key(|k| k.at);
            });
        }
        EditCommand::RemoveClipKeyframes { clip_id, frame } => {
            let ids = [*clip_id];
            ensure_kind(p, &ids, TrackKind::Video)?;
            ensure_clips_unlocked(p, &ids)?;
            let (_, clip) = p.find_clip(*clip_id).expect("checked above");
            // Checked, because a caller can name any frame at all, and one far enough
            // off would otherwise overflow before it was found to match nothing.
            let at = match frame {
                None => None,
                Some(frame) => Some(
                    frame
                        .checked_sub(clip.start)
                        .filter(|at| clip.keyframes.iter().any(|k| k.at == *at))
                        .ok_or_else(|| invalid("the clip has no keyframe at that frame"))?,
                ),
            };
            for_each_clip_mut(p, &ids, |c| {
                // Where it starts is where it stays, when the last one goes.
                c.transform = c.transform_at(0);
                let colour = c.color_at(0);
                c.keyframes.retain(|k| at.is_some_and(|at| k.at != at));
                // And the colour it started with is its colour again, as an effect.
                if let (true, Some(grade)) = (c.keyframes.is_empty(), colour) {
                    let effect = grade.as_effect();
                    if !effect.is_neutral() {
                        c.effects.push(effect);
                        c.effects.sort_by_key(Effect::kind);
                    }
                }
            });
        }
        EditCommand::SetClipsBlend { clip_ids, mode } => {
            ensure_kind(p, clip_ids, TrackKind::Video)?;
            ensure_clips_unlocked(p, clip_ids)?;
            for_each_clip_mut(p, clip_ids, |c| c.blend = *mode);
        }
        EditCommand::SetClipsGain { clip_ids, gain } => {
            ensure_kind(p, clip_ids, TrackKind::Audio)?;
            ensure_clips_unlocked(p, clip_ids)?;
            let gain = (*gain).clamp(MIN_GAIN, MAX_GAIN);
            for_each_clip_mut(p, clip_ids, |c| c.gain = gain);
        }
        EditCommand::SetClipColorNodes {
            clip_id,
            nodes,
            expected,
        } => {
            ensure_kind(p, &[*clip_id], TrackKind::Video)?;
            ensure_clips_unlocked(p, &[*clip_id])?;
            crate::color::validate_chain(nodes).map_err(invalid)?;
            if let Some(expected) = expected {
                if p.find_clip(*clip_id)
                    .is_some_and(|(_, clip)| &clip.color_nodes != expected)
                {
                    return Err(invalid(
                        "the color nodes changed; read the clip again before editing",
                    ));
                }
            }
            for_each_clip_mut(p, &[*clip_id], |clip| clip.color_nodes.clone_from(nodes));
        }
        EditCommand::SetClipsEffect { clip_ids, effect } => {
            let kind = effect.kind();
            ensure_kind(p, clip_ids, effect_track(kind))?;
            ensure_clips_unlocked(p, clip_ids)?;
            if kind == EffectKind::Color && colour_is_keyed(p, clip_ids) {
                return Err(invalid(
                    "that clip's colour is set by its keyframes, so it has no one colour to set; \
                     set the colour on a keyframe, or remove the colour effect to stop it changing",
                ));
            }
            let effect = effect.clone().clamped();
            if !effect.is_valid() {
                // Numbers are clamped, so what is left to refuse is the two things
                // that are not numbers, and each is told what it should have been.
                return Err(invalid(match effect {
                    Effect::Text { .. } => {
                        "text is up to 500 characters, with no control characters but a line break, and a font is the plain name of an installed family"
                    }
                    Effect::Mask { .. } => {
                        "a drawn mask has 3 to 16 points, and a rectangle or an ellipse has none"
                    }
                    _ => {
                        "a lookup table is an absolute path to a .cube or .3dl file, without quotes, colons or commas in it"
                    }
                }));
            }
            for_each_clip_mut(p, clip_ids, |c| {
                c.effects.retain(|e| e.kind() != kind);
                // One that changes nothing is not kept: a clip with a blur of zero
                // and a clip with no blur are the same picture and should be the
                // same document.
                if !effect.is_neutral() {
                    c.effects.push(effect.clone());
                    c.effects.sort_by_key(Effect::kind);
                }
            });
        }
        EditCommand::RemoveClipsEffect { clip_ids, kind } => {
            for id in clip_ids {
                if p.find_clip(*id).is_none() {
                    return Err(not_found("clip", id));
                }
            }
            ensure_clips_unlocked(p, clip_ids)?;
            for_each_clip_mut(p, clip_ids, |c| {
                c.effects.retain(|e| e.kind() != *kind);
                // A colour that lives on the keyframes is taken off there: the clip
                // goes back to having no grade at all, and keeps its keyframes.
                if *kind == EffectKind::Color {
                    for key in &mut c.keyframes {
                        key.color = None;
                    }
                }
            });
        }
        EditCommand::UnlinkClips { clip_ids } => {
            let ids = expand_groups(p, clip_ids)?;
            for_each_clip_mut(p, &ids, |c| c.link = None);
        }
    }
    Ok(report)
}

/// Whether any of these clips has its colour on its keyframes.
fn colour_is_keyed(p: &Project, ids: &[ClipId]) -> bool {
    ids.iter().any(|id| {
        p.find_clip(*id)
            .is_some_and(|(_, c)| c.keyframes.first().is_some_and(|k| k.color.is_some()))
    })
}

/// Change part of the transform on each listed clip.
///
/// Values are clamped to what a backend can draw rather than rejected: a panel dragging
/// a slider to its end should land on the limit, not fail. Rotation wraps instead, so
/// passing a full turn keeps going and two documents showing the same picture hold the
/// same number.
#[allow(clippy::too_many_arguments)]
fn set_clips_transform(
    p: &mut Project,
    ids: &[ClipId],
    position: Option<Offset>,
    scale: Option<Scale>,
    rotation: Option<Milli>,
    anchor: Option<Offset>,
    opacity: Option<Milli>,
) -> Result<(), EditError> {
    // Not silently ignored: asking to transform a sound is a mistake worth hearing
    // about, and the document forbids the result anyway.
    ensure_kind(p, ids, TrackKind::Video)?;
    ensure_clips_unlocked(p, ids)?;
    // One value for the whole clip has no meaning on a clip whose value changes over
    // it. Refused rather than guessed at: moving every keyframe, or only the first, or
    // flattening them, are three different things somebody might have meant.
    if ids.iter().any(|id| {
        p.find_clip(*id)
            .is_some_and(|(_, c)| !c.keyframes.is_empty())
    }) {
        return Err(invalid(
            "that clip has keyframes, so it has no one transform to set; set a keyframe \
             at a frame instead, or remove its keyframes first",
        ));
    }
    let patch = TransformPatch {
        position,
        scale,
        rotation,
        anchor,
        opacity,
    };
    for_each_clip_mut(p, ids, |c| c.transform = patch.onto(c.transform));
    Ok(())
}

/// The parts of a transform a command names, each brought inside what the document
/// allows.
struct TransformPatch {
    position: Option<Offset>,
    scale: Option<Scale>,
    rotation: Option<Milli>,
    anchor: Option<Offset>,
    opacity: Option<Milli>,
}

impl TransformPatch {
    /// `t` with the named parts replaced. Clamped rather than refused, so a control
    /// dragged to its end lands on the limit.
    fn onto(&self, mut t: Transform) -> Transform {
        if let Some(position) = self.position {
            t.position = clamp_offset(position);
        }
        if let Some(scale) = self.scale {
            t.scale = clamp_scale(scale);
        }
        if let Some(rotation) = self.rotation {
            // A whole turn is kept as one: at rest it looks like none, but between
            // two keyframes it is the difference between spinning and standing still.
            t.rotation = if rotation.abs() > MAX_ROTATION {
                rotation % MAX_ROTATION
            } else {
                rotation
            };
        }
        if let Some(anchor) = self.anchor {
            t.anchor = clamp_offset(anchor);
        }
        if let Some(opacity) = self.opacity {
            t.opacity = opacity.clamp(0, MILLI);
        }
        t
    }
}

/// Every listed clip exists and sits on a track of this kind.
fn ensure_kind(p: &Project, ids: &[ClipId], kind: TrackKind) -> Result<(), EditError> {
    for id in ids {
        let (track, _) = p.find_clip(*id).ok_or_else(|| not_found("clip", id))?;
        if track.kind != kind {
            return Err(EditError::WrongTrackKind);
        }
    }
    Ok(())
}

/// Which kind of track an effect belongs on.
fn effect_track(kind: EffectKind) -> TrackKind {
    if kind.is_audio() {
        TrackKind::Audio
    } else {
        TrackKind::Video
    }
}

/// Retime clips, keeping the media each was showing and changing its length to fit.
///
/// A group is retimed together and to one length, the shortest any member allows, so
/// a picture and its sound stay the same length as the document requires of a link.
fn set_clips_speed(p: &mut Project, clip_ids: &[ClipId], speed: Milli) -> Result<(), EditError> {
    let speed = speed.clamp(MIN_SPEED, MAX_SPEED);
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    let mut done = HashSet::new();
    for id in &ids {
        if done.contains(id) {
            continue;
        }
        let group = p.link_group(*id);
        let members: HashSet<_> = group.iter().copied().collect();
        let mut duration = Frame::MAX;
        let mut retime = true;
        for member in &group {
            let (track, clip) = p.find_clip(*member).expect("group members exist");
            // A still has no rate of its own to change. It is left as it is, speed and
            // all, so that nothing downstream is told a still plays at twice the speed.
            let still = p
                .media(clip.source.media_id())
                .is_some_and(|m| m.frames_at(crate::time::Rational::new(1, 1)).is_none());
            if still {
                retime = false;
                break;
            }
            let wanted = timeline_frames(clip.source_duration(), speed);
            if wanted < 1 {
                // Lifting this to one frame would have the clip read more media than
                // it had, past the end of the file if it was already at the end.
                return Err(invalid(
                    "the clip is too short to play that fast: it would be less than one frame long",
                ));
            }
            let room = track
                .clips
                .iter()
                .filter(|c| !members.contains(&c.id) && c.start >= clip.end())
                .map(|c| c.start - clip.start)
                .min()
                .unwrap_or(Frame::MAX);
            duration = duration.min(wanted).min(room);
        }
        if retime {
            for_each_clip_mut(p, &group, |c| {
                let (was, now) = (c.duration, duration.max(1));
                // The move plays faster or slower with the picture it is on, so each
                // keyframe keeps its place as a share of the clip.
                for key in &mut c.keyframes {
                    key.at = if was > 1 {
                        key.at * (now - 1) / (was - 1)
                    } else {
                        0
                    };
                }
                c.speed = speed;
                c.duration = now;
            });
        }
        done.extend(group);
    }
    Ok(())
}

fn clamp_offset(offset: Offset) -> Offset {
    Offset {
        x: offset.x.clamp(-MAX_OFFSET, MAX_OFFSET),
        y: offset.y.clamp(-MAX_OFFSET, MAX_OFFSET),
    }
}

/// Scale stays positive: zero draws nothing and a negative would be a flip, which is its
/// own effect when it arrives.
fn clamp_scale(scale: Scale) -> Scale {
    Scale {
        x: scale.x.clamp(1, MAX_SCALE),
        y: scale.y.clamp(1, MAX_SCALE),
    }
}

fn checked_name(name: &str) -> Result<String, EditError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
        return Err(invalid("name must be 1 to 256 characters"));
    }
    Ok(name.to_string())
}

fn add_track(p: &mut Project, sequence_id: SequenceId, kind: TrackKind) -> TrackId {
    let sequence = p.sequence(sequence_id).expect("checked by the caller");
    let count = sequence.tracks.iter().filter(|t| t.kind == kind).count();
    let prefix = match kind {
        TrackKind::Video => "V",
        TrackKind::Audio => "A",
    };
    let track = Track::new(kind, format!("{prefix}{}", count + 1));
    let id = track.id;
    // Keep video tracks before audio tracks; within a kind, new tracks go last (on top
    // for video, at the bottom for audio).
    let index = match kind {
        TrackKind::Video => sequence
            .tracks
            .iter()
            .rposition(|t| t.kind == TrackKind::Video)
            .map_or(0, |i| i + 1),
        TrackKind::Audio => sequence.tracks.len(),
    };
    p.sequence_mut(sequence_id)
        .expect("checked by the caller")
        .tracks
        .insert(index, track);
    id
}

fn ensure_unlocked(p: &Project, track_id: TrackId) -> Result<&Track, EditError> {
    let track = p
        .track(track_id)
        .ok_or_else(|| not_found("track", track_id))?;
    if track.locked {
        return Err(EditError::TrackLocked { track: track_id });
    }
    Ok(track)
}

fn ensure_clips_unlocked(p: &Project, ids: &[ClipId]) -> Result<(), EditError> {
    for id in ids {
        let (track, _) = p.find_clip(*id).ok_or_else(|| not_found("clip", id))?;
        if track.locked {
            return Err(EditError::TrackLocked { track: track.id });
        }
    }
    Ok(())
}

/// The listed clips plus every clip linked to them, without duplicates, in input order.
fn expand_groups(p: &Project, ids: &[ClipId]) -> Result<Vec<ClipId>, EditError> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        if p.find_clip(*id).is_none() {
            return Err(not_found("clip", id));
        }
        for member in p.link_group(*id) {
            if seen.insert(member) {
                out.push(member);
            }
        }
    }
    Ok(out)
}

fn for_each_clip_mut(p: &mut Project, ids: &[ClipId], mut f: impl FnMut(&mut Clip)) {
    let wanted: HashSet<_> = ids.iter().copied().collect();
    for track in p.tracks_mut() {
        for clip in &mut track.clips {
            if wanted.contains(&clip.id) {
                f(clip);
            }
        }
    }
}

fn remove_clip(p: &mut Project, id: ClipId) -> Option<(TrackId, Clip)> {
    for track in p.tracks_mut() {
        if let Some(index) = track.clips.iter().position(|c| c.id == id) {
            return Some((track.id, track.clips.remove(index)));
        }
    }
    None
}

fn insert_sorted(track: &mut Track, clip: Clip) {
    let index = track.clips.partition_point(|c| c.start < clip.start);
    track.clips.insert(index, clip);
}

/// Make room for `[start, end)` on each of `tracks` by trimming, splitting or removing
/// clips, the way an NLE overwrite edit does.
///
/// Link groups are overwritten whole. When this call clears the track of every member of
/// a group, all members take the same cut and keep their link, so dropping a clip over
/// part of a linked pair leaves both halves linked, as in Premiere and Resolve. A group
/// with a member on a track this call does not clear (a locked track, or simply a track
/// the edit never touches) cannot stay in step, since every member must share `start`,
/// `duration` and source range, so there the clips it touches lose their link instead.
fn clear_range(
    p: &mut Project,
    tracks: &[TrackId],
    start: Frame,
    end: Frame,
) -> Result<(), EditError> {
    for track_id in tracks {
        ensure_unlocked(p, *track_id)?;
    }
    let cleared: HashSet<TrackId> = tracks.iter().copied().collect();
    let survivors = groups_cleared_whole(p, &cleared);

    // Right halves of a split group share one new link, so they stay a group as well.
    let mut split_links: HashMap<LinkId, LinkId> = HashMap::new();
    let mut broken_links = HashSet::new();
    let mut done = HashSet::new();
    for track_id in tracks {
        if !done.insert(*track_id) {
            continue;
        }
        let track = p.track_mut(*track_id).expect("checked above");
        let mut kept = Vec::with_capacity(track.clips.len() + 1);
        for mut clip in std::mem::take(&mut track.clips) {
            if clip.end() <= start || clip.start >= end {
                kept.push(clip);
                continue;
            }
            if let Some(link) = clip.link.filter(|l| !survivors.contains(l)) {
                clip.link = None;
                broken_links.insert(link);
            }
            let covers_start = clip.start < start;
            let covers_end = clip.end() > end;
            match (covers_start, covers_end) {
                (false, false) => {} // fully inside: removed
                // A fade belongs to the edge it was on. An edge that has been cut
                // away takes its fade with it, rather than the fade reappearing on
                // whatever edge the cut left behind.
                (true, false) => {
                    clip.keyframes = clip.keyframes_within(0, start - clip.start);
                    (clip.speed, clip.ramp) = clip.retimed_within(0, start - clip.start);
                    clip.duration = start - clip.start;
                    clip.fade_out = 0;
                    kept.push(clip);
                }
                (false, true) => {
                    let cut = end - clip.start;
                    clip.keyframes = clip.keyframes_within(cut, clip.duration - cut);
                    let retimed = clip.retimed_within(cut, clip.duration - cut);
                    clip.source = clip.source.with_source_start(clip.source_frame_at(cut));
                    (clip.speed, clip.ramp) = retimed;
                    clip.start = end;
                    clip.duration -= cut;
                    clip.fade_in = 0;
                    clip.dissolve_in = false;
                    kept.push(clip);
                }
                (true, true) => {
                    let mut right = clip.clone();
                    right.id = ClipId::new();
                    right.link = clip.link.map(|l| *split_links.entry(l).or_default());
                    let cut = end - clip.start;
                    right.source = clip.source.with_source_start(clip.source_frame_at(cut));
                    right.start = end;
                    right.duration = clip.end() - end;
                    right.keyframes = clip.keyframes_within(cut, right.duration);
                    (right.speed, right.ramp) = clip.retimed_within(cut, right.duration);
                    right.fade_in = 0;
                    right.dissolve_in = false;
                    clip.keyframes = clip.keyframes_within(0, start - clip.start);
                    (clip.speed, clip.ramp) = clip.retimed_within(0, start - clip.start);
                    clip.duration = start - clip.start;
                    clip.fade_out = 0;
                    kept.push(clip);
                    kept.push(right);
                }
            }
        }
        kept.sort_by_key(|c| c.start);
        track.clips = kept;
    }
    dissolve_links(p, &broken_links);
    Ok(())
}

/// Links whose every member sits on a track in `cleared`. Members share `start`,
/// `duration` and source range, so one range cuts them all the same way.
fn groups_cleared_whole(p: &Project, cleared: &HashSet<TrackId>) -> HashSet<LinkId> {
    let mut outside: HashSet<LinkId> = HashSet::new();
    let mut all: HashSet<LinkId> = HashSet::new();
    for (track, clip) in p.all_clips() {
        if let Some(link) = clip.link {
            all.insert(link);
            if !cleared.contains(&track.id) {
                outside.insert(link);
            }
        }
    }
    all.difference(&outside).copied().collect()
}

fn dissolve_links(p: &mut Project, links: &HashSet<LinkId>) {
    if links.is_empty() {
        return;
    }
    for track in p.tracks_mut() {
        for clip in &mut track.clips {
            if clip.link.is_some_and(|l| links.contains(&l)) {
                clip.link = None;
            }
        }
    }
}

/// Drop links left with fewer than two members, for example after deleting one side.
fn normalize_links(p: &mut Project) {
    let mut counts: HashMap<LinkId, usize> = HashMap::new();
    for (_, clip) in p.all_clips() {
        if let Some(link) = clip.link {
            *counts.entry(link).or_default() += 1;
        }
    }
    let lonely: HashSet<_> = counts
        .into_iter()
        .filter(|(_, n)| *n < 2)
        .map(|(l, _)| l)
        .collect();
    dissolve_links(p, &lonely);
}

/// Keep each clip's fades inside the clip.
///
/// Run after every edit rather than in each command that shortens a clip, so that a
/// trim, a split, an overwrite and a retime cannot each forget. The fade in wins when
/// the two no longer both fit: it is the one the eye meets first.
fn normalize_fades(p: &mut Project) {
    for track in p.tracks_mut() {
        // Where clips on this track end, for telling whether a dissolve still has a
        // clip to come from.
        let ends: HashSet<Frame> = track.clips.iter().map(Clip::end).collect();
        for clip in &mut track.clips {
            clip.fade_in = clip.fade_in.clamp(0, clip.duration);
            clip.fade_out = clip.fade_out.clamp(0, clip.duration - clip.fade_in);
            // A dissolve is a fade in from the clip before. With no fade in, or with
            // the clip before moved or deleted, it is a plain fade again, quietly:
            // refusing the move that parted them would be the wrong thing to refuse.
            clip.dissolve_in &= clip.fade_in > 0 && ends.contains(&clip.start);
            normalize_keyframes(clip);
        }
    }
}

/// Keyframes that are inside the clip, in order, one to a frame, with the clip's own
/// transform equal to the first: what the edits above are meant to leave, made sure of
/// in one place so that none of them can leave a document that will not validate.
fn normalize_keyframes(clip: &mut Clip) {
    if clip.keyframes.is_empty() {
        return;
    }
    let length = clip.duration;
    clip.keyframes.retain(|k| (0..length).contains(&k.at));
    clip.keyframes.sort_by_key(|k| k.at);
    // Two that a retime brought to the same frame: the later is where the move had
    // got to, so it is the one kept.
    clip.keyframes.reverse();
    clip.keyframes.dedup_by_key(|k| k.at);
    clip.keyframes.reverse();
    if let Some(first) = clip.keyframes.first() {
        clip.transform = first.transform;
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_media(
    p: &mut Project,
    sequence_id: SequenceId,
    media_id: MediaId,
    start: Frame,
    source_start: Frame,
    duration: Option<Frame>,
    video_track: TrackChoice,
    audio_track: TrackChoice,
) -> Result<(Vec<ClipId>, Vec<TrackId>), EditError> {
    let sequence = p
        .sequence(sequence_id)
        .ok_or_else(|| not_found("sequence", sequence_id))?;
    let rate = sequence.format.frame_rate;
    let media = p
        .media(media_id)
        .ok_or_else(|| not_found("media", media_id))?;
    if start < 0 || source_start < 0 {
        return Err(invalid("start and source start must not be negative"));
    }
    let available = media.frames_at(rate);
    let duration = match (duration, available) {
        (Some(d), _) => d,
        (None, Some(total)) => total - source_start,
        (None, None) => rate.frames_in_seconds(DEFAULT_IMAGE_SECONDS),
    };
    if duration < 1 {
        return Err(invalid("clip must be at least one frame long"));
    }
    if available.is_some_and(|total| source_start + duration > total) {
        return Err(invalid("clip extends past the end of the media"));
    }

    let streams = [
        (media.has_video(), video_track, TrackKind::Video),
        (media.has_audio(), audio_track, TrackKind::Audio),
    ];
    let name = media.name.clone();

    let mut destinations = Vec::new();
    let mut created_tracks = Vec::new();
    for (present, choice, kind) in streams {
        if choice != TrackChoice::Skip && !present {
            return Err(invalid("media has no such stream to place"));
        }
        match choice {
            TrackChoice::Skip => {}
            TrackChoice::Track(track_id) => {
                // A track in another sequence would put the clip somewhere the command
                // did not name, with its frames counted at the wrong rate.
                if p.sequence_of_track(track_id).map(|s| s.id) != Some(sequence_id) {
                    return Err(not_found("track", track_id));
                }
                if ensure_unlocked(p, track_id)?.kind != kind {
                    return Err(EditError::WrongTrackKind);
                }
                destinations.push(track_id);
            }
            TrackChoice::New => {
                // Video is resolved first, so a pair of new tracks reports V before A.
                let track_id = add_track(p, sequence_id, kind);
                created_tracks.push(track_id);
                destinations.push(track_id);
            }
        }
    }
    if destinations.is_empty() {
        return Err(invalid("no stream of this media is being placed"));
    }

    let link = (destinations.len() > 1).then(LinkId::new);
    let mut created = Vec::new();
    // One call for every target track, so a linked clip underneath is overwritten whole.
    clear_range(p, &destinations, start, start + duration)?;
    for track_id in destinations {
        let clip = Clip::placed(
            name.clone(),
            start,
            duration,
            link,
            ClipSource::Media {
                media_id,
                source_start,
            },
        );
        created.push(clip.id);
        insert_sorted(p.track_mut(track_id).expect("checked"), clip);
    }
    Ok((created, created_tracks))
}

fn move_clip(
    p: &mut Project,
    clip_id: ClipId,
    start: Frame,
    target_track: Option<TrackId>,
) -> Result<(), EditError> {
    let (origin_track, clip) = p
        .find_clip(clip_id)
        .ok_or_else(|| not_found("clip", clip_id))?;
    let origin_kind = origin_track.kind;
    let delta = start - clip.start;
    let group = p.link_group(clip_id);
    ensure_clips_unlocked(p, &group)?;
    if let Some(track_id) = target_track {
        let track = ensure_unlocked(p, track_id)?;
        if track.kind != origin_kind {
            return Err(EditError::WrongTrackKind);
        }
    }

    let mut moving = Vec::new();
    for id in &group {
        let (track_id, mut member) = remove_clip(p, *id).expect("group members exist");
        member.start += delta;
        if member.start < 0 {
            return Err(invalid("clip cannot move before the start of the timeline"));
        }
        let destination = if *id == clip_id {
            target_track.unwrap_or(track_id)
        } else {
            track_id
        };
        moving.push((destination, member));
    }
    // Group members share start and duration, so one range covers all of them.
    let Some((_, first)) = moving.first() else {
        return Ok(());
    };
    let (range_start, range_end) = (first.start, first.end());
    let destinations: Vec<_> = moving.iter().map(|(track_id, _)| *track_id).collect();
    clear_range(p, &destinations, range_start, range_end)?;
    for (track_id, member) in moving {
        insert_sorted(p.track_mut(track_id).expect("checked"), member);
    }
    Ok(())
}

fn trim_clip(
    p: &mut Project,
    clip_id: ClipId,
    edge: ClipEdge,
    frame: Frame,
) -> Result<(), EditError> {
    if p.find_clip(clip_id).is_none() {
        return Err(not_found("clip", clip_id));
    }
    let group = p.link_group(clip_id);
    ensure_clips_unlocked(p, &group)?;
    // The clip's own sequence sets the rate its frame counts are measured in.
    let rate = p
        .sequence_of_clip(clip_id)
        .ok_or_else(|| not_found("clip", clip_id))?
        .format
        .frame_rate;
    let members: HashSet<_> = group.iter().copied().collect();

    // Bounds are the intersection across the group so linked clips stay identical.
    let mut lower = Frame::MIN;
    let mut upper = Frame::MAX;
    for id in &group {
        let (track, clip) = p.find_clip(*id).expect("group members exist");
        let media = p
            .media(clip.source.media_id())
            .ok_or_else(|| not_found("media", clip.source.media_id()))?;
        let others = track.clips.iter().filter(|c| !members.contains(&c.id));
        match edge {
            ClipEdge::Start => {
                let neighbour_end = others
                    .filter(|c| c.end() <= clip.start)
                    .map(Clip::end)
                    .max()
                    .unwrap_or(0);
                // How far left the head can go before the media runs out, which at
                // another speed is not the same count of frames as the media has.
                let media_start =
                    clip.start - timeline_frames(clip.source.source_start(), clip.speed);
                lower = lower.max(neighbour_end).max(media_start).max(0);
                upper = upper.min(clip.end() - 1);
            }
            ClipEdge::End => {
                let neighbour_start = others
                    .filter(|c| c.start >= clip.end())
                    .map(|c| c.start)
                    .min()
                    .unwrap_or(Frame::MAX);
                let media_end = media.frames_at(rate).map_or(Frame::MAX, |total| {
                    clip.start + timeline_frames(total - clip.source.source_start(), clip.speed)
                });
                lower = lower.max(clip.start + 1);
                upper = upper.min(neighbour_start).min(media_end);
            }
        }
    }
    if lower > upper {
        return Ok(()); // no room to move this edge
    }
    let target = frame.clamp(lower, upper);
    let ids: Vec<_> = group.clone();
    for_each_clip_mut(p, &ids, |clip| match edge {
        ClipEdge::Start => {
            let delta = target - clip.start;
            // Read before the clip moves: where in the media the new first frame is.
            let source = clip.source_frame_at(delta).max(0);
            // A keyframe stays at the frame of the timeline it was set at. Trimmed
            // in, the clip opens on whatever it was doing there; trimmed out, it
            // holds its first keyframe for longer before it.
            // And a ramp is cut down to the piece of it that is left.
            let retimed = if delta > 0 {
                clip.retimed_within(delta, clip.duration - delta)
            } else {
                (clip.speed, clip.ramp)
            };
            if delta > 0 {
                clip.keyframes = clip.keyframes_within(delta, clip.duration - delta);
            } else {
                for key in &mut clip.keyframes {
                    key.at -= delta;
                }
            }
            clip.start = target;
            clip.duration -= delta;
            clip.source = clip.source.with_source_start(source);
            (clip.speed, clip.ramp) = retimed;
        }
        ClipEdge::End => {
            let length = target - clip.start;
            if length < clip.duration {
                clip.keyframes = clip.keyframes_within(0, length);
                (clip.speed, clip.ramp) = clip.retimed_within(0, length);
            }
            clip.duration = length;
        }
    });
    // Trimming never reorders clips, so tracks stay sorted.
    Ok(())
}

fn split_clips(p: &mut Project, clip_ids: &[ClipId], at: Frame) -> Result<Vec<ClipId>, EditError> {
    let ids = expand_groups(p, clip_ids)?;
    let spanning: Vec<_> = ids
        .into_iter()
        .filter(|id| {
            p.find_clip(*id)
                .is_some_and(|(_, c)| c.start < at && at < c.end())
        })
        .collect();
    ensure_clips_unlocked(p, &spanning)?;

    // Right halves of a linked pair get a fresh shared link.
    let mut new_links: HashMap<LinkId, LinkId> = HashMap::new();
    let mut created = Vec::new();
    for id in spanning {
        let (track_id, mut left) = remove_clip(p, id).expect("exists");
        let mut right = left.clone();
        right.id = ClipId::new();
        right.link = left.link.map(|l| *new_links.entry(l).or_default());
        let cut = at - left.start;
        right.start = at;
        right.duration = left.duration - cut;
        // A cut through a move leaves both halves moving as the whole did.
        right.keyframes = left.keyframes_within(cut, right.duration);
        (right.speed, right.ramp) = left.retimed_within(cut, right.duration);
        left.keyframes = left.keyframes_within(0, cut);
        // Read while the clip is still whole: what it is doing at the cut depends on
        // its ramp, which the next line cuts down.
        right.source = left.source.with_source_start(left.source_frame_at(cut));
        (left.speed, left.ramp) = left.retimed_within(0, cut);
        // Each half keeps the fade on the edge it kept; the cut itself is a cut.
        right.fade_in = 0;
        right.dissolve_in = false;
        left.fade_out = 0;
        left.duration = cut;
        created.push(right.id);
        let track = p.track_mut(track_id).expect("exists");
        insert_sorted(track, left);
        insert_sorted(track, right);
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Transform;
    use crate::testing::{media_with_av, project_with, still_image};

    struct Fixture {
        project: Project,
        media: MediaId,
        sequence: SequenceId,
        v1: TrackId,
        a1: TrackId,
    }

    fn fixture(seconds: i64) -> Fixture {
        let project = project_with(vec![media_with_av(seconds)]);
        Fixture {
            media: project.media[0].id,
            sequence: project.first_sequence().id,
            v1: project.first_sequence().tracks[0].id,
            a1: project.first_sequence().tracks[1].id,
            project,
        }
    }

    fn run(p: &mut Project, cmd: EditCommand) -> EditReport {
        let (next, report) = apply(p, &cmd).unwrap_or_else(|e| panic!("{cmd:?} failed: {e}"));
        *p = next;
        report
    }

    fn insert(f: &mut Fixture, start: Frame, source_start: Frame, duration: Frame) -> Vec<ClipId> {
        run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start,
                source_start,
                duration: Some(duration),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Track(f.a1),
            },
        )
        .created_clips
    }

    fn spans(p: &Project, track: TrackId) -> Vec<(Frame, Frame, Frame)> {
        p.track(track)
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.duration, c.source.source_start()))
            .collect()
    }

    /// Link of the clip that begins on `start`, which identifies a half after a split.
    fn link_at(p: &Project, track: TrackId, start: Frame) -> Option<LinkId> {
        p.track(track)
            .unwrap()
            .clips
            .iter()
            .find(|c| c.start == start)
            .expect("clip at start")
            .link
    }

    /// Only the field named changes; the rest of the transform is left where it was.
    fn set(f: &mut Fixture, id: ClipId, command: EditCommand) -> Transform {
        run(&mut f.project, command);
        f.project.find_clip(id).expect("clip").1.transform
    }

    fn transform_of(f: &Fixture, id: ClipId) -> Transform {
        f.project.find_clip(id).expect("clip").1.transform
    }

    fn only_opacity(clip_ids: Vec<ClipId>, opacity: Milli) -> EditCommand {
        EditCommand::SetClipsTransform {
            clip_ids,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(opacity),
        }
    }

    #[test]
    fn a_new_clip_starts_untransformed() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 24);
        for id in ids {
            assert!(transform_of(&f, id).is_identity());
        }
    }

    #[test]
    fn sets_one_field_and_leaves_the_others() {
        let mut f = fixture(10);
        let video = insert(&mut f, 0, 0, 24)[0];
        let scaled = set(
            &mut f,
            video,
            EditCommand::SetClipsTransform {
                clip_ids: vec![video],
                position: None,
                scale: Some(Scale { x: 500, y: 500 }),
                rotation: None,
                anchor: None,
                opacity: None,
            },
        );
        assert_eq!(scaled.scale, Scale { x: 500, y: 500 });
        assert_eq!(scaled.opacity, MILLI, "opacity untouched");
        assert_eq!(scaled.position, Offset { x: 0, y: 0 });

        let faded = set(&mut f, video, only_opacity(vec![video], 250));
        assert_eq!(faded.opacity, 250);
        assert_eq!(faded.scale, Scale { x: 500, y: 500 }, "scale survives");
    }

    #[test]
    fn clamps_a_scale_past_the_limit_instead_of_failing() {
        // A panel dragging a slider to its end should land on the limit.
        let mut f = fixture(10);
        let video = insert(&mut f, 0, 0, 24)[0];
        let t = set(
            &mut f,
            video,
            EditCommand::SetClipsTransform {
                clip_ids: vec![video],
                position: Some(Offset {
                    x: MAX_OFFSET * 2,
                    y: 0,
                }),
                scale: Some(Scale {
                    x: MAX_SCALE + 1,
                    y: 0,
                }),
                rotation: None,
                anchor: None,
                opacity: Some(MILLI * 9),
            },
        );
        assert_eq!(t.scale, Scale { x: MAX_SCALE, y: 1 });
        assert_eq!(t.position.x, MAX_OFFSET);
        assert_eq!(t.opacity, MILLI);
        f.project.validate().unwrap();
    }

    #[test]
    fn rotation_comes_back_round_rather_than_stopping() {
        let mut f = fixture(10);
        let video = insert(&mut f, 0, 0, 24)[0];
        let t = set(
            &mut f,
            video,
            EditCommand::SetClipsTransform {
                clip_ids: vec![video],
                position: None,
                scale: None,
                rotation: Some(450 * MILLI),
                anchor: None,
                opacity: None,
            },
        );
        assert_eq!(t.rotation, 90 * MILLI);
    }

    #[test]
    fn a_transform_does_not_reach_the_linked_audio() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 24);
        let (video, audio) = (ids[0], ids[1]);
        set(&mut f, video, only_opacity(vec![video], 500));
        assert_eq!(transform_of(&f, video).opacity, 500);
        assert!(
            transform_of(&f, audio).is_identity(),
            "the sound has no picture to move"
        );
    }

    #[test]
    fn rejects_transforming_a_sound() {
        let mut f = fixture(10);
        let audio = insert(&mut f, 0, 0, 24)[1];
        assert_eq!(
            apply(&f.project, &only_opacity(vec![audio], 500)),
            Err(EditError::WrongTrackKind)
        );
    }

    #[test]
    fn rejects_a_transform_on_a_locked_track() {
        let mut f = fixture(10);
        let video = insert(&mut f, 0, 0, 24)[0];
        lock(&mut f.project, f.v1);
        assert!(matches!(
            apply(&f.project, &only_opacity(vec![video], 500)),
            Err(EditError::TrackLocked { .. })
        ));
    }

    #[test]
    fn transforms_several_clips_at_once() {
        let mut f = fixture(10);
        let first = insert(&mut f, 0, 0, 24)[0];
        let second = insert(&mut f, 48, 0, 24)[0];
        run(&mut f.project, only_opacity(vec![first, second], 600));
        assert_eq!(transform_of(&f, first).opacity, 600);
        assert_eq!(transform_of(&f, second).opacity, 600);
    }

    #[test]
    fn both_halves_of_a_split_keep_the_transform() {
        let mut f = fixture(10);
        let video = insert(&mut f, 0, 0, 48)[0];
        run(&mut f.project, only_opacity(vec![video], 400));
        run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![video],
                at: 24,
            },
        );
        let faded = f
            .project
            .track(f.v1)
            .unwrap()
            .clips
            .iter()
            .filter(|c| c.transform.opacity == 400)
            .count();
        assert_eq!(faded, 2);
    }

    fn lock(p: &mut Project, track_id: TrackId) {
        run(
            p,
            EditCommand::SetTrackState {
                track_id,
                enabled: None,
                locked: Some(true),
            },
        );
    }

    #[test]
    fn insert_creates_linked_video_and_audio() {
        let mut f = fixture(10);
        let created = insert(&mut f, 0, 0, 48);
        assert_eq!(created.len(), 2);
        let (_, v) = f.project.find_clip(created[0]).unwrap();
        let (_, a) = f.project.find_clip(created[1]).unwrap();
        assert!(v.link.is_some());
        assert_eq!(v.link, a.link);
    }

    #[test]
    fn insert_onto_a_new_track_places_both_halves_and_reports_the_track() {
        let mut f = fixture(10);
        // The only audio track is locked, so the UI has no track to name for the sound.
        lock(&mut f.project, f.a1);
        let report = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: Some(48),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::New,
            },
        );
        let a2 = *report.created_tracks.first().expect("made an audio track");
        assert_eq!(report.created_tracks, vec![a2]);
        assert_eq!(f.project.track(a2).unwrap().name, "A2");
        assert_eq!(report.created_clips.len(), 2);
        assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
        assert_eq!(spans(&f.project, a2), vec![(0, 48, 0)]);
        assert!(spans(&f.project, f.a1).is_empty());
        // Both halves landed, so they are still a linked pair.
        let link = link_at(&f.project, f.v1, 0);
        assert!(link.is_some());
        assert_eq!(link, link_at(&f.project, a2, 0));
    }

    #[test]
    fn insert_onto_two_new_tracks_keeps_video_above_audio() {
        let mut f = fixture(10);
        let report = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: Some(24),
                video_track: TrackChoice::New,
                audio_track: TrackChoice::New,
            },
        );
        let names: Vec<_> = report
            .created_tracks
            .iter()
            .map(|id| f.project.track(*id).unwrap().name.clone())
            .collect();
        assert_eq!(names, vec!["V2", "A2"]);
        let order: Vec<_> = f
            .project
            .sequence(f.sequence)
            .unwrap()
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        assert_eq!(order, vec!["V1", "V2", "A1", "A2"]);
    }

    #[test]
    fn insert_leaves_out_the_stream_it_is_told_to_skip() {
        let mut f = fixture(10);
        let report = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: Some(48),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        );
        assert_eq!(report.created_clips.len(), 1);
        assert!(report.created_tracks.is_empty());
        assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
        assert!(spans(&f.project, f.a1).is_empty());
        // Nothing to link a lone picture to.
        assert_eq!(link_at(&f.project, f.v1, 0), None);
    }

    #[test]
    fn insert_rejects_a_stream_the_media_does_not_have() {
        let p = project_with(vec![still_image()]);
        let sequence_id = p.first_sequence().id;
        let a1 = p.first_sequence().tracks[1].id;
        let v1 = p.first_sequence().tracks[0].id;
        let media_id = p.media[0].id;
        let err = apply(
            &p,
            &EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start: 0,
                source_start: 0,
                duration: Some(24),
                video_track: TrackChoice::Track(v1),
                audio_track: TrackChoice::Track(a1),
            },
        )
        .unwrap_err();
        assert!(matches!(err, EditError::InvalidArgument { .. }), "{err}");
    }

    #[test]
    fn insert_rejects_skipping_every_stream() {
        let f = fixture(10);
        let err = apply(
            &f.project,
            &EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: Some(24),
                video_track: TrackChoice::Skip,
                audio_track: TrackChoice::Skip,
            },
        )
        .unwrap_err();
        assert!(matches!(err, EditError::InvalidArgument { .. }), "{err}");
    }

    #[test]
    fn insert_defaults_to_rest_of_media() {
        let mut f = fixture(10);
        let created = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 24,
                duration: None,
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        )
        .created_clips;
        assert_eq!(
            f.project.find_clip(created[0]).unwrap().1.duration,
            240 - 24
        );
    }

    #[test]
    fn insert_overwrites_middle_of_existing_clip() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 100);
        insert(&mut f, 40, 0, 20);
        // Left remainder, new clip, right remainder with source advanced by 60 frames.
        assert_eq!(
            spans(&f.project, f.v1),
            vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
        );
        assert_eq!(
            spans(&f.project, f.a1),
            vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
        );
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_the_middle_of_a_linked_pair_keeps_both_halves_linked() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 100);
        insert(&mut f, 40, 0, 20);
        // Both sides of the pair were split the same way, so each pair of halves is a
        // link group of its own: video and audio stay together on both sides of the drop.
        let left = link_at(&f.project, f.v1, 0);
        let right = link_at(&f.project, f.v1, 60);
        assert!(left.is_some() && right.is_some());
        assert_eq!(left, link_at(&f.project, f.a1, 0));
        assert_eq!(right, link_at(&f.project, f.a1, 60));
        assert_ne!(left, right);
        // The halves are not linked to the clip that was dropped on them either.
        assert_ne!(left, link_at(&f.project, f.v1, 40));
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_the_end_of_a_linked_pair_keeps_the_link() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 100);
        insert(&mut f, 80, 0, 40);
        assert_eq!(spans(&f.project, f.v1), vec![(0, 80, 0), (80, 40, 0)]);
        assert_eq!(spans(&f.project, f.a1), vec![(0, 80, 0), (80, 40, 0)]);
        let trimmed = link_at(&f.project, f.v1, 0);
        assert!(trimmed.is_some());
        assert_eq!(trimmed, link_at(&f.project, f.a1, 0));
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_only_the_video_of_a_pair_unlinks_it() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 100);
        // Video only, so the audio under the drop keeps its timing and the pair cannot
        // stay in step. The link is the thing that gives way.
        run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 40,
                source_start: 0,
                duration: Some(20),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        );
        assert_eq!(
            spans(&f.project, f.v1),
            vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
        );
        assert_eq!(spans(&f.project, f.a1), vec![(0, 100, 0)]);
        assert_eq!(link_at(&f.project, f.v1, 0), None);
        assert_eq!(link_at(&f.project, f.a1, 0), None);
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_a_pair_whose_audio_is_locked_unlinks_it() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 100);
        lock(&mut f.project, f.a1);
        // A locked track is never cut, so the pair cannot be overwritten whole: the video
        // takes the edit and the link dissolves rather than leaving the two out of sync.
        run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 40,
                source_start: 0,
                duration: Some(20),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        );
        assert_eq!(spans(&f.project, f.a1), vec![(0, 100, 0)]);
        assert_eq!(link_at(&f.project, f.v1, 0), None);
        assert_eq!(link_at(&f.project, f.a1, 0), None);
        f.project.validate().unwrap();
    }

    #[test]
    fn add_sequence_appends_an_empty_one() {
        let mut f = fixture(10);
        let format = f.project.first_sequence().format;
        let report = run(
            &mut f.project,
            EditCommand::AddSequence {
                name: "Sequence 2".into(),
                format,
            },
        );
        let id = report.created_sequence.expect("reports the new sequence");
        assert_eq!(f.project.sequences.len(), 2);
        let added = f.project.sequence(id).expect("findable by id");
        assert_eq!(added.name, "Sequence 2");
        assert!(added.clips().next().is_none(), "starts empty");
        assert_eq!(added.tracks.len(), 2, "starts with V1 and A1");
    }

    #[test]
    fn remove_sequence_refuses_the_last_one() {
        let f = fixture(10);
        let id = f.sequence;
        assert!(apply(&f.project, &EditCommand::RemoveSequence { sequence_id: id }).is_err());
    }

    #[test]
    fn remove_sequence_drops_only_the_named_one() {
        let mut f = fixture(10);
        let format = f.project.first_sequence().format;
        let report = run(
            &mut f.project,
            EditCommand::AddSequence {
                name: "Sequence 2".into(),
                format,
            },
        );
        let added = report.created_sequence.expect("reports the new sequence");
        run(
            &mut f.project,
            EditCommand::RemoveSequence {
                sequence_id: f.sequence,
            },
        );
        assert_eq!(f.project.sequences.len(), 1);
        assert_eq!(f.project.first_sequence().id, added);
    }

    #[test]
    fn a_sequence_rate_is_locked_only_by_its_own_clips() {
        // Clips in another sequence are counted against that sequence's rate, so they
        // have no say in whether this one can change.
        let mut f = fixture(10);
        let format = f.project.first_sequence().format;
        let report = run(
            &mut f.project,
            EditCommand::AddSequence {
                name: "Sequence 2".into(),
                format,
            },
        );
        let empty = report.created_sequence.expect("reports the new sequence");

        // Put a clip in the first sequence only.
        run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: Some(24),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        );

        let mut faster = format;
        faster.frame_rate = crate::time::Rational::new(25, 1);
        assert!(
            apply(
                &f.project,
                &EditCommand::SetSequenceFormat {
                    sequence_id: f.sequence,
                    format: faster,
                },
            )
            .is_err(),
            "the sequence holding the clip stays locked"
        );
        assert!(
            apply(
                &f.project,
                &EditCommand::SetSequenceFormat {
                    sequence_id: empty,
                    format: faster,
                },
            )
            .is_ok(),
            "the empty sequence is free to change"
        );
    }

    #[test]
    fn insert_rejects_a_track_from_another_sequence() {
        let mut f = fixture(10);
        let format = f.project.first_sequence().format;
        let report = run(
            &mut f.project,
            EditCommand::AddSequence {
                name: "Sequence 2".into(),
                format,
            },
        );
        let other = report.created_sequence.expect("reports the new sequence");
        // f.v1 belongs to the first sequence, so naming the second is a contradiction.
        let cmd = EditCommand::InsertMedia {
            sequence_id: other,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(24),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        };
        assert!(apply(&f.project, &cmd).is_err());
    }

    #[test]
    fn insert_rejects_range_past_media_end() {
        let f = fixture(2);
        let cmd = EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 10,
            duration: Some(48),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        };
        assert!(matches!(
            apply(&f.project, &cmd),
            Err(EditError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn insert_still_image_defaults_to_five_seconds() {
        let mut p = project_with(vec![still_image()]);
        let sequence_id = p.first_sequence().id;
        let v1 = p.first_sequence().tracks[0].id;
        let media_id = p.media[0].id;
        let created = run(
            &mut p,
            EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start: 0,
                source_start: 0,
                duration: None,
                video_track: TrackChoice::Track(v1),
                audio_track: TrackChoice::Skip,
            },
        )
        .created_clips;
        assert_eq!(p.find_clip(created[0]).unwrap().1.duration, 120);
    }

    #[test]
    fn move_carries_linked_audio() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        run(
            &mut f.project,
            EditCommand::MoveClip {
                clip_id: ids[0],
                start: 100,
                track_id: None,
            },
        );
        assert_eq!(spans(&f.project, f.v1), vec![(100, 48, 0)]);
        assert_eq!(spans(&f.project, f.a1), vec![(100, 48, 0)]);
    }

    #[test]
    fn move_to_another_track_keeps_audio_in_place_and_in_sync() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let v2 = run(
            &mut f.project,
            EditCommand::AddTrack {
                sequence_id: f.sequence,
                kind: TrackKind::Video,
            },
        )
        .created_tracks[0];
        run(
            &mut f.project,
            EditCommand::MoveClip {
                clip_id: ids[0],
                start: 10,
                track_id: Some(v2),
            },
        );
        assert_eq!(spans(&f.project, v2), vec![(10, 48, 0)]);
        assert!(spans(&f.project, f.v1).is_empty());
        assert_eq!(spans(&f.project, f.a1), vec![(10, 48, 0)]);
    }

    #[test]
    fn move_onto_a_pair_overwrites_it_whole_and_keeps_its_link() {
        let mut f = fixture(10);
        let first = insert(&mut f, 0, 0, 48);
        let second = insert(&mut f, 100, 0, 48);
        run(
            &mut f.project,
            EditCommand::MoveClip {
                clip_id: second[0],
                start: 24,
                track_id: None,
            },
        );
        assert_eq!(spans(&f.project, f.v1), vec![(0, 24, 0), (24, 48, 0)]);
        assert_eq!(spans(&f.project, f.a1), vec![(0, 24, 0), (24, 48, 0)]);
        // The move cleared both tracks of the pair underneath, so it was trimmed on both
        // sides at once and stays linked.
        let (_, trimmed) = f.project.find_clip(first[0]).unwrap();
        assert!(trimmed.link.is_some());
        assert_eq!(trimmed.link, f.project.find_clip(first[1]).unwrap().1.link);
        let (_, moved) = f.project.find_clip(second[0]).unwrap();
        assert!(moved.link.is_some());
        assert_ne!(moved.link, trimmed.link);
    }

    #[test]
    fn move_onto_one_side_of_a_pair_unlinks_it() {
        let mut f = fixture(10);
        let pair = insert(&mut f, 0, 0, 48);
        // A video-only clip, so moving it clears V1 alone.
        let lone = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 100,
                source_start: 0,
                duration: Some(48),
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        )
        .created_clips;
        run(
            &mut f.project,
            EditCommand::MoveClip {
                clip_id: lone[0],
                start: 24,
                track_id: None,
            },
        );
        assert_eq!(spans(&f.project, f.v1), vec![(0, 24, 0), (24, 48, 0)]);
        assert_eq!(spans(&f.project, f.a1), vec![(0, 48, 0)]);
        assert_eq!(f.project.find_clip(pair[0]).unwrap().1.link, None);
        assert_eq!(f.project.find_clip(pair[1]).unwrap().1.link, None);
    }

    #[test]
    fn move_to_wrong_kind_is_rejected_without_change() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let before = f.project.clone();
        let cmd = EditCommand::MoveClip {
            clip_id: ids[0],
            start: 0,
            track_id: Some(f.a1),
        };
        assert_eq!(
            apply(&f.project, &cmd).unwrap_err(),
            EditError::WrongTrackKind
        );
        assert_eq!(f.project, before);
    }

    #[test]
    fn move_before_zero_is_rejected() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 10, 0, 48);
        let cmd = EditCommand::MoveClip {
            clip_id: ids[0],
            start: -5,
            track_id: None,
        };
        assert!(apply(&f.project, &cmd).is_err());
    }

    #[test]
    fn trim_start_clamps_to_media_start_and_neighbour() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 20);
        let ids = insert(&mut f, 50, 30, 40);
        // Media allows reaching back 30 frames (to 20), and the neighbour ends at 20.
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::Start,
                frame: 0,
            },
        );
        assert_eq!(spans(&f.project, f.v1)[1], (20, 70, 0));
        assert_eq!(spans(&f.project, f.a1)[1], (20, 70, 0));
    }

    #[test]
    fn trim_end_clamps_to_media_end() {
        let mut f = fixture(2);
        let ids = insert(&mut f, 0, 0, 10);
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 1_000,
            },
        );
        assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
    }

    #[test]
    fn trim_never_shrinks_below_one_frame() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 10, 0, 10);
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 0,
            },
        );
        assert_eq!(spans(&f.project, f.v1), vec![(10, 1, 0)]);
    }

    #[test]
    fn split_keeps_halves_linked_pairwise() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 100);
        let created = run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![ids[0]],
                at: 40,
            },
        )
        .created_clips;
        assert_eq!(created.len(), 2);
        assert_eq!(spans(&f.project, f.v1), vec![(0, 40, 0), (40, 60, 40)]);
        let left_link = f.project.find_clip(ids[0]).unwrap().1.link;
        let right_link = f.project.find_clip(created[0]).unwrap().1.link;
        assert!(left_link.is_some() && right_link.is_some());
        assert_ne!(left_link, right_link);
        f.project.validate().unwrap();
    }

    #[test]
    fn split_outside_clip_changes_nothing() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 10);
        let before = f.project.clone();
        run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: ids.clone(),
                at: 10,
            },
        );
        assert_eq!(f.project, before);
    }

    #[test]
    fn delete_removes_link_group() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 10);
        run(
            &mut f.project,
            EditCommand::DeleteClips {
                clip_ids: vec![ids[1]],
            },
        );
        assert!(f.project.all_clips().next().is_none());
    }

    #[test]
    fn deleting_one_side_after_unlink_leaves_other() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 10);
        run(
            &mut f.project,
            EditCommand::UnlinkClips {
                clip_ids: vec![ids[0]],
            },
        );
        run(
            &mut f.project,
            EditCommand::DeleteClips {
                clip_ids: vec![ids[0]],
            },
        );
        assert_eq!(spans(&f.project, f.a1), vec![(0, 10, 0)]);
    }

    #[test]
    fn locked_track_rejects_edits() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 10);
        lock(&mut f.project, f.a1);
        // Moving the video moves its linked audio, which sits on a locked track.
        let cmd = EditCommand::MoveClip {
            clip_id: ids[0],
            start: 50,
            track_id: None,
        };
        assert_eq!(
            apply(&f.project, &cmd).unwrap_err(),
            EditError::TrackLocked { track: f.a1 }
        );
    }

    #[test]
    fn remove_media_in_use_is_rejected() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 10);
        let cmd = EditCommand::RemoveMedia { media_id: f.media };
        assert!(matches!(
            apply(&f.project, &cmd),
            Err(EditError::MediaInUse { .. })
        ));
    }

    #[test]
    fn import_skips_duplicate_paths() {
        let mut f = fixture(10);
        let mut again = media_with_av(10);
        again.path = f.project.media[0].path.clone();
        let report = run(
            &mut f.project,
            EditCommand::ImportMedia {
                assets: vec![again],
            },
        );
        assert_eq!(f.project.media.len(), 1);
        assert_eq!(report.created_media, vec![f.media]);
    }

    #[test]
    fn frame_rate_is_frozen_once_clips_exist() {
        let mut f = fixture(10);
        insert(&mut f, 0, 0, 10);
        let mut format = f.project.first_sequence().format;
        format.frame_rate = crate::time::Rational::new(25, 1);
        assert!(apply(
            &f.project,
            &EditCommand::SetSequenceFormat {
                sequence_id: f.sequence,
                format,
            }
        )
        .is_err());
        format.frame_rate = f.project.first_sequence().format.frame_rate;
        format.width = 3840;
        format.height = 2160;
        run(
            &mut f.project,
            EditCommand::SetSequenceFormat {
                sequence_id: f.sequence,
                format,
            },
        );
    }

    #[test]
    fn add_video_track_stays_above_existing_video_and_before_audio() {
        let mut f = fixture(10);
        run(
            &mut f.project,
            EditCommand::AddTrack {
                sequence_id: f.sequence,
                kind: TrackKind::Video,
            },
        );
        let names: Vec<_> = f
            .project
            .first_sequence()
            .tracks
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(names, vec!["V1", "V2", "A1"]);
    }

    #[test]
    fn commands_round_trip_through_json() {
        let cmd = EditCommand::TrimClip {
            clip_id: ClipId::new(),
            edge: ClipEdge::End,
            frame: 12,
        };
        let json = serde_json::to_string(&cmd).unwrap();
        assert!(json.contains("\"type\":\"TrimClip\""));
        assert!(json.contains("\"clipId\""));
        assert_eq!(serde_json::from_str::<EditCommand>(&json).unwrap(), cmd);
    }

    // ---- speed, fades, level and effects ----

    fn clip_of(p: &Project, id: ClipId) -> &Clip {
        p.find_clip(id).expect("clip").1
    }

    fn retime(f: &mut Fixture, clip_ids: Vec<ClipId>, speed: Milli) {
        run(
            &mut f.project,
            EditCommand::SetClipsSpeed { clip_ids, speed },
        );
        f.project.validate().unwrap();
    }

    fn fade(
        f: &mut Fixture,
        clip_ids: Vec<ClipId>,
        fade_in: Option<Frame>,
        fade_out: Option<Frame>,
    ) {
        run(
            &mut f.project,
            EditCommand::SetClipsFade {
                clip_ids,
                fade_in,
                fade_out,
            },
        );
        f.project.validate().unwrap();
    }

    fn effect(f: &mut Fixture, clip: ClipId, effect: Effect) {
        run(
            &mut f.project,
            EditCommand::SetClipsEffect {
                clip_ids: vec![clip],
                effect,
            },
        );
        f.project.validate().unwrap();
    }

    fn kinds_of(f: &Fixture, id: ClipId) -> Vec<EffectKind> {
        clip_of(&f.project, id)
            .effects
            .iter()
            .map(Effect::kind)
            .collect()
    }

    fn blur(radius: Milli) -> Effect {
        Effect::Blur { radius }
    }

    #[test]
    fn doubling_the_speed_halves_the_duration_and_keeps_the_source_range() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 10, 20, 48);
        retime(&mut f, vec![ids[0]], 2 * MILLI);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.start, clip.duration, clip.speed), (10, 24, 2 * MILLI));
        assert_eq!(clip.source.source_start(), 20);
        assert_eq!(clip.source_end(), 68, "still reads frames 20 to 68");
    }

    #[test]
    fn halving_the_speed_doubles_the_duration_and_keeps_the_source_range() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 20, 48);
        retime(&mut f, vec![ids[0]], MILLI / 2);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.duration, 96);
        assert_eq!(clip.source.source_start(), 20);
        assert_eq!(clip.source_end(), 68);
    }

    #[test]
    fn retiming_again_works_from_the_media_the_clip_shows_not_from_normal_speed() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        retime(&mut f, vec![ids[0]], 2 * MILLI);
        retime(&mut f, vec![ids[0]], 4 * MILLI);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.duration, 12);
        assert_eq!(clip.source_end(), 48);
        retime(&mut f, vec![ids[0]], MILLI);
        assert_eq!(clip_of(&f.project, ids[0]).duration, 48);
    }

    #[test]
    fn a_clip_that_would_grow_into_its_neighbour_stops_at_the_neighbour() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let neighbour = insert(&mut f, 60, 100, 24);
        retime(&mut f, vec![ids[0]], MILLI / 2);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.duration, 60, "stopped where the next clip begins");
        assert_eq!(clip.source_end(), 30, "so it shows less of the media");
        assert_eq!(clip_of(&f.project, neighbour[0]).start, 60);
        assert_eq!(clip_of(&f.project, neighbour[0]).duration, 24);
    }

    #[test]
    fn a_linked_pair_is_retimed_together_and_stays_a_valid_link() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        // Naming only the picture still reaches the sound.
        retime(&mut f, vec![ids[0]], 2 * MILLI);
        let (video, audio) = (clip_of(&f.project, ids[0]), clip_of(&f.project, ids[1]));
        assert_eq!((video.speed, audio.speed), (2 * MILLI, 2 * MILLI));
        assert_eq!((video.duration, audio.duration), (24, 24));
        assert!(video.link.is_some() && video.link == audio.link);
    }

    #[test]
    fn a_linked_pair_takes_the_shortest_length_either_side_allows() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        // Only the sound has something close behind it.
        run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 60,
                source_start: 0,
                duration: Some(12),
                video_track: TrackChoice::Skip,
                audio_track: TrackChoice::Track(f.a1),
            },
        );
        retime(&mut f, vec![ids[0]], MILLI / 2);
        assert_eq!(clip_of(&f.project, ids[0]).duration, 60);
        assert_eq!(clip_of(&f.project, ids[1]).duration, 60);
        assert_eq!(
            clip_of(&f.project, ids[0]).link,
            clip_of(&f.project, ids[1]).link
        );
    }

    #[test]
    fn a_speed_outside_the_range_is_clamped() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 240);
        retime(&mut f, vec![ids[0]], 5);
        assert_eq!(clip_of(&f.project, ids[0]).speed, MIN_SPEED);
        retime(&mut f, vec![ids[0]], 1_000_000);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.speed, MAX_SPEED);
        assert_eq!(clip.duration, 15, "240 frames at 16x");
        retime(&mut f, vec![ids[0]], -3);
        assert_eq!(clip_of(&f.project, ids[0]).speed, MIN_SPEED);
    }

    #[test]
    fn a_still_image_keeps_its_length_when_its_speed_changes() {
        let project = project_with(vec![still_image()]);
        let mut f = Fixture {
            media: project.media[0].id,
            sequence: project.first_sequence().id,
            v1: project.first_sequence().tracks[0].id,
            a1: project.first_sequence().tracks[1].id,
            project,
        };
        let ids = run(
            &mut f.project,
            EditCommand::InsertMedia {
                sequence_id: f.sequence,
                media_id: f.media,
                start: 0,
                source_start: 0,
                duration: None,
                video_track: TrackChoice::Track(f.v1),
                audio_track: TrackChoice::Skip,
            },
        )
        .created_clips;
        let before = clip_of(&f.project, ids[0]).duration;
        retime(&mut f, vec![ids[0]], 4 * MILLI);
        assert_eq!(clip_of(&f.project, ids[0]).duration, before);
    }

    #[test]
    fn a_retime_on_a_locked_track_is_refused_and_changes_nothing() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        lock(&mut f.project, f.a1);
        let before = f.project.clone();
        let result = apply(
            &f.project,
            &EditCommand::SetClipsSpeed {
                clip_ids: vec![ids[0]],
                speed: 2 * MILLI,
            },
        );
        assert!(matches!(result, Err(EditError::TrackLocked { .. })));
        assert_eq!(f.project, before);
    }

    #[test]
    fn retiming_a_clip_that_does_not_exist_is_refused() {
        let f = fixture(10);
        let result = apply(
            &f.project,
            &EditCommand::SetClipsSpeed {
                clip_ids: vec![ClipId::new()],
                speed: 2 * MILLI,
            },
        );
        assert!(matches!(result, Err(EditError::NotFound { .. })));
    }

    /// A clip that was 0..24 on the timeline at double speed from media frame 20, so it
    /// reads media frames 20 to 68.
    fn doubled(f: &mut Fixture) -> Vec<ClipId> {
        let ids = insert(f, 0, 20, 48);
        retime(f, vec![ids[0]], 2 * MILLI);
        ids
    }

    #[test]
    fn trimming_the_head_of_a_retimed_clip_advances_the_source_at_its_speed() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        let original = clip_of(&f.project, ids[0]).clone();
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::Start,
                frame: 6,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.start, clip.duration), (6, 18));
        assert_eq!(clip.source.source_start(), original.source_frame_at(6));
        assert_eq!(clip.source.source_start(), 32, "six frames at 2x is twelve");
        assert_eq!(
            clip.source_end(),
            original.source_end(),
            "the tail is untouched"
        );
        f.project.validate().unwrap();
    }

    #[test]
    fn trimming_the_tail_of_a_retimed_clip_shortens_what_it_reads() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 12,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.duration, 12);
        assert_eq!(clip.source_end(), 44);
        f.project.validate().unwrap();
    }

    #[test]
    fn extending_a_retimed_clip_stops_where_its_media_runs_out() {
        // 10 s of media is 240 frames. At 2x from frame 20 there are 220 left, which
        // is 110 frames of timeline, not 220.
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 1_000,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(clip.duration, 110);
        assert_eq!(clip.source_end(), 240);
        f.project.validate().unwrap();
    }

    #[test]
    fn pulling_a_retimed_head_back_stops_where_its_media_begins() {
        // Starting at timeline frame 40 from media frame 20 at 2x, the head can come
        // back 10 frames of timeline before it reaches the first frame of the media.
        let mut f = fixture(10);
        let ids = insert(&mut f, 40, 20, 48);
        retime(&mut f, vec![ids[0]], 2 * MILLI);
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::Start,
                frame: 0,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.start, clip.source.source_start()), (30, 0));
        f.project.validate().unwrap();
    }

    #[test]
    fn splitting_a_retimed_clip_gives_the_right_half_the_source_at_the_cut() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        let original = clip_of(&f.project, ids[0]).clone();
        let created = run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![ids[0]],
                at: 10,
            },
        )
        .created_clips;
        let (left, right) = (clip_of(&f.project, ids[0]), clip_of(&f.project, created[0]));
        assert_eq!((left.start, left.duration), (0, 10));
        assert_eq!((right.start, right.duration), (10, 14));
        assert_eq!(right.source.source_start(), original.source_frame_at(10));
        assert_eq!(right.source.source_start(), 40);
        assert_eq!((left.speed, right.speed), (2 * MILLI, 2 * MILLI));
        assert_eq!(left.source_end(), 40, "the halves meet in the media");
        assert_eq!(right.source_end(), original.source_end());
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_the_middle_of_a_retimed_clip_leaves_halves_that_read_the_right_media() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        let original = clip_of(&f.project, ids[0]).clone();
        insert(&mut f, 8, 0, 4);
        let clips = &f.project.track(f.v1).unwrap().clips;
        assert_eq!(clips.len(), 3);
        let (left, right) = (&clips[0], &clips[2]);
        assert_eq!((left.start, left.duration), (0, 8));
        assert_eq!((right.start, right.duration), (12, 12));
        assert_eq!(right.source.source_start(), original.source_frame_at(12));
        assert_eq!(right.source.source_start(), 44);
        assert_eq!(right.source_end(), original.source_end());
        assert_eq!(
            clips[1].speed, MILLI,
            "what was dropped in plays at normal speed"
        );
        assert_eq!((left.speed, right.speed), (2 * MILLI, 2 * MILLI));
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_the_head_of_a_retimed_clip_advances_its_source() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        let original = clip_of(&f.project, ids[0]).clone();
        insert(&mut f, 0, 0, 5);
        let clip = &f.project.track(f.v1).unwrap().clips[1];
        assert_eq!((clip.start, clip.duration), (5, 19));
        assert_eq!(clip.source.source_start(), original.source_frame_at(5));
        assert_eq!(clip.source_end(), original.source_end());
        f.project.validate().unwrap();
    }

    #[test]
    fn overwriting_the_tail_of_a_retimed_clip_shortens_what_it_reads() {
        let mut f = fixture(10);
        let ids = doubled(&mut f);
        insert(&mut f, 20, 0, 10);
        let clip = &f.project.track(f.v1).unwrap().clips[0];
        assert_eq!(clip.id, ids[0]);
        assert_eq!(clip.duration, 20);
        assert_eq!(clip.source_end(), 60);
        f.project.validate().unwrap();
    }

    #[test]
    fn a_split_of_a_clip_at_a_fractional_speed_starts_the_right_half_where_the_clip_was() {
        // QUESTION: at 1.5x the right half reads from floor(cut * 1.5) and then
        // advances by floor(offset * 1.5), so a frame after the cut can land one source
        // frame earlier than the unsplit clip would have read it. The document stays
        // valid and the halves still meet in the media; this records the current
        // behaviour rather than deciding whether the drift matters.
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        retime(&mut f, vec![ids[0]], 1500);
        let whole = clip_of(&f.project, ids[0]).clone();
        assert_eq!(whole.duration, 32);
        let created = run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![ids[0]],
                at: 5,
            },
        )
        .created_clips;
        let right = clip_of(&f.project, created[0]);
        assert_eq!(right.source.source_start(), whole.source_frame_at(5));
        assert_eq!(right.source.source_start(), 7);
        assert_eq!(right.source_frame_at(1), 8);
        assert_eq!(whole.source_frame_at(6), 9);
        f.project.validate().unwrap();
    }

    #[test]
    fn a_fade_can_be_set_on_either_side_without_disturbing_the_other() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(6), None);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.fade_in, clip.fade_out), (6, 0));
        fade(&mut f, vec![ids[0]], None, Some(9));
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!(
            (clip.fade_in, clip.fade_out),
            (6, 9),
            "None keeps the fade in"
        );
        fade(&mut f, vec![ids[0]], Some(0), None);
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.fade_in, clip.fade_out), (0, 9), "zero is a cut");
    }

    #[test]
    fn a_negative_fade_is_refused_and_changes_nothing() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        for (fade_in, fade_out) in [(Some(-1), None), (None, Some(-5)), (Some(3), Some(-1))] {
            let result = apply(
                &f.project,
                &EditCommand::SetClipsFade {
                    clip_ids: vec![ids[0]],
                    fade_in,
                    fade_out,
                },
            );
            assert!(
                matches!(result, Err(EditError::InvalidArgument { .. })),
                "{fade_in:?} {fade_out:?}"
            );
        }
        assert_eq!(clip_of(&f.project, ids[0]).fade_in, 0);
    }

    #[test]
    fn fades_longer_than_the_clip_are_clamped_with_the_fade_in_winning() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 24);
        fade(&mut f, vec![ids[0]], Some(20), Some(20));
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.fade_in, clip.fade_out), (20, 4));
        fade(&mut f, vec![ids[0]], Some(100), Some(10));
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.fade_in, clip.fade_out), (24, 0));
    }

    #[test]
    fn a_fade_reaches_the_whole_link_group() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[1]], Some(6), Some(8));
        for id in &ids {
            let clip = clip_of(&f.project, *id);
            assert_eq!((clip.fade_in, clip.fade_out), (6, 8));
        }
    }

    #[test]
    fn a_fade_on_a_locked_track_is_refused() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        lock(&mut f.project, f.v1);
        let result = apply(
            &f.project,
            &EditCommand::SetClipsFade {
                clip_ids: vec![ids[0]],
                fade_in: Some(3),
                fade_out: None,
            },
        );
        assert!(matches!(result, Err(EditError::TrackLocked { .. })));
    }

    #[test]
    fn trimming_a_clip_shorter_than_its_fades_clamps_them() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(20), Some(20));
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 30,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.duration, clip.fade_in, clip.fade_out), (30, 20, 10));
        run(
            &mut f.project,
            EditCommand::TrimClip {
                clip_id: ids[0],
                edge: ClipEdge::End,
                frame: 12,
            },
        );
        let clip = clip_of(&f.project, ids[0]);
        assert_eq!((clip.duration, clip.fade_in, clip.fade_out), (12, 12, 0));
        f.project.validate().unwrap();
    }

    #[test]
    fn splitting_gives_the_left_half_the_fade_in_and_the_right_half_the_fade_out() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(6), Some(8));
        let created = run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![ids[0]],
                at: 24,
            },
        )
        .created_clips;
        // created holds the right halves, picture then sound.
        for (left, right) in [(ids[0], created[0]), (ids[1], created[1])] {
            let (left, right) = (clip_of(&f.project, left), clip_of(&f.project, right));
            assert_eq!((left.fade_in, left.fade_out), (6, 0));
            assert_eq!((right.fade_in, right.fade_out), (0, 8));
        }
        f.project.validate().unwrap();
    }

    #[test]
    fn an_overwrite_that_cuts_the_head_takes_the_fade_in_with_it() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(6), Some(8));
        insert(&mut f, 0, 0, 12);
        let remainder = &f.project.track(f.v1).unwrap().clips[1];
        assert_eq!(remainder.start, 12);
        assert_eq!((remainder.fade_in, remainder.fade_out), (0, 8));
        let sound = &f.project.track(f.a1).unwrap().clips[1];
        assert_eq!((sound.fade_in, sound.fade_out), (0, 8));
    }

    #[test]
    fn an_overwrite_that_cuts_the_tail_takes_the_fade_out_with_it() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(6), Some(8));
        insert(&mut f, 40, 0, 20);
        let remainder = &f.project.track(f.v1).unwrap().clips[0];
        assert_eq!(remainder.duration, 40);
        assert_eq!((remainder.fade_in, remainder.fade_out), (6, 0));
    }

    #[test]
    fn an_overwrite_through_the_middle_leaves_each_half_the_fade_on_its_own_edge() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        fade(&mut f, vec![ids[0]], Some(6), Some(8));
        insert(&mut f, 20, 0, 4);
        let clips = &f.project.track(f.v1).unwrap().clips;
        assert_eq!(clips.len(), 3);
        assert_eq!((clips[0].fade_in, clips[0].fade_out), (6, 0));
        assert_eq!((clips[1].fade_in, clips[1].fade_out), (0, 0));
        assert_eq!((clips[2].fade_in, clips[2].fade_out), (0, 8));
        f.project.validate().unwrap();
    }

    #[test]
    fn the_gain_of_a_sound_is_set_and_clamped_at_both_ends() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let set = |f: &mut Fixture, gain: Milli| {
            run(
                &mut f.project,
                EditCommand::SetClipsGain {
                    clip_ids: vec![ids[1]],
                    gain,
                },
            );
            f.project.validate().unwrap();
            clip_of(&f.project, ids[1]).gain
        };
        assert_eq!(set(&mut f, -6000), -6000);
        assert_eq!(set(&mut f, 12_345), 12_345);
        assert_eq!(set(&mut f, -999_999), MIN_GAIN);
        assert_eq!(set(&mut f, 999_999), MAX_GAIN);
        assert_eq!(set(&mut f, 0), 0);
    }

    #[test]
    fn a_picture_has_no_level_to_set() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let result = apply(
            &f.project,
            &EditCommand::SetClipsGain {
                clip_ids: vec![ids[0]],
                gain: -3000,
            },
        );
        assert_eq!(result.unwrap_err(), EditError::WrongTrackKind);
    }

    #[test]
    fn the_level_does_not_reach_the_other_half_of_a_pair() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        run(
            &mut f.project,
            EditCommand::SetClipsGain {
                clip_ids: vec![ids[1]],
                gain: -3000,
            },
        );
        assert_eq!(clip_of(&f.project, ids[0]).gain, 0);
        assert_eq!(clip_of(&f.project, ids[1]).gain, -3000);
        assert_eq!(
            clip_of(&f.project, ids[0]).link,
            clip_of(&f.project, ids[1]).link,
            "and the link is still whole"
        );
        f.project.validate().unwrap();
    }

    #[test]
    fn a_level_on_a_locked_track_is_refused() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        lock(&mut f.project, f.a1);
        let result = apply(
            &f.project,
            &EditCommand::SetClipsGain {
                clip_ids: vec![ids[1]],
                gain: -3000,
            },
        );
        assert!(matches!(result, Err(EditError::TrackLocked { .. })));
    }

    #[test]
    fn setting_an_effect_of_a_kind_the_clip_has_replaces_it() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(2000));
        effect(&mut f, ids[0], blur(5000));
        assert_eq!(clip_of(&f.project, ids[0]).effects, vec![blur(5000)]);
    }

    #[test]
    fn effects_end_up_sorted_by_kind_whatever_order_they_were_set_in() {
        let key = Effect::ChromaKey {
            color: crate::effect::Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        };
        let color = Effect::Color {
            brightness: 100,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        };
        let orders = [
            vec![key.clone(), blur(1000), color.clone(), Effect::Deinterlace],
            vec![Effect::Deinterlace, color.clone(), blur(1000), key.clone()],
            vec![blur(1000), key.clone(), Effect::Deinterlace, color.clone()],
        ];
        for order in orders {
            let mut f = fixture(10);
            let ids = insert(&mut f, 0, 0, 48);
            for e in order {
                effect(&mut f, ids[0], e);
            }
            assert_eq!(
                kinds_of(&f, ids[0]),
                vec![
                    EffectKind::Deinterlace,
                    EffectKind::Color,
                    EffectKind::Blur,
                    EffectKind::ChromaKey
                ]
            );
        }
    }

    #[test]
    fn sound_effects_are_sorted_too() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(
            &mut f,
            ids[1],
            Effect::Loudness {
                target_lufs: -14_000,
            },
        );
        effect(&mut f, ids[1], Effect::Pan { balance: -500 });
        assert_eq!(
            kinds_of(&f, ids[1]),
            vec![EffectKind::Pan, EffectKind::Loudness]
        );
    }

    #[test]
    fn an_effect_does_not_reach_the_other_half_of_a_pair() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(1000));
        assert!(clip_of(&f.project, ids[1]).effects.is_empty());
    }

    #[test]
    fn an_effect_that_changes_nothing_is_not_stored() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(0));
        effect(
            &mut f,
            ids[0],
            Effect::Color {
                brightness: 0,
                contrast: 1000,
                saturation: 1000,
                gamma: 1000,
            },
        );
        effect(&mut f, ids[1], Effect::Pan { balance: 0 });
        assert!(clip_of(&f.project, ids[0]).effects.is_empty());
        assert!(clip_of(&f.project, ids[1]).effects.is_empty());
    }

    #[test]
    fn setting_a_neutral_effect_removes_the_one_of_that_kind() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(4000));
        effect(&mut f, ids[0], Effect::Sharpen { amount: 1000 });
        effect(&mut f, ids[0], blur(0));
        assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Sharpen]);
    }

    #[test]
    fn effect_numbers_are_clamped_not_refused() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(9_000_000));
        effect(
            &mut f,
            ids[0],
            Effect::Color {
                brightness: 9000,
                contrast: -5,
                saturation: 99_000,
                gamma: 0,
            },
        );
        effect(&mut f, ids[0], Effect::Sharpen { amount: -4 });
        effect(
            &mut f,
            ids[0],
            Effect::ChromaKey {
                color: crate::effect::Rgb { r: 1, g: 2, b: 3 },
                similarity: 0,
                blend: 5000,
            },
        );
        let effects = &clip_of(&f.project, ids[0]).effects;
        assert_eq!(
            effects,
            &vec![
                Effect::Color {
                    brightness: MILLI,
                    contrast: 0,
                    saturation: 3 * MILLI,
                    gamma: 100,
                },
                blur(100 * MILLI),
                Effect::ChromaKey {
                    color: crate::effect::Rgb { r: 1, g: 2, b: 3 },
                    similarity: 10,
                    blend: MILLI,
                },
            ],
            "the sharpen clamped to zero is neutral, so it is not kept"
        );
        effect(&mut f, ids[1], Effect::Pan { balance: 9000 });
        effect(&mut f, ids[1], Effect::Loudness { target_lufs: 0 });
        assert_eq!(
            clip_of(&f.project, ids[1]).effects,
            vec![
                Effect::Pan { balance: MILLI },
                Effect::Loudness { target_lufs: -5000 }
            ]
        );
    }

    #[test]
    fn a_picture_effect_on_a_sound_and_a_sound_effect_on_a_picture_are_refused() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        for (clip, effect) in [
            (ids[1], blur(1000)),
            (ids[1], Effect::Deinterlace),
            (ids[0], Effect::Pan { balance: 100 }),
            (
                ids[0],
                Effect::Loudness {
                    target_lufs: -14_000,
                },
            ),
        ] {
            let result = apply(
                &f.project,
                &EditCommand::SetClipsEffect {
                    clip_ids: vec![clip],
                    effect: effect.clone(),
                },
            );
            assert_eq!(result.unwrap_err(), EditError::WrongTrackKind, "{effect:?}");
        }
    }

    #[test]
    fn a_lookup_table_needs_a_safe_absolute_path() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        for bad in [
            "luts/look.cube",
            "/luts/look.png",
            "/luts/it's.cube",
            "/luts/a:b.cube",
            "/luts/a,b.cube",
            "",
        ] {
            let result = apply(
                &f.project,
                &EditCommand::SetClipsEffect {
                    clip_ids: vec![ids[0]],
                    effect: Effect::Lut { path: bad.into() },
                },
            );
            assert!(
                matches!(result, Err(EditError::InvalidArgument { .. })),
                "{bad:?}"
            );
        }
        effect(
            &mut f,
            ids[0],
            Effect::Lut {
                path: "/luts/Film Look.cube".into(),
            },
        );
        assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Lut]);
    }

    #[test]
    fn an_effect_on_a_locked_track_is_refused() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        lock(&mut f.project, f.v1);
        let result = apply(
            &f.project,
            &EditCommand::SetClipsEffect {
                clip_ids: vec![ids[0]],
                effect: blur(1000),
            },
        );
        assert!(matches!(result, Err(EditError::TrackLocked { .. })));
        let result = apply(
            &f.project,
            &EditCommand::RemoveClipsEffect {
                clip_ids: vec![ids[0]],
                kind: EffectKind::Blur,
            },
        );
        assert!(matches!(result, Err(EditError::TrackLocked { .. })));
    }

    #[test]
    fn removing_an_effect_takes_off_that_kind_only() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(1000));
        effect(&mut f, ids[0], Effect::Deinterlace);
        run(
            &mut f.project,
            EditCommand::RemoveClipsEffect {
                clip_ids: vec![ids[0]],
                kind: EffectKind::Blur,
            },
        );
        assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Deinterlace]);
        f.project.validate().unwrap();
    }

    #[test]
    fn removing_a_kind_the_clip_lacks_changes_nothing_and_records_no_history() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        let before = f.project.clone();
        let mut editor = crate::history::Editor::opened(f.project);
        editor
            .apply(&EditCommand::RemoveClipsEffect {
                clip_ids: vec![ids[0]],
                kind: EffectKind::Blur,
            })
            .unwrap();
        assert_eq!(editor.project(), &before);
        let state = editor.history_state();
        assert!(!state.can_undo, "nothing to undo");
        assert!(!state.dirty);
    }

    #[test]
    fn removing_an_effect_from_a_clip_that_does_not_exist_is_refused() {
        let f = fixture(10);
        let result = apply(
            &f.project,
            &EditCommand::RemoveClipsEffect {
                clip_ids: vec![ClipId::new()],
                kind: EffectKind::Blur,
            },
        );
        assert!(matches!(result, Err(EditError::NotFound { .. })));
    }

    #[test]
    fn effects_speed_and_gain_survive_a_split_on_the_halves_that_own_them() {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        effect(&mut f, ids[0], blur(3000));
        retime(&mut f, vec![ids[0]], 2 * MILLI);
        run(
            &mut f.project,
            EditCommand::SetClipsGain {
                clip_ids: vec![ids[1]],
                gain: -2000,
            },
        );
        let created = run(
            &mut f.project,
            EditCommand::SplitClips {
                clip_ids: vec![ids[0]],
                at: 10,
            },
        )
        .created_clips;
        assert_eq!(clip_of(&f.project, created[0]).effects, vec![blur(3000)]);
        assert_eq!(clip_of(&f.project, created[1]).gain, -2000);
        assert_eq!(clip_of(&f.project, created[1]).speed, 2 * MILLI);
        f.project.validate().unwrap();
    }
}

#[cfg(test)]
mod naming {
    use super::*;

    #[test]
    fn variant_is_the_tag_serde_writes() {
        // If these drifted, a caller would name a command the deserializer does not
        // answer to. Checked against serde itself rather than a list written twice.
        let command = EditCommand::RenameProject { name: "x".into() };
        let json = serde_json::to_value(&command).unwrap();
        assert_eq!(json["type"], command.variant());

        let command = EditCommand::UnlinkClips { clip_ids: vec![] };
        let json = serde_json::to_value(&command).unwrap();
        assert_eq!(json["type"], command.variant());
    }
}

#[cfg(test)]
mod keyframe_tests {
    use super::*;
    use crate::testing::sample_edit;

    /// The first video clip of the sample edit, which runs from frame 12 to 60.
    fn video(p: &Project) -> &Clip {
        &p.first_sequence().tracks[0].clips[0]
    }

    fn key(p: &Project, frame: Frame, x: Option<Milli>, opacity: Option<Milli>) -> EditCommand {
        EditCommand::SetClipKeyframe {
            clip_id: video(p).id,
            frame,
            position: x.map(|x| Offset { x, y: 0 }),
            scale: None,
            rotation: None,
            anchor: None,
            opacity,
            ease: None,
            color: None,
        }
    }

    fn after(p: &Project, command: EditCommand) -> Project {
        apply(p, &command).expect("the edit applies").0
    }

    /// A move from x = 0 at the clip's first frame to x = 470 pixels at its last.
    fn moving() -> Project {
        let p = sample_edit();
        let p = after(&p, key(&p, 12, Some(0), None));
        after(&p, key(&p, 59, Some(470_000), None))
    }

    fn xs(clip: &Clip) -> Vec<(Frame, Milli)> {
        clip.keyframes
            .iter()
            .map(|k| (k.at, k.transform.position.x))
            .collect()
    }

    #[test]
    fn a_keyframe_keeps_what_it_was_not_told_and_the_picture_goes_straight_between_two() {
        let p = moving();
        let clip = video(&p);
        assert_eq!(xs(clip), [(0, 0), (47, 470_000)]);
        // Ten thousandths of a pixel a frame... ten pixels a frame.
        assert_eq!(clip.transform_at(10).position.x, 100_000);
        assert_eq!(clip.transform_at(47).position.x, 470_000);
        // Held outside them.
        assert_eq!(clip.transform_at(-5).position.x, 0);
        assert_eq!(clip.transform_at(500).position.x, 470_000);
        // A third, setting only the opacity, takes its place on the line it is on.
        let p = after(&p, key(&p, 22, None, Some(500)));
        let clip = video(&p);
        assert_eq!(xs(clip), [(0, 0), (10, 100_000), (47, 470_000)]);
        assert_eq!(clip.keyframes[1].transform.opacity, 500);
        // And the clip's own transform is its first keyframe's, for a reader who
        // knows nothing of keyframes.
        assert_eq!(clip.transform, clip.keyframes[0].transform);
    }

    #[test]
    fn a_keyframe_outside_the_clip_or_on_a_sound_is_refused() {
        let p = sample_edit();
        assert!(apply(&p, &key(&p, 11, Some(0), None)).is_err(), "before it");
        assert!(apply(&p, &key(&p, 60, Some(0), None)).is_err(), "after it");
        let sound = p.first_sequence().tracks[1].clips[0].id;
        let on_sound = EditCommand::SetClipKeyframe {
            clip_id: sound,
            frame: 12,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(500),
            ease: None,
            color: None,
        };
        assert!(apply(&p, &on_sound).is_err());
    }

    #[test]
    fn a_keyframed_clip_has_no_one_transform_to_set_until_its_keyframes_are_removed() {
        let p = moving();
        let id = video(&p).id;
        let set = EditCommand::SetClipsTransform {
            clip_ids: vec![id],
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(500),
        };
        assert!(apply(&p, &set).is_err());

        // One removed, by the frame it is at.
        let p = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: Some(59),
            },
        );
        assert_eq!(xs(video(&p)), [(0, 0)]);
        assert!(
            apply(
                &p,
                &EditCommand::RemoveClipKeyframes {
                    clip_id: id,
                    frame: Some(30)
                }
            )
            .is_err(),
            "there is none at that frame"
        );
        // All removed: it sits where it started, and can be set again.
        let p = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: None,
            },
        );
        assert!(video(&p).keyframes.is_empty());
        assert!(apply(&p, &set).is_ok());
    }

    #[test]
    fn a_cut_leaves_both_halves_moving_as_the_whole_did() {
        let p = moving();
        let whole = video(&p).clone();
        let p = after(
            &p,
            EditCommand::SplitClips {
                clip_ids: vec![whole.id],
                at: 32,
            },
        );
        let clips = &p.first_sequence().tracks[0].clips;
        let (left, right) = (&clips[0], &clips[1]);
        assert_eq!(xs(left), [(0, 0), (19, 190_000)]);
        assert_eq!(xs(right), [(0, 200_000), (27, 470_000)]);
        // Every frame of the timeline shows what it showed before the cut.
        for frame in 12..60 {
            let (clip, into) = if frame < 32 {
                (left, frame - 12)
            } else {
                (right, frame - 32)
            };
            assert_eq!(
                clip.transform_at(into),
                whole.transform_at(frame - 12),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn trimming_keeps_each_keyframe_at_the_frame_of_the_timeline_it_was_set_at() {
        let p = moving();
        let whole = video(&p).clone();
        let trim = |p: &Project, edge, frame| {
            after(
                p,
                EditCommand::TrimClip {
                    clip_id: whole.id,
                    edge,
                    frame,
                },
            )
        };
        // In from the head by ten: it opens on what it was doing ten frames in.
        let trimmed = trim(&p, ClipEdge::Start, 22);
        assert_eq!(xs(video(&trimmed)), [(0, 100_000), (37, 470_000)]);
        // Back out again: it holds that for the ten frames before it.
        let back = trim(&trimmed, ClipEdge::Start, 12);
        assert_eq!(xs(video(&back)), [(10, 100_000), (47, 470_000)]);
        // In from the tail: it ends on what it was doing there.
        let short = trim(&p, ClipEdge::End, 40);
        assert_eq!(xs(video(&short)), [(0, 0), (27, 270_000)]);
    }

    #[test]
    fn a_retime_keeps_each_keyframe_at_its_share_of_the_clip() {
        let p = moving();
        let id = video(&p).id;
        let p = after(
            &p,
            EditCommand::SetClipsSpeed {
                clip_ids: vec![id],
                speed: 2000,
            },
        );
        let clip = video(&p);
        assert_eq!(clip.duration, 24);
        assert_eq!(xs(clip), [(0, 0), (23, 470_000)]);
    }
}

#[cfg(test)]
mod keyed_colour_tests {
    use super::*;
    use crate::effect::Grade;
    use crate::testing::sample_edit;

    fn video(p: &Project) -> &Clip {
        &p.first_sequence().tracks[0].clips[0]
    }

    fn key(p: &Project, frame: Frame, color: Option<Grade>) -> EditCommand {
        EditCommand::SetClipKeyframe {
            clip_id: video(p).id,
            frame,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: None,
            ease: None,
            color,
        }
    }

    fn after(p: &Project, command: EditCommand) -> Project {
        apply(p, &command).expect("the edit applies").0
    }

    fn bright(brightness: Milli) -> Option<Grade> {
        Some(Grade {
            brightness,
            ..Grade::NEUTRAL
        })
    }

    #[test]
    fn the_first_keyed_colour_starts_every_keyframe_from_the_colour_the_clip_had() {
        let p = sample_edit();
        let id = video(&p).id;
        // A grade as an ordinary effect, and two keyframes that say nothing of colour.
        let p = after(
            &p,
            EditCommand::SetClipsEffect {
                clip_ids: vec![id],
                effect: bright(200).unwrap().as_effect(),
            },
        );
        let p = after(&p, key(&p, 12, None));
        let p = after(&p, key(&p, 59, None));
        assert!(video(&p).keyframes.iter().all(|k| k.color.is_none()));

        // The last keyframe is given a colour. The first takes the clip's own, the
        // effect is gone, and in between the colour goes from one to the other.
        let p = after(&p, key(&p, 59, bright(670)));
        let clip = video(&p);
        assert!(clip.effect(EffectKind::Color).is_none());
        assert_eq!(clip.keyframes[0].color, bright(200));
        assert_eq!(clip.color_at(10).unwrap().brightness, 300);
        assert_eq!(clip.color_at(47).unwrap().brightness, 670);

        // One colour for the whole clip no longer means anything.
        let set = EditCommand::SetClipsEffect {
            clip_ids: vec![id],
            effect: bright(0).unwrap().as_effect(),
        };
        assert!(apply(&p, &set).is_err());

        // Taking the colour effect off takes it off the keyframes and keeps them.
        let off = after(
            &p,
            EditCommand::RemoveClipsEffect {
                clip_ids: vec![id],
                kind: EffectKind::Color,
            },
        );
        assert_eq!(video(&off).keyframes.len(), 2);
        assert!(video(&off).color_at(10).is_none());
        assert!(apply(&off, &set).is_ok());

        // Taking every keyframe off leaves the colour it started with, as an effect.
        let flat = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: None,
            },
        );
        assert_eq!(
            video(&flat).effect(EffectKind::Color),
            Some(&bright(200).unwrap().as_effect())
        );
    }

    #[test]
    fn a_new_keyframe_on_a_coloured_clip_takes_the_colour_the_clip_has_there() {
        let p = sample_edit();
        let p = after(&p, key(&p, 12, bright(0)));
        let p = after(&p, key(&p, 59, bright(470)));
        let p = after(&p, key(&p, 22, None));
        let clip = video(&p);
        assert_eq!(clip.keyframes[1].color, bright(100));
        // And a cut puts the colour on both sides of itself with the transform.
        let p = after(
            &p,
            EditCommand::SplitClips {
                clip_ids: vec![clip.id],
                at: 42,
            },
        );
        let clips = &p.first_sequence().tracks[0].clips;
        assert_eq!(clips[0].keyframes.last().unwrap().color, bright(290));
        assert_eq!(clips[1].keyframes[0].color, bright(300));
    }
}
