//! What an edit actually did, including the parts nobody asked for.
//!
//! `EditReport` says what a command created, which is what the interface needs to select
//! the new thing. It is not what a caller driving the document needs, because several
//! commands change clips they were never given.
//!
//! Placing a clip clears the room it needs: whatever was under it is trimmed, split or
//! removed. Moving one does the same where it lands. Removing a track takes its clips.
//! And a link whose other half has gone is dissolved. A caller told only "one clip
//! created" after an insert that removed three has a picture of the document that is
//! quietly wrong, and every later decision is made against that picture.
//!
//! None of these types is exported to TypeScript. They describe an answer to a program
//! in another process, not state the window holds: the window gets a `Snapshot`. A
//! binding nothing imports is a binding free to drift, and these fields are now left
//! out when they are empty, which a generated type cannot say.
//!
//! So this compares the document before and after instead of asking the command what it
//! meant to do. It needs no change to the core, it cannot be out of date with respect
//! to the edit, and it is the same answer whatever command produced it.

use serde::Serialize;
use std::collections::BTreeMap;
use studio_core::ids::{ClipId, TrackId};
use studio_core::model::{Clip, Project};
use studio_core::select;
use studio_core::time::Frame;

/// Enough of a clip to say which one, including for one that is no longer there to look
/// up.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipNote {
    pub id: ClipId,
    /// How to name the clip in a command, as in `V1#3`, as the document stands after
    /// the edit. Absent for a clip that is gone, which nothing can name any more.
    pub address: Option<String>,
    pub name: String,
    pub track_id: TrackId,
    /// The track by the name a command can use for it, such as `V1`.
    pub track: String,
    pub start: Frame,
    pub duration: Frame,
}

impl ClipNote {
    /// `project` is the document the clip is in: the one after the edit for a clip
    /// that is still there, the one before for a clip that is not.
    fn of(project: &Project, track: TrackId, clip: &Clip, still_there: bool) -> Self {
        let sequence = project.sequence_of_track(track);
        Self {
            id: clip.id,
            address: sequence
                .filter(|_| still_there)
                .and_then(|s| select::clip_address(s, clip.id)),
            name: clip.name.clone(),
            track_id: track,
            track: sequence
                .and_then(|s| select::track_address(s, track))
                .unwrap_or_else(|| track.to_string()),
            start: clip.start,
            duration: clip.duration,
        }
    }
}

/// How a clip that is still there differs from how it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    /// Starts somewhere else.
    Moved,
    /// A different length, so an edge was trimmed.
    Trimmed,
    /// Reads its media from somewhere else.
    Reslipped,
    /// On another track.
    Retracked,
    Renamed,
    /// Turned on or off.
    Toggled,
    /// Moved, scaled, turned, made more or less opaque, or blended differently.
    Transformed,
    /// Plays faster or slower.
    Retimed,
    /// Fades in or out differently.
    Faded,
    /// Louder or quieter.
    Leveled,
    /// Has an effect it did not have, has lost one, or has one set differently.
    Affected,
    /// No longer tied to the clip it moved with. Worth its own name because nothing
    /// undoes it except undo.
    Unlinked,
    /// Tied to a clip it was not tied to before.
    Linked,
}

/// A clip that is still there, and what is different about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipChange {
    pub clip: ClipNote,
    pub changes: Vec<Change>,
}

/// A 3D scene that is still there, and which of its parts differ.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneChange {
    /// By the name a command can use for it, as the document stands after the edit.
    pub scene: String,
    /// Any of `renamed`, `nodes` and `script`.
    pub changed: Vec<&'static str>,
}

/// What an edit did.
///
/// Every field is left out when it has nothing to say. A move reports one changed clip
/// and nothing else, rather than that one clip and eight empty lists: a caller pays for
/// every field of every answer, and "no media was added" is not news. What is absent is
/// what did not happen.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips_created: Vec<ClipNote>,
    /// Clips that are gone, named here because they cannot be looked up any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips_removed: Vec<ClipNote>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips_changed: Vec<ClipChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tracks_created: Vec<TrackId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tracks_removed: Vec<TrackId>,
    #[serde(skip_serializing_if = "is_zero")]
    pub media_added: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub media_removed: usize,
    /// Scenes added or removed, by name, since a scene is named that way in a command.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenes_added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenes_removed: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenes_changed: Vec<SceneChange>,
    #[serde(skip_serializing_if = "is_zero")]
    pub sequences_added: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub sequences_removed: usize,
    /// How many clips each list above leaves out, when it was too long to give whole.
    #[serde(skip_serializing_if = "Unlisted::is_none")]
    pub more: Unlisted,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Clips a delta counted and did not name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unlisted {
    pub clips_created: usize,
    pub clips_removed: usize,
    pub clips_changed: usize,
}

impl Unlisted {
    fn is_none(&self) -> bool {
        self == &Self::default()
    }
}

/// The most clips one list of a delta names. Past it the list is cut and says how
/// many more there were: an edit that removes a track of four hundred clips is
/// described well enough by the first few and a count.
pub const MAX_LISTED: usize = 40;

impl Delta {
    /// The same delta, with each list cut to [`MAX_LISTED`] and the rest counted.
    pub fn capped(mut self) -> Self {
        let cut = |len: usize| len.saturating_sub(MAX_LISTED);
        self.more = Unlisted {
            clips_created: cut(self.clips_created.len()),
            clips_removed: cut(self.clips_removed.len()),
            clips_changed: cut(self.clips_changed.len()),
        };
        self.clips_created.truncate(MAX_LISTED);
        self.clips_removed.truncate(MAX_LISTED);
        self.clips_changed.truncate(MAX_LISTED);
        self
    }

    /// Whether anything happened at all. A command that changes nothing is not recorded
    /// in history, and this says the same thing to a caller.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// Whether the edit reached past what it was given: clips removed or changed that
    /// the caller did not name. The caller knows what it asked for, so it can tell.
    pub fn touched_beyond(&self, named: &[ClipId]) -> bool {
        self.clips_removed.iter().any(|c| !named.contains(&c.id))
            || self
                .clips_changed
                .iter()
                .any(|c| !named.contains(&c.clip.id))
    }
}

fn clips_of(project: &Project) -> BTreeMap<ClipId, (TrackId, Clip)> {
    project
        .all_clips()
        .map(|(track, clip)| (clip.id, (track.id, clip.clone())))
        .collect()
}

/// What changed between two states of the document.
pub fn delta(before: &Project, after: &Project) -> Delta {
    let was = clips_of(before);
    let now = clips_of(after);

    let mut out = Delta {
        clips_created: now
            .iter()
            .filter(|(id, _)| !was.contains_key(*id))
            .map(|(_, (track, clip))| ClipNote::of(after, *track, clip, true))
            .collect(),
        clips_removed: was
            .iter()
            .filter(|(id, _)| !now.contains_key(*id))
            .map(|(_, (track, clip))| ClipNote::of(before, *track, clip, false))
            .collect(),
        ..Delta::default()
    };

    for (id, (track, clip)) in &now {
        let Some((was_track, old)) = was.get(id) else {
            continue;
        };
        let mut changes = Vec::new();
        if old.start != clip.start {
            changes.push(Change::Moved);
        }
        if old.duration != clip.duration {
            changes.push(Change::Trimmed);
        }
        if old.source.source_start() != clip.source.source_start() {
            changes.push(Change::Reslipped);
        }
        if was_track != track {
            changes.push(Change::Retracked);
        }
        if old.name != clip.name {
            changes.push(Change::Renamed);
        }
        if old.enabled != clip.enabled {
            changes.push(Change::Toggled);
        }
        if old.transform != clip.transform
            || old.blend != clip.blend
            || old.keyframes != clip.keyframes
        {
            changes.push(Change::Transformed);
        }
        if old.speed != clip.speed || old.ramp != clip.ramp {
            changes.push(Change::Retimed);
        }
        if (old.fade_in, old.fade_out, old.transition_in)
            != (clip.fade_in, clip.fade_out, clip.transition_in)
        {
            changes.push(Change::Faded);
        }
        if old.gain != clip.gain {
            changes.push(Change::Leveled);
        }
        if old.effects != clip.effects || old.color_nodes != clip.color_nodes {
            changes.push(Change::Affected);
        }
        match (old.link, clip.link) {
            (Some(_), None) => changes.push(Change::Unlinked),
            (None, Some(_)) => changes.push(Change::Linked),
            _ => {}
        }
        if !changes.is_empty() {
            out.clips_changed.push(ClipChange {
                clip: ClipNote::of(after, *track, clip, true),
                changes,
            });
        }
    }

    let track_ids =
        |project: &Project| -> Vec<TrackId> { project.tracks().map(|t| t.id).collect() };
    let (was_tracks, now_tracks) = (track_ids(before), track_ids(after));
    out.tracks_created = now_tracks
        .iter()
        .filter(|id| !was_tracks.contains(id))
        .copied()
        .collect();
    out.tracks_removed = was_tracks
        .iter()
        .filter(|id| !now_tracks.contains(id))
        .copied()
        .collect();

    scenes_between(before, after, &mut out);

    out.media_added = after.media.len().saturating_sub(before.media.len());
    out.media_removed = before.media.len().saturating_sub(after.media.len());
    out.sequences_added = after.sequences.len().saturating_sub(before.sequences.len());
    out.sequences_removed = before.sequences.len().saturating_sub(after.sequences.len());

    out
}

/// Which scenes came, went or were changed, matched by id so a rename is not a removal
/// and an addition.
fn scenes_between(before: &Project, after: &Project, out: &mut Delta) {
    for scene in &after.scenes {
        let Some(old) = before.scene(scene.id) else {
            out.scenes_added.push(scene.name.clone());
            continue;
        };
        let changed: Vec<&'static str> = [
            (old.name != scene.name, "renamed"),
            (old.nodes != scene.nodes, "nodes"),
            (old.script != scene.script, "script"),
            (old.background != scene.background, "background"),
        ]
        .into_iter()
        .filter_map(|(differs, word)| differs.then_some(word))
        .collect();
        if !changed.is_empty() {
            out.scenes_changed.push(SceneChange {
                scene: scene.name.clone(),
                changed,
            });
        }
    }
    out.scenes_removed = before
        .scenes
        .iter()
        .filter(|s| after.scene(s.id).is_none())
        .map(|s| s.name.clone())
        .collect();
}

impl Change {
    fn word(self) -> &'static str {
        match self {
            Change::Moved => "moved",
            Change::Trimmed => "trimmed",
            Change::Reslipped => "reslipped",
            Change::Retracked => "moved track",
            Change::Renamed => "renamed",
            Change::Toggled => "toggled",
            Change::Transformed => "transformed",
            Change::Retimed => "retimed",
            Change::Faded => "faded",
            Change::Leveled => "levelled",
            Change::Affected => "effects changed",
            Change::Unlinked => "unlinked",
            Change::Linked => "linked",
        }
    }
}

impl ClipNote {
    /// The clip as a caller would name it, with where it now sits.
    fn said(&self) -> String {
        let where_ = format!("{}..{}", self.start, self.start + self.duration);
        match &self.address {
            Some(address) => format!("{address} {} {where_}", self.name),
            // Gone, so there is no address to give: say the track it was on instead.
            None => format!("{} on {} {where_}", self.name, self.track),
        }
    }
}

impl Delta {
    /// What the edit did, in one line each.
    ///
    /// The concise answer. Everything here is in the full one too; what is left out is
    /// the ids, which a caller that names clips the way the timeline does never needs,
    /// and the counts that are nought.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for clip in &self.clips_created {
            out.push(format!("created {}", clip.said()));
        }
        for clip in &self.clips_removed {
            out.push(format!("removed {}", clip.said()));
        }
        for change in &self.clips_changed {
            let what: Vec<&str> = change.changes.iter().map(|c| c.word()).collect();
            out.push(format!("{} {}", change.clip.said(), what.join(", ")));
        }
        for name in &self.scenes_added {
            out.push(format!("scene {name} added"));
        }
        for name in &self.scenes_removed {
            out.push(format!("scene {name} removed"));
        }
        for change in &self.scenes_changed {
            out.push(format!(
                "scene {} {}",
                change.scene,
                change.changed.join(", ")
            ));
        }
        for (count, what) in [
            (self.tracks_created.len(), "track added"),
            (self.tracks_removed.len(), "track removed"),
            (self.media_added, "asset added to the bin"),
            (self.media_removed, "asset removed from the bin"),
            (self.sequences_added, "sequence added"),
            (self.sequences_removed, "sequence removed"),
        ] {
            if count > 0 {
                out.push(format!(
                    "{count} {what}{}",
                    if count == 1 { "" } else { "s" }
                ));
            }
        }
        let more = self.more.clips_created + self.more.clips_removed + self.more.clips_changed;
        if more > 0 {
            out.push(format!(
                "and {more} more clips not listed; query.timeline shows the result"
            ));
        }
        out
    }
}
