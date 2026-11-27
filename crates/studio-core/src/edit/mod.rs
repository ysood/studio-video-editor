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
//!
//! This module is the command enum, the refusals, and the dispatch. What each command
//! does is in the module for the part of the document it changes: `timeline` puts clips
//! down and moves them, `clip` changes one that is already placed, `keyframes` its
//! transform over time, and `sequence`, `track`, `media` and `project` the rest. Two
//! modules are not areas: `guards` holds what every command checks before it writes,
//! and `normalize` what every edit tidies afterwards.
//!
//! The enum itself stays whole, in one place, because the tool catalogue in
//! `studio-agent` is derived from it: a command split across files would be a command
//! whose schema, name and description had to be assembled from several, and an area is
//! a worse reason to do that than a published interface is not to.

mod clip;
mod guards;
mod keyframes;
mod media;
mod normalize;
mod project;
mod scene;
mod sequence;
mod timeline;
mod track;
mod transition;

use normalize::{normalize_fades, normalize_links};

use crate::effect::{Effect, EffectKind, Rgb};
use crate::ids::{ClipId, MediaId, SceneId, SequenceId, TrackId};
use crate::model::{
    BlendMode, Ease, MediaAsset, Milli, Offset, Project, Scale, SequenceFormat, TrackKind,
    TransitionAlign, TransitionKind,
};
use crate::scene::SceneNode;
use crate::time::Frame;
use crate::validate::ValidationError;
use serde::{Deserialize, Serialize};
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
    /// Adds a 3D scene to the bin, starting as a cube, a camera and a sun. Place it on the
    /// timeline with timeline.insert_scene.
    AddScene {
        /// What to call it, 1 to 256 characters.
        name: String,
    },
    /// Removes a 3D scene from the bin. Rejected while any clip on any timeline plays it.
    RemoveScene {
        /// The scene to remove.
        scene_id: SceneId,
    },
    /// Renames one scene. The name is trimmed and must be 1 to 256 characters.
    RenameScene {
        /// The scene to rename.
        scene_id: SceneId,
        /// The new name, 1 to 256 characters.
        name: String,
    },
    /// Replaces every node of a scene: the shapes, lights and camera it is built from.
    /// Read the scene first and send the whole list back with your changes.
    SetSceneNodes {
        /// The scene to change.
        scene_id: SceneId,
        /// The complete list, at most 512 nodes. A node is given an id when it has
        /// none.
        nodes: Vec<SceneNode>,
    },
    /// Replaces the code that runs after a scene's nodes are built.
    SetSceneScript {
        /// The scene to change.
        scene_id: SceneId,
        /// The body of a function called once with `ctx`: `ctx.THREE` is three.js,
        /// `ctx.scene` the THREE.Scene, `ctx.nodes` the nodes by name as Object3Ds,
        /// `ctx.camera` the camera and `ctx.fps` the frame rate. It may add anything to
        /// the scene and may return `(frame) => void`, called before each frame is drawn
        /// with the scene's frame number. The scene must depend only on `frame` (no
        /// clocks, no unseeded randomness): it is baked to a movie. No network. Empty
        /// for none.
        script: String,
    },
    /// Sets the colour behind a scene. With none, the layer is transparent over what is
    /// under its clip.
    SetSceneBackground {
        /// The scene to change.
        scene_id: SceneId,
        /// Null for none.
        color: Option<Rgb>,
    },
    /// Places a 3D scene on a video track as a clip, overwriting what is under it as
    /// timeline.insert_media does. The clip can be any length.
    InsertScene {
        /// The sequence to place it in.
        sequence_id: SequenceId,
        /// The scene to place.
        scene_id: SceneId,
        /// Where on the timeline the clip begins. `end` appends after everything.
        #[ts(type = "number")]
        start: Frame,
        /// How long the clip is, in frames of the timeline. Left out, five seconds.
        #[ts(type = "number | null")]
        duration: Option<Frame>,
        /// Where the picture goes.
        track: TrackChoice,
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
    /// Puts a transition on the cut into each clip from the clip ending where it
    /// begins, changes the one there, or with zero frames takes it off and puts the
    /// cut back. Sound is cross faded whatever the kind. Reaches the link group. The
    /// edit point is rolled back to where the transition begins, so both clips change
    /// length and nothing else moves. Short of spare media it leans to the side that
    /// has some, and past the end of the earlier clip's media its last frame is held.
    SetClipsTransition {
        /// The clips to transition into: the later clip of each pair.
        clip_ids: Vec<ClipId>,
        /// How long it lasts. Zero removes it.
        #[ts(type = "number")]
        frames: Frame,
        /// Left out: the one there, or a cross dissolve.
        #[ts(optional)]
        kind: Option<TransitionKind>,
        /// Left out: as it is, or centred.
        #[ts(optional)]
        align: Option<TransitionAlign>,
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
    /// Lays the transforms a clip is laid in with back on it, throwing away the grade
    /// on it: a colour space transform from what the clip was shot in to where it is
    /// graded, and one out to Rec.709. Log footage is graded in DaVinci Wide Gamut /
    /// Intermediate; anything else is graded as it is, and both transforms convert
    /// nothing.
    ResetClipColor {
        /// The picture clip to lay back out.
        clip_id: ClipId,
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
            EditCommand::AddScene { .. } => "AddScene",
            EditCommand::RemoveScene { .. } => "RemoveScene",
            EditCommand::RenameScene { .. } => "RenameScene",
            EditCommand::SetSceneNodes { .. } => "SetSceneNodes",
            EditCommand::SetSceneScript { .. } => "SetSceneScript",
            EditCommand::SetSceneBackground { .. } => "SetSceneBackground",
            EditCommand::InsertScene { .. } => "InsertScene",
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
            EditCommand::SetClipsTransition { .. } => "SetClipsTransition",
            EditCommand::SetClipKeyframe { .. } => "SetClipKeyframe",
            EditCommand::RemoveClipKeyframes { .. } => "RemoveClipKeyframes",
            EditCommand::SetClipsBlend { .. } => "SetClipsBlend",
            EditCommand::SetClipsGain { .. } => "SetClipsGain",
            EditCommand::SetClipColorNodes { .. } => "SetClipColorNodes",
            EditCommand::ResetClipColor { .. } => "ResetClipColor",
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
            EditCommand::AddScene { .. } => "Add 3D layer",
            EditCommand::RemoveScene { .. } => "Remove 3D layer",
            EditCommand::RenameScene { .. } => "Rename 3D layer",
            EditCommand::SetSceneNodes { .. } => "Edit 3D layer",
            EditCommand::SetSceneScript { .. } => "Edit 3D script",
            EditCommand::SetSceneBackground { .. } => "Change 3D background",
            EditCommand::InsertScene { .. } => "Insert 3D layer",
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
            EditCommand::SetClipsTransition { .. } => "Change transition",
            EditCommand::SetClipKeyframe { .. } => "Set keyframe",
            EditCommand::RemoveClipKeyframes { .. } => "Remove keyframes",
            EditCommand::SetClipsBlend { .. } => "Change blend mode",
            EditCommand::SetClipsGain { .. } => "Change level",
            EditCommand::SetClipColorNodes { .. } => "Edit color nodes",
            EditCommand::ResetClipColor { .. } => "Reset color nodes",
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
    pub created_scene: Option<SceneId>,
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
    #[error("scene {scene} is played by clips on the timeline")]
    SceneInUse { scene: SceneId },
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

/// Hand `command` to whichever area of the document it belongs to.
///
/// Dispatch and nothing else. What each command does is in the module for the part of
/// the document it changes, and what it reports is assembled here, so this reads as the
/// list of everything the document can be asked to do.
fn apply_in_place(p: &mut Project, command: &EditCommand) -> Result<EditReport, EditError> {
    let mut report = EditReport::default();
    match command {
        EditCommand::RenameProject { name } => project::rename(p, name)?,

        EditCommand::AddSequence { name, format } => {
            report.created_sequence = Some(sequence::add(p, name, *format)?);
        }
        EditCommand::RemoveSequence { sequence_id } => sequence::remove(p, *sequence_id)?,
        EditCommand::RenameSequence { sequence_id, name } => {
            sequence::rename(p, *sequence_id, name)?
        }
        EditCommand::SetSequenceFormat {
            sequence_id,
            format,
        } => sequence::set_format(p, *sequence_id, *format)?,
        EditCommand::SetSequenceColor {
            sequence_id,
            configuration,
        } => sequence::set_color(p, *sequence_id, *configuration)?,

        EditCommand::ImportMedia { assets } => report.created_media = media::import(p, assets),
        EditCommand::SetMediaProxy { media_id, path } => {
            media::set_proxy(p, *media_id, path.as_deref())?
        }
        EditCommand::SetMediaInputProfile { media_id, profile } => {
            media::set_input_profile(p, *media_id, *profile)?
        }
        EditCommand::RemoveMedia { media_id } => media::remove(p, *media_id)?,

        EditCommand::AddTrack { sequence_id, kind } => {
            report
                .created_tracks
                .push(track::add(p, *sequence_id, *kind)?);
        }
        EditCommand::RemoveTrack { track_id } => track::remove(p, *track_id)?,
        EditCommand::SetTrackState {
            track_id,
            enabled,
            locked,
        } => track::set_state(p, *track_id, *enabled, *locked)?,

        EditCommand::AddScene { name } => report.created_scene = Some(scene::add(p, name)?),
        EditCommand::RemoveScene { scene_id } => scene::remove(p, *scene_id)?,
        EditCommand::RenameScene { scene_id, name } => scene::rename(p, *scene_id, name)?,
        EditCommand::SetSceneNodes { scene_id, nodes } => scene::set_nodes(p, *scene_id, nodes)?,
        EditCommand::SetSceneScript { scene_id, script } => {
            scene::set_script(p, *scene_id, script)?
        }
        EditCommand::SetSceneBackground { scene_id, color } => {
            scene::set_background(p, *scene_id, *color)?
        }
        EditCommand::InsertScene {
            sequence_id,
            scene_id,
            start,
            duration,
            track,
        } => {
            let (clip, created) =
                timeline::insert_scene(p, *sequence_id, *scene_id, *start, *duration, *track)?;
            report.created_clips = vec![clip];
            report.created_tracks = created;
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
            let (clips, tracks) = timeline::insert_media(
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
        } => timeline::move_clip(p, *clip_id, *start, *track_id)?,
        EditCommand::TrimClip {
            clip_id,
            edge,
            frame,
        } => timeline::trim_clip(p, *clip_id, *edge, *frame)?,
        EditCommand::SplitClips { clip_ids, at } => {
            report.created_clips = timeline::split_clips(p, clip_ids, *at)?;
        }
        EditCommand::DeleteClips { clip_ids } => timeline::delete(p, clip_ids)?,

        EditCommand::RenameClip { clip_id, name } => clip::rename(p, *clip_id, name)?,
        EditCommand::SetClipsEnabled { clip_ids, enabled } => {
            clip::set_enabled(p, clip_ids, *enabled)?
        }
        EditCommand::SetClipsTransform {
            clip_ids,
            position,
            scale,
            rotation,
            anchor,
            opacity,
        } => clip::set_transform(p, clip_ids, *position, *scale, *rotation, *anchor, *opacity)?,
        EditCommand::SetClipsSpeed { clip_ids, speed } => clip::set_speed(p, clip_ids, *speed)?,
        EditCommand::SetClipsRamp { clip_ids, ramp } => clip::set_ramp(p, clip_ids, *ramp)?,
        EditCommand::SetClipsFade {
            clip_ids,
            fade_in,
            fade_out,
        } => clip::set_fade(p, clip_ids, *fade_in, *fade_out)?,
        EditCommand::SetClipsTransition {
            clip_ids,
            frames,
            kind,
            align,
        } => transition::set_transition(p, clip_ids, *frames, *kind, *align)?,
        EditCommand::SetClipsBlend { clip_ids, mode } => clip::set_blend(p, clip_ids, *mode)?,
        EditCommand::SetClipsGain { clip_ids, gain } => clip::set_gain(p, clip_ids, *gain)?,
        EditCommand::SetClipColorNodes {
            clip_id,
            nodes,
            expected,
        } => clip::set_color_nodes(p, *clip_id, nodes, expected.as_deref())?,
        EditCommand::ResetClipColor { clip_id } => clip::reset_color(p, *clip_id)?,
        EditCommand::SetClipsEffect { clip_ids, effect } => clip::set_effect(p, clip_ids, effect)?,
        EditCommand::RemoveClipsEffect { clip_ids, kind } => {
            clip::remove_effect(p, clip_ids, *kind)?
        }
        EditCommand::UnlinkClips { clip_ids } => clip::unlink(p, clip_ids)?,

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
        } => keyframes::set(
            p,
            *clip_id,
            *frame,
            clip::TransformPatch {
                position: *position,
                scale: *scale,
                rotation: *rotation,
                anchor: *anchor,
                opacity: *opacity,
            },
            *ease,
            *color,
        )?,
        EditCommand::RemoveClipKeyframes { clip_id, frame } => {
            keyframes::remove(p, *clip_id, *frame)?
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests;
