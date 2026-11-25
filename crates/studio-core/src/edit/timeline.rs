//! Putting clips on the timeline and moving them about.
//!
//! Everything here works in overwrite semantics, as an NLE overwrite edit does: clips
//! underneath are trimmed, split or removed to make room, and a linked pair underneath
//! is overwritten whole and stays linked.

use super::guards::*;
use super::{not_found, EditError};
use crate::ids::{ClipId, LinkId, MediaId, SceneId, SequenceId, TrackId};
use crate::model::{timeline_frames, Clip, ClipSource, Project, Track, TrackKind};
use crate::time::Frame;
use std::collections::{HashMap, HashSet};

use super::normalize::{dissolve_links, groups_cleared_whole};
use super::track::add_inner as add_track;
use super::{invalid, ClipEdge, TrackChoice, DEFAULT_IMAGE_SECONDS};

pub(super) fn remove_clip(p: &mut Project, id: ClipId) -> Option<(TrackId, Clip)> {
    for track in p.tracks_mut() {
        if let Some(index) = track.clips.iter().position(|c| c.id == id) {
            return Some((track.id, track.clips.remove(index)));
        }
    }
    None
}

pub(super) fn insert_sorted(track: &mut Track, clip: Clip) {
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
pub(super) fn clear_range(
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
                    clip.transition_in = None;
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
                    right.transition_in = None;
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

/// How long a still, or a scene, is when nobody says.
fn still_frames(rate: crate::time::Rational) -> Frame {
    rate.frames_in_seconds(DEFAULT_IMAGE_SECONDS)
}

/// The track a choice names, or `None` for a stream left off. A new track is added to
/// the sequence and noted in `created`.
fn resolve_track(
    p: &mut Project,
    sequence_id: SequenceId,
    choice: TrackChoice,
    kind: TrackKind,
    created: &mut Vec<TrackId>,
) -> Result<Option<TrackId>, EditError> {
    match choice {
        TrackChoice::Skip => Ok(None),
        TrackChoice::Track(track_id) => {
            // A track in another sequence would put the clip somewhere the command
            // did not name, with its frames counted at the wrong rate.
            if p.sequence_of_track(track_id).map(|s| s.id) != Some(sequence_id) {
                return Err(not_found("track", track_id));
            }
            if ensure_unlocked(p, track_id)?.kind != kind {
                return Err(EditError::WrongTrackKind);
            }
            Ok(Some(track_id))
        }
        TrackChoice::New => {
            // Video is resolved first, so a pair of new tracks reports V before A.
            let track_id = add_track(p, sequence_id, kind);
            created.push(track_id);
            Ok(Some(track_id))
        }
    }
}

/// Place a clip of a scene on a video track, overwriting what is under it. A scene has
/// no length, so any is allowed; the default is a still's. It has no sound and nothing
/// to link or grade.
pub(super) fn insert_scene(
    p: &mut Project,
    sequence_id: SequenceId,
    scene_id: SceneId,
    start: Frame,
    duration: Option<Frame>,
    track: TrackChoice,
) -> Result<(ClipId, Vec<TrackId>), EditError> {
    let rate = p
        .sequence(sequence_id)
        .ok_or_else(|| not_found("sequence", sequence_id))?
        .format
        .frame_rate;
    let name = p
        .scene(scene_id)
        .ok_or_else(|| not_found("scene", scene_id))?
        .name
        .clone();
    if start < 0 {
        return Err(invalid("start must not be negative"));
    }
    let duration = duration.unwrap_or_else(|| still_frames(rate));
    if duration < 1 {
        return Err(invalid("clip must be at least one frame long"));
    }
    let mut created_tracks = Vec::new();
    let destination = resolve_track(p, sequence_id, track, TrackKind::Video, &mut created_tracks)?
        .ok_or_else(|| invalid("no track to place the scene on"))?;
    clear_range(p, &[destination], start, start + duration)?;
    let clip = Clip::placed(
        name,
        start,
        duration,
        None,
        ClipSource::Scene {
            scene_id,
            source_start: 0,
        },
    );
    let id = clip.id;
    insert_sorted(p.track_mut(destination).expect("checked"), clip);
    Ok((id, created_tracks))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn insert_media(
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
        (None, None) => still_frames(rate),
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
    // What the file was shot in, read before the bin is borrowed again: where the
    // transform a picture clip is laid in with starts.
    let source = media.source_encoding();

    let mut destinations = Vec::new();
    let mut created_tracks = Vec::new();
    for (present, choice, kind) in streams {
        if choice != TrackChoice::Skip && !present {
            return Err(invalid("media has no such stream to place"));
        }
        let resolved = resolve_track(p, sequence_id, choice, kind, &mut created_tracks)?;
        destinations.extend(resolved);
    }
    if destinations.is_empty() {
        return Err(invalid("no stream of this media is being placed"));
    }

    let link = (destinations.len() > 1).then(LinkId::new);
    let mut created = Vec::new();
    // A picture clip is laid in converted, the way a grade is laid out in Resolve: a
    // transform from what it was shot in to where it is graded, and one out to the
    // delivery. Colour nodes are read against the sequence's timeline colour space, so
    // a sequence that has none is given the default one as its first picture arrives.
    let chain = crate::color::starting_chain(source);
    let converts = crate::color::needs_timeline_color(&chain);
    let pictures = destinations.iter().any(|id| {
        p.track(*id)
            .is_some_and(|track| track.kind == TrackKind::Video)
    });
    if pictures && converts {
        let sequence = p.sequence_mut(sequence_id).expect("checked");
        if sequence.timeline_color.is_none() {
            sequence.timeline_color = Some(crate::color_management::TimelineColor::default());
        }
    }
    // One call for every target track, so a linked clip underneath is overwritten whole.
    clear_range(p, &destinations, start, start + duration)?;
    for track_id in destinations {
        let picture = p
            .track(track_id)
            .is_some_and(|track| track.kind == TrackKind::Video);
        let mut clip = Clip::placed(
            name.clone(),
            start,
            duration,
            link,
            ClipSource::Media {
                media_id,
                source_start,
            },
        );
        if picture {
            // Each clip gets its own nodes: a chain is edited one clip at a time, so
            // two clips of the same file never share an id.
            clip.color_nodes = crate::color::starting_chain(source);
        }
        created.push(clip.id);
        insert_sorted(p.track_mut(track_id).expect("checked"), clip);
    }
    Ok((created, created_tracks))
}

pub(super) fn move_clip(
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

pub(super) fn trim_clip(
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
        // A scene has no length of its own, so it can run on as a still does.
        let media_frames = match clip.source.media_id() {
            Some(id) => p
                .media(id)
                .ok_or_else(|| not_found("media", id))?
                .frames_at(rate),
            None => None,
        };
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
                let media_end = media_frames.map_or(Frame::MAX, |total| {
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
        ClipEdge::Start => trim_head(clip, target),
        ClipEdge::End => trim_tail(clip, target - clip.start),
    });
    // Trimming never reorders clips, so tracks stay sorted.
    Ok(())
}

/// Move a clip's first frame to `target`, reading earlier or later in its media so
/// that every frame it keeps stays where it was on the timeline.
pub(super) fn trim_head(clip: &mut Clip, target: Frame) {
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

/// Make a clip `length` frames long by moving its last frame.
pub(super) fn trim_tail(clip: &mut Clip, length: Frame) {
    if length < clip.duration {
        clip.keyframes = clip.keyframes_within(0, length);
        (clip.speed, clip.ramp) = clip.retimed_within(0, length);
    }
    clip.duration = length;
}

pub(super) fn split_clips(
    p: &mut Project,
    clip_ids: &[ClipId],
    at: Frame,
) -> Result<Vec<ClipId>, EditError> {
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
        right.transition_in = None;
        left.fade_out = 0;
        left.duration = cut;
        created.push(right.id);
        let track = p.track_mut(track_id).expect("exists");
        insert_sorted(track, left);
        insert_sorted(track, right);
    }
    Ok(created)
}

/// Take clips off the timeline. A clip linked to others takes them with it.
pub(super) fn delete(p: &mut Project, clip_ids: &[ClipId]) -> Result<(), EditError> {
    let ids = expand_groups(p, clip_ids)?;
    ensure_clips_unlocked(p, &ids)?;
    for id in ids {
        remove_clip(p, id);
    }
    Ok(())
}
