//! Changing a clip that is already placed: how it looks, how fast it runs, how loud it
//! is, and what is done to it.

use super::guards::*;
use super::{not_found, EditError};
use crate::effect::{Effect, EffectKind};
use crate::ids::ClipId;
use crate::model::{
    timeline_frames, BlendMode, Milli, Offset, Project, Scale, TrackKind, Transform, MAX_GAIN,
    MAX_SPEED, MILLI, MIN_GAIN, MIN_SPEED,
};
use crate::time::Frame;
use crate::validate::MAX_ROTATION;
use std::collections::HashSet;

use super::invalid;

/// Change part of the transform on each listed clip.
///
/// Values are clamped to what a backend can draw rather than rejected: a panel dragging
/// a slider to its end should land on the limit, not fail. Rotation wraps instead, so
/// passing a full turn keeps going and two documents showing the same picture hold the
/// same number.
#[allow(clippy::too_many_arguments)]
pub(super) fn set_transform(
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
pub(super) struct TransformPatch {
    pub(super) position: Option<Offset>,
    pub(super) scale: Option<Scale>,
    pub(super) rotation: Option<Milli>,
    pub(super) anchor: Option<Offset>,
    pub(super) opacity: Option<Milli>,
}

impl TransformPatch {
    /// `t` with the named parts replaced. Clamped rather than refused, so a control
    /// dragged to its end lands on the limit.
    pub(super) fn onto(&self, mut t: Transform) -> Transform {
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

/// Retime clips, keeping the media each was showing and changing its length to fit.
///
/// A group is retimed together and to one length, the shortest any member allows, so
/// a picture and its sound stay the same length as the document requires of a link.
pub(super) fn set_speed(
    p: &mut Project,
    clip_ids: &[ClipId],
    speed: Milli,
) -> Result<(), EditError> {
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
            let still = clip.source.scene_id().is_some()
                || p.media_for(&clip.source)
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

pub(super) fn rename(p: &mut Project, clip_id: ClipId, name: &str) -> Result<(), EditError> {
    let name = checked_name(name)?;
    ensure_clips_unlocked(p, &[clip_id])?;
    for_each_clip_mut(p, &[clip_id], |c| c.name = name.clone());
    Ok(())
}

/// A disabled clip stays where it is and plays as nothing: black, or silence.
pub(super) fn set_enabled(
    p: &mut Project,
    clip_ids: &[ClipId],
    enabled: bool,
) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    for_each_clip_mut(p, &ids, |c| c.enabled = enabled);
    Ok(())
}

/// How much faster or slower the clip ends than it starts, as a share of its own speed.
pub(super) fn set_ramp(p: &mut Project, clip_ids: &[ClipId], ramp: Milli) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    let ramp = ramp.clamp(-crate::model::MAX_RAMP, crate::model::MAX_RAMP);
    // A still is one frame held: there is no speed for it to change.
    let still = |p: &Project, id: &ClipId| {
        p.find_clip(*id).is_some_and(|(_, c)| {
            c.source.scene_id().is_some()
                || p.media_for(&c.source)
                    .is_some_and(|m| m.kind == crate::model::MediaKind::Image)
        })
    };
    if ramp != 0 && ids.iter().any(|id| still(p, id)) {
        return Err(invalid("a still image has no speed to ramp"));
    }
    for_each_clip_mut(p, &ids, |c| c.ramp = ramp);
    Ok(())
}

/// Either fade left out is left as it was.
pub(super) fn set_fade(
    p: &mut Project,
    clip_ids: &[ClipId],
    fade_in: Option<Frame>,
    fade_out: Option<Frame>,
) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    if fade_in.is_some_and(|f| f < 0) || fade_out.is_some_and(|f| f < 0) {
        return Err(invalid("a fade cannot be shorter than nothing"));
    }
    // Longer than the clip is clamped by `normalize::normalize_fades`, with the fade in
    // taking precedence, the same as for a clip trimmed under its fades.
    for_each_clip_mut(p, &ids, |c| {
        if let Some(frames) = fade_in {
            c.fade_in = frames;
        }
        if let Some(frames) = fade_out {
            c.fade_out = frames;
        }
    });
    Ok(())
}

pub(super) fn set_blend(
    p: &mut Project,
    clip_ids: &[ClipId],
    mode: BlendMode,
) -> Result<(), EditError> {
    ensure_kind(p, clip_ids, TrackKind::Video)?;
    ensure_clips_unlocked(p, clip_ids)?;
    for_each_clip_mut(p, clip_ids, |c| c.blend = mode);
    Ok(())
}

pub(super) fn set_gain(p: &mut Project, clip_ids: &[ClipId], gain: Milli) -> Result<(), EditError> {
    ensure_kind(p, clip_ids, TrackKind::Audio)?;
    ensure_clips_unlocked(p, clip_ids)?;
    let gain = gain.clamp(MIN_GAIN, MAX_GAIN);
    for_each_clip_mut(p, clip_ids, |c| c.gain = gain);
    Ok(())
}

/// The clip's serial colour chain, replaced whole.
///
/// `expected` is how a caller that read the chain first says so: the edit is refused if
/// it has moved since, because a chain written from a stale read would undo whatever
/// changed it.
pub(super) fn set_color_nodes(
    p: &mut Project,
    clip_id: ClipId,
    nodes: &[crate::color::ColorNode],
    expected: Option<&[crate::color::ColorNode]>,
) -> Result<(), EditError> {
    ensure_kind(p, &[clip_id], TrackKind::Video)?;
    ensure_clips_unlocked(p, &[clip_id])?;
    crate::color::validate_chain(nodes).map_err(invalid)?;
    if let Some(expected) = expected {
        if p.find_clip(clip_id)
            .is_some_and(|(_, clip)| clip.color_nodes != expected)
        {
            return Err(invalid(
                "the color nodes changed; read the clip again before editing",
            ));
        }
    }
    manage_for(p, clip_id, nodes);
    for_each_clip_mut(p, &[clip_id], |clip| {
        clip.color_nodes = nodes.to_vec();
    });
    Ok(())
}

/// Give the sequence a clip is in a timeline colour space, if a chain about to be
/// written on that clip needs one and it has none.
///
/// A sequence is graded from the moment one of its clips does something to its colour:
/// correctors and white balance are defined against the timeline colour space, and
/// `validate` refuses a chain that does something in a sequence without one. Laying in
/// footage that is already Rec.709 does not grade it, so the sequence stays as it was
/// and renders exactly as it did.
fn manage_for(p: &mut Project, clip_id: ClipId, nodes: &[crate::color::ColorNode]) {
    if !crate::color::needs_timeline_color(nodes) {
        return;
    }
    let Some(sequence_id) = p
        .find_clip(clip_id)
        .and_then(|(track, _)| p.sequence_of_track(track.id))
        .map(|sequence| sequence.id)
    else {
        return;
    };
    if let Some(sequence) = p.sequence_mut(sequence_id) {
        if sequence.timeline_color.is_none() {
            sequence.timeline_color = Some(crate::color_management::TimelineColor::default());
        }
    }
}

/// Lay the two transforms a clip is laid in with back on it, dropping whatever grade
/// was on it. What the UI's "reset" does, and how a caller that has made a mess of a
/// chain gets back to a picture that is simply converted.
pub(super) fn reset_color(p: &mut Project, clip_id: ClipId) -> Result<(), EditError> {
    ensure_kind(p, &[clip_id], TrackKind::Video)?;
    ensure_clips_unlocked(p, &[clip_id])?;
    let (_, clip) = p
        .find_clip(clip_id)
        .ok_or_else(|| super::not_found("clip", clip_id))?;
    // A scene is drawn by the runtime, not decoded from a file, so it has no source
    // colour to start a chain from.
    let media_id = clip
        .source
        .media_id()
        .ok_or_else(|| invalid("a 3D layer has no source colour to reset to"))?;
    let source = p
        .media(media_id)
        .ok_or_else(|| super::not_found("media", media_id))?
        .source_encoding();
    let nodes = crate::color::starting_chain(source);
    manage_for(p, clip_id, &nodes);
    for_each_clip_mut(p, &[clip_id], |clip| {
        clip.color_nodes = nodes.clone();
    });
    Ok(())
}

/// Set one effect, replacing whatever of that kind the clip had.
pub(super) fn set_effect(
    p: &mut Project,
    clip_ids: &[ClipId],
    effect: &Effect,
) -> Result<(), EditError> {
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
        // Numbers are clamped, so what is left to refuse is the two things that are
        // not numbers, and each is told what it should have been.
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
        // One that changes nothing is not kept: a clip with a blur of zero and a clip
        // with no blur are the same picture and should be the same document.
        if !effect.is_neutral() {
            c.effects.push(effect.clone());
            c.effects.sort_by_key(Effect::kind);
        }
    });
    Ok(())
}

pub(super) fn remove_effect(
    p: &mut Project,
    clip_ids: &[ClipId],
    kind: EffectKind,
) -> Result<(), EditError> {
    for id in clip_ids {
        if p.find_clip(*id).is_none() {
            return Err(not_found("clip", id));
        }
    }
    ensure_clips_unlocked(p, clip_ids)?;
    for_each_clip_mut(p, clip_ids, |c| {
        c.effects.retain(|e| e.kind() != kind);
        // A colour that lives on the keyframes is taken off there: the clip goes back
        // to having no grade at all, and keeps its keyframes.
        if kind == EffectKind::Color {
            for key in &mut c.keyframes {
                key.color = None;
            }
        }
    });
    Ok(())
}

/// Break the link between a video clip and its sound, so each moves on its own.
pub(super) fn unlink(p: &mut Project, clip_ids: &[ClipId]) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    for_each_clip_mut(p, &ids, |c| c.link = None);
    Ok(())
}
