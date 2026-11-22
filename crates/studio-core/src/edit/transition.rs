//! Putting a transition on a cut, and taking it off again.
//!
//! The document holds a transition one way: the later clip begins where the transition
//! begins, and the earlier is held on past its end for the length of it. So a
//! transition that starts on its cut changes nothing but the later clip's fade in, and
//! one that is centred or ends on the cut is that plus a roll of the edit point back
//! by the part that falls before the cut. Rolling is two trims that cancel: the
//! earlier clip loses frames from its tail and the later gains the same number at its
//! head, so nothing after them moves.

use super::guards::*;
use super::timeline::{trim_head, trim_tail};
use super::{invalid, EditError};
use crate::ids::ClipId;
use crate::model::{timeline_frames, Clip, Project, Transition, TransitionAlign, TransitionKind};
use crate::time::Frame;
use std::collections::HashSet;

pub(super) fn set_transition(
    p: &mut Project,
    clip_ids: &[ClipId],
    frames: Frame,
    kind: Option<TransitionKind>,
    align: Option<TransitionAlign>,
) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    if frames < 0 {
        return Err(invalid("a transition cannot be shorter than nothing"));
    }
    let mut done = HashSet::new();
    for id in &ids {
        if done.contains(id) {
            continue;
        }
        let group = p.link_group(*id);
        done.extend(group.iter().copied());
        set_on_group(p, &group, frames, kind, align)?;
    }
    Ok(())
}

/// One group of linked clips: a picture and its sound, usually.
fn set_on_group(
    p: &mut Project,
    group: &[ClipId],
    frames: Frame,
    kind: Option<TransitionKind>,
    align: Option<TransitionAlign>,
) -> Result<(), EditError> {
    // What is there now, read from whichever member has it, so that a change keeps
    // what it was not asked to change.
    let was = group.iter().find_map(|id| {
        let (_, clip) = p.find_clip(*id)?;
        clip.transition_in.map(|t| (t, t.align(clip.fade_in)))
    });
    // Back to the plain cut first, wherever that was. A change is then the same thing
    // as a new transition, and asking for the same one twice lands in the same place.
    if let Some((old, _)) = was {
        roll(p, group, old.cut);
    }
    for_each_clip_mut(p, group, |c| {
        c.fade_in = 0;
        c.transition_in = None;
    });
    if frames == 0 {
        return Ok(());
    }
    let Some(befores) = befores(p, group) else {
        return Err(invalid(
            "there is no clip ending where this one begins to come from; \
             move the two together first",
        ));
    };
    let kind = kind.or(was.map(|(t, _)| t.kind)).unwrap_or_default();
    let align = align.or(was.map(|(_, a)| a)).unwrap_or_default();

    // The later clips cannot be longer than their fades allow, and each grows by what
    // is rolled into it, so the length is settled against what they will be.
    let before = lean(frames, align, room(p, group, &befores));
    roll(p, group, -before);
    for_each_clip_mut(p, group, |c| {
        c.fade_in = frames.min(c.duration);
        c.transition_in = Some(Transition {
            kind,
            cut: before.min(c.fade_in),
        });
    });
    Ok(())
}

/// The clip each member comes from: the one ending where it begins on its own track.
/// None when any member has no such clip.
fn befores(p: &Project, group: &[ClipId]) -> Option<Vec<ClipId>> {
    group
        .iter()
        .map(|id| {
            let (track, clip) = p.find_clip(*id)?;
            track
                .clips
                .iter()
                .find(|c| c.end() == clip.start)
                .map(|c| c.id)
        })
        .collect()
}

/// How much spare media there is on each side of the cut.
struct Room {
    /// Frames the cut can be rolled back: what the later clips have before their
    /// first frame, and no further than leaves the earlier ones a frame each.
    head: Frame,
    /// Frames the earlier clips have after their last.
    tail: Frame,
}

fn room(p: &Project, group: &[ClipId], befores: &[ClipId]) -> Room {
    let mut head = Frame::MAX;
    let mut tail = Frame::MAX;
    for id in group {
        let (_, clip) = p.find_clip(*id).expect("group members exist");
        if !is_still(p, clip) {
            head = head.min(timeline_frames(clip.source.source_start(), clip.speed));
        }
    }
    for id in befores {
        let (track, clip) = p.find_clip(*id).expect("the clips before exist");
        head = head.min(clip.duration - 1);
        if track.locked {
            head = 0;
        }
        tail = tail.min(tail_of(p, clip));
    }
    // A roll trims every one of the earlier clips, and clips that are linked have to
    // stay the same length. So when one of them is linked to a clip that is not being
    // rolled, none of them can be.
    let rolled: HashSet<_> = befores.iter().copied().collect();
    let whole = befores
        .iter()
        .all(|id| p.link_group(*id).iter().all(|l| rolled.contains(l)));
    if !whole {
        head = 0;
    }
    Room {
        head: head.max(0),
        tail,
    }
}

/// How many frames of the transition fall before the cut.
///
/// Centred, it is half, and it leans from there toward whichever side has the media:
/// further back when the earlier clip runs out first, and no further back than the
/// later clip can begin. Premiere does the same when only one clip was trimmed.
fn lean(frames: Frame, align: TransitionAlign, room: Room) -> Frame {
    let wanted = match align {
        TransitionAlign::Start => return 0,
        TransitionAlign::End => frames,
        TransitionAlign::Center => (frames / 2).max(frames.saturating_sub(room.tail)),
    };
    wanted.min(room.head).max(0)
}

/// Move the edit point between each member and the clip before it by `by` frames:
/// negative is earlier. No further than the media and the clips allow.
fn roll(p: &mut Project, group: &[ClipId], by: Frame) {
    let Some(befores) = befores(p, group) else {
        return;
    };
    let by = if by < 0 {
        -(-by).min(room(p, group, &befores).head)
    } else {
        // Forward, the later clips give up frames and have to keep one, and the
        // earlier ones need the media to play them.
        let mut most = room(p, group, &befores).tail;
        for id in group {
            let (_, clip) = p.find_clip(*id).expect("group members exist");
            most = most.min(clip.duration - 1);
        }
        let rolled: HashSet<_> = befores.iter().copied().collect();
        let whole = befores
            .iter()
            .all(|id| p.link_group(*id).iter().all(|l| rolled.contains(l)));
        if whole {
            by.min(most)
        } else {
            0
        }
    };
    if by == 0 {
        return;
    }
    for_each_clip_mut(p, &befores, |c| trim_tail(c, c.duration + by));
    for_each_clip_mut(p, group, |c| trim_head(c, c.start + by));
}

/// Frames of timeline a clip could still play after its last, from its own media.
fn tail_of(p: &Project, clip: &Clip) -> Frame {
    let Some(rate) = p.sequence_of_clip(clip.id).map(|s| s.format.frame_rate) else {
        return 0;
    };
    p.media(clip.source.media_id())
        .and_then(|media| media.frames_at(rate))
        // A still has no end to run out at.
        .map_or(Frame::MAX, |total| {
            timeline_frames((total - clip.source_end()).max(0), clip.speed)
        })
}

fn is_still(p: &Project, clip: &Clip) -> bool {
    p.media(clip.source.media_id())
        .is_some_and(|media| media.kind == crate::model::MediaKind::Image)
}
