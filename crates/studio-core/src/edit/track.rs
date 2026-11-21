//! Tracks: adding one, taking one away, and what state it is in.

use super::guards::*;
use super::{not_found, EditError};
use crate::ids::{SequenceId, TrackId};
use crate::model::{Project, Track, TrackKind};

pub(super) fn add_inner(p: &mut Project, sequence_id: SequenceId, kind: TrackKind) -> TrackId {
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

/// Add a track of this kind to the sequence, answering with its id.
pub(super) fn add(
    p: &mut Project,
    sequence_id: SequenceId,
    kind: TrackKind,
) -> Result<TrackId, EditError> {
    if p.sequence(sequence_id).is_none() {
        return Err(not_found("sequence", sequence_id));
    }
    Ok(add_inner(p, sequence_id, kind))
}

/// Remove a track and everything on it. The track says which sequence it is in, so the
/// command does not have to.
pub(super) fn remove(p: &mut Project, track_id: TrackId) -> Result<(), EditError> {
    ensure_unlocked(p, track_id)?;
    if let Some(sequence) = p.sequence_of_track_mut(track_id) {
        sequence.tracks.retain(|t| t.id != track_id);
    }
    Ok(())
}

/// Enable or lock a track. Either left out is left as it was.
pub(super) fn set_state(
    p: &mut Project,
    track_id: TrackId,
    enabled: Option<bool>,
    locked: Option<bool>,
) -> Result<(), EditError> {
    let track = p
        .track_mut(track_id)
        .ok_or_else(|| not_found("track", track_id))?;
    if let Some(enabled) = enabled {
        track.enabled = enabled;
    }
    if let Some(locked) = locked {
        track.locked = locked;
    }
    Ok(())
}
