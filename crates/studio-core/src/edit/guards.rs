//! What every command checks before it changes anything.
//!
//! A command that refuses has to refuse before it has written, because `apply` only
//! promises that a rejected command is a no-op, and the cheapest way to keep that
//! promise is to ask these questions first. They live together because the answers are
//! the same whatever is being edited: this clip exists, that track is not locked, this
//! name is a name.

use super::{invalid, not_found, EditError};
use crate::effect::EffectKind;
use crate::ids::{ClipId, TrackId};
use crate::model::{Clip, Offset, Project, Scale, Track, TrackKind};
use crate::validate::{MAX_NAME_LEN, MAX_OFFSET, MAX_SCALE};
use std::collections::HashSet;

/// Whether any of these clips has its colour on its keyframes.
pub(super) fn colour_is_keyed(p: &Project, ids: &[ClipId]) -> bool {
    ids.iter().any(|id| {
        p.find_clip(*id)
            .is_some_and(|(_, c)| c.keyframes.first().is_some_and(|k| k.color.is_some()))
    })
}

/// Every listed clip exists and sits on a track of this kind.
pub(super) fn ensure_kind(p: &Project, ids: &[ClipId], kind: TrackKind) -> Result<(), EditError> {
    for id in ids {
        let (track, _) = p.find_clip(*id).ok_or_else(|| not_found("clip", id))?;
        if track.kind != kind {
            return Err(EditError::WrongTrackKind);
        }
    }
    Ok(())
}

/// Which kind of track an effect belongs on.
pub(super) fn effect_track(kind: EffectKind) -> TrackKind {
    if kind.is_audio() {
        TrackKind::Audio
    } else {
        TrackKind::Video
    }
}

pub(super) fn clamp_offset(offset: Offset) -> Offset {
    Offset {
        x: offset.x.clamp(-MAX_OFFSET, MAX_OFFSET),
        y: offset.y.clamp(-MAX_OFFSET, MAX_OFFSET),
    }
}

/// Scale stays positive: zero draws nothing and a negative would be a flip, which is its
/// own effect when it arrives.
pub(super) fn clamp_scale(scale: Scale) -> Scale {
    Scale {
        x: scale.x.clamp(1, MAX_SCALE),
        y: scale.y.clamp(1, MAX_SCALE),
    }
}

pub(super) fn checked_name(name: &str) -> Result<String, EditError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
        return Err(invalid("name must be 1 to 256 characters"));
    }
    Ok(name.to_string())
}

pub(super) fn ensure_unlocked(p: &Project, track_id: TrackId) -> Result<&Track, EditError> {
    let track = p
        .track(track_id)
        .ok_or_else(|| not_found("track", track_id))?;
    if track.locked {
        return Err(EditError::TrackLocked { track: track_id });
    }
    Ok(track)
}

pub(super) fn ensure_clips_unlocked(p: &Project, ids: &[ClipId]) -> Result<(), EditError> {
    for id in ids {
        let (track, _) = p.find_clip(*id).ok_or_else(|| not_found("clip", id))?;
        if track.locked {
            return Err(EditError::TrackLocked { track: track.id });
        }
    }
    Ok(())
}

/// The listed clips plus every clip linked to them, without duplicates, in input order.
pub(super) fn expand_groups(p: &Project, ids: &[ClipId]) -> Result<Vec<ClipId>, EditError> {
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

pub(super) fn for_each_clip_mut(p: &mut Project, ids: &[ClipId], mut f: impl FnMut(&mut Clip)) {
    let wanted: HashSet<_> = ids.iter().copied().collect();
    for track in p.tracks_mut() {
        for clip in &mut track.clips {
            if wanted.contains(&clip.id) {
                f(clip);
            }
        }
    }
}
