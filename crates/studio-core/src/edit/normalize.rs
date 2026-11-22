//! What every edit tidies afterwards.
//!
//! Some of the document's invariants are not any one command's business: a link with
//! one clip left in it is nobody's edit, it is what is left after a delete, and a fade
//! longer than the clip it is on is what is left after a trim. `apply` runs these over
//! the whole document after the command, so a command can make a local change and
//! leave the consequences to one place that knows all of them.

use crate::ids::{LinkId, TrackId};
use crate::model::{Clip, Project};
use crate::time::Frame;
use std::collections::{HashMap, HashSet};

/// Links whose every member sits on a track in `cleared`. Members share `start`,
/// `duration` and source range, so one range cuts them all the same way.
pub(super) fn groups_cleared_whole(p: &Project, cleared: &HashSet<TrackId>) -> HashSet<LinkId> {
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

pub(super) fn dissolve_links(p: &mut Project, links: &HashSet<LinkId>) {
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
pub(super) fn normalize_links(p: &mut Project) {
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
pub(super) fn normalize_fades(p: &mut Project) {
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
            if clip.fade_in == 0 || !ends.contains(&clip.start) {
                clip.transition_in = None;
            }
            if let Some(transition) = &mut clip.transition_in {
                transition.cut = transition.cut.clamp(0, clip.fade_in);
            }
            normalize_keyframes(clip);
        }
    }
}

/// Keyframes that are inside the clip, in order, one to a frame, with the clip's own
/// transform equal to the first: what the edits above are meant to leave, made sure of
/// in one place so that none of them can leave a document that will not validate.
pub(super) fn normalize_keyframes(clip: &mut Clip) {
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
