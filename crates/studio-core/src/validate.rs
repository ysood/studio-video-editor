//! Document invariants. Every edit and every load runs [`Project::validate`]; a document
//! that fails is never committed or opened.

use crate::ids::{ClipId, LinkId, MediaId, SceneId};
use crate::model::{
    BlendMode, Clip, ClipSource, MediaAsset, MediaKind, Milli, Project, Sequence, TrackKind,
    Transform, MAX_GAIN, MAX_SPEED, MILLI, MIN_GAIN, MIN_SPEED, SCHEMA_VERSION,
};
use crate::time::Frame;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use ts_rs::TS;

pub const MAX_NAME_LEN: usize = 256;
pub const MAX_DIMENSION: u32 = 8192;
pub const SAMPLE_RATES: [u32; 3] = [44_100, 48_000, 96_000];
/// Largest size a clip may be scaled to, as a factor of the fitted picture. Generous:
/// a punch-in on 4K footage in an HD sequence is already several hundred percent.
pub const MAX_SCALE: Milli = 100 * MILLI;
/// Rotation is kept inside one turn, so two documents that show the same picture hold
/// the same numbers.
pub const MAX_ROTATION: Milli = 360 * MILLI;
/// How far off centre a clip may be pushed. A few frame widths, so a clip can sit fully
/// outside the frame (a slide-off, once there are keyframes) without the value running
/// away.
pub const MAX_OFFSET: Milli = 4 * MAX_DIMENSION as Milli * MILLI;

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "code",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ValidationError {
    #[error("schema version {found} is not {expected}")]
    SchemaVersion { found: u32, expected: u32 },
    #[error("duplicate id {id}")]
    DuplicateId { id: String },
    #[error("invalid sequence format: {reason}")]
    InvalidFormat { reason: String },
    #[error("name longer than {MAX_NAME_LEN} characters")]
    NameTooLong,
    #[error("clip {clip} has an invalid range")]
    InvalidRange { clip: ClipId },
    #[error("clips {first} and {second} overlap")]
    Overlap { first: ClipId, second: ClipId },
    #[error("clip {clip} references missing media {media}")]
    MissingMedia { clip: ClipId, media: MediaId },
    #[error("clip {clip} references missing scene {scene}")]
    MissingScene { clip: ClipId, scene: SceneId },
    #[error("scene {scene} is invalid: {reason}")]
    InvalidScene { scene: SceneId, reason: String },
    #[error("clip {clip} does not match its track kind")]
    KindMismatch { clip: ClipId },
    #[error("clip {clip} reads past the end of its media")]
    SourceOutOfRange { clip: ClipId },
    #[error("clip {clip} has an invalid transform")]
    InvalidTransform { clip: ClipId },
    #[error("clip {clip} has a speed, fade or level out of range")]
    InvalidTiming { clip: ClipId },
    #[error("clip {clip} has an effect it cannot have")]
    InvalidEffects { clip: ClipId },
    #[error("link {link} is inconsistent")]
    InvalidLink { link: LinkId },
    #[error("media {media} has no usable stream")]
    InvalidMedia { media: MediaId },
    #[error("a project needs at least one sequence")]
    NoSequences,
}

impl Project {
    /// Check every invariant in `docs/schema.md`. Returns the first violation found.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ValidationError::SchemaVersion {
                found: self.schema_version,
                expected: SCHEMA_VERSION,
            });
        }
        check_name(&self.name)?;
        // Every other check assumes a sequence exists, and so does first_sequence.
        if self.sequences.is_empty() {
            return Err(ValidationError::NoSequences);
        }
        self.validate_unique_ids()?;
        self.validate_media()?;
        self.validate_scenes()?;
        for sequence in &self.sequences {
            check_name(&sequence.name)?;
            validate_format(sequence)?;
            self.validate_tracks(sequence)?;
        }
        self.validate_links()
    }
    fn validate_unique_ids(&self) -> Result<(), ValidationError> {
        let mut seen = HashSet::new();
        let ids = std::iter::once(self.id.0)
            .chain(self.media.iter().map(|m| m.id.0))
            .chain(self.scenes.iter().map(|s| s.id.0))
            .chain(self.sequences.iter().map(|s| s.id.0))
            .chain(self.tracks().map(|t| t.id.0))
            .chain(self.all_clips().map(|(_, c)| c.id.0));
        for id in ids {
            if !seen.insert(id) {
                return Err(ValidationError::DuplicateId { id: id.to_string() });
            }
        }
        Ok(())
    }

    fn validate_scenes(&self) -> Result<(), ValidationError> {
        for scene in &self.scenes {
            check_name(&scene.name)?;
            for node in &scene.nodes {
                check_name(&node.name)?;
            }
            scene
                .check()
                .map_err(|reason| ValidationError::InvalidScene {
                    scene: scene.id,
                    reason: reason.into(),
                })?;
        }
        Ok(())
    }

    /// What a clip plays, checked against the bin or the scenes, and whether that can
    /// be shown on this kind of track. A scene has no media, so it answers `None`.
    fn validate_source(
        &self,
        clip: &Clip,
        kind: TrackKind,
    ) -> Result<Option<&MediaAsset>, ValidationError> {
        match clip.source {
            ClipSource::Media { media_id, .. } => {
                let media = self.media(media_id).ok_or(ValidationError::MissingMedia {
                    clip: clip.id,
                    media: media_id,
                })?;
                let kind_ok = match kind {
                    TrackKind::Video => media.has_video(),
                    TrackKind::Audio => media.has_audio(),
                };
                if kind_ok {
                    Ok(Some(media))
                } else {
                    Err(ValidationError::KindMismatch { clip: clip.id })
                }
            }
            ClipSource::Scene { scene_id, .. } => {
                if self.scene(scene_id).is_none() {
                    return Err(ValidationError::MissingScene {
                        clip: clip.id,
                        scene: scene_id,
                    });
                }
                // A scene has a picture and no sound.
                if kind != TrackKind::Video {
                    return Err(ValidationError::KindMismatch { clip: clip.id });
                }
                Ok(None)
            }
        }
    }

    fn validate_media(&self) -> Result<(), ValidationError> {
        for m in &self.media {
            check_name(&m.name)?;
            let usable = match m.kind {
                MediaKind::Video | MediaKind::Image => m.video.is_some(),
                MediaKind::Audio => m.audio.is_some() && m.video.is_none(),
            };
            let timed = m.kind == MediaKind::Image || m.duration_us.is_some_and(|d| d > 0);
            if !usable || !timed || m.path.is_empty() {
                return Err(ValidationError::InvalidMedia { media: m.id });
            }
        }
        Ok(())
    }

    fn validate_tracks(&self, sequence: &Sequence) -> Result<(), ValidationError> {
        let rate = sequence.format.frame_rate;
        for track in &sequence.tracks {
            check_name(&track.name)?;
            let mut previous_end: Option<(ClipId, Frame)> = None;
            for clip in &track.clips {
                check_name(&clip.name)?;
                if clip.start < 0 || clip.duration < 1 {
                    return Err(ValidationError::InvalidRange { clip: clip.id });
                }
                if let Some((prev_id, prev_end)) = previous_end {
                    if clip.start < prev_end {
                        return Err(ValidationError::Overlap {
                            first: prev_id,
                            second: clip.id,
                        });
                    }
                }
                previous_end = Some((clip.id, clip.end()));

                let media = self.validate_source(clip, track.kind)?;
                if clip.source.source_start() < 0 {
                    return Err(ValidationError::InvalidRange { clip: clip.id });
                }
                if !(MIN_SPEED..=MAX_SPEED).contains(&clip.speed)
                    || clip.ramp.abs() > crate::model::MAX_RAMP
                {
                    return Err(ValidationError::InvalidTiming { clip: clip.id });
                }
                if let Some(available) = media.and_then(|m| m.frames_at(rate)) {
                    if clip.source_end() > available {
                        return Err(ValidationError::SourceOutOfRange { clip: clip.id });
                    }
                }
                // A transform moves a picture, and an audio clip has none. Keeping the
                // field identity there means nothing silently carries a transform that
                // no backend would ever apply.
                if !keyframes_ok(clip, track.kind) {
                    return Err(ValidationError::InvalidTransform { clip: clip.id });
                }
                let transform_ok = match track.kind {
                    TrackKind::Video => in_range(clip.transform),
                    TrackKind::Audio => {
                        clip.transform.is_identity() && clip.blend == BlendMode::Normal
                    }
                };
                if !transform_ok {
                    return Err(ValidationError::InvalidTransform { clip: clip.id });
                }
                if !timing_ok(clip, track.kind) {
                    return Err(ValidationError::InvalidTiming { clip: clip.id });
                }
                let managed_node = crate::color::needs_timeline_color(&clip.color_nodes);
                if !effects_ok(clip, track.kind)
                    || (managed_node && sequence.timeline_color.is_none())
                {
                    return Err(ValidationError::InvalidEffects { clip: clip.id });
                }
            }
        }
        Ok(())
    }

    fn validate_links(&self) -> Result<(), ValidationError> {
        let mut groups: HashMap<LinkId, Vec<_>> = HashMap::new();
        for sequence in &self.sequences {
            for (track, clip) in sequence.clips() {
                if let Some(link) = clip.link {
                    groups
                        .entry(link)
                        .or_default()
                        .push((sequence.id, track.id, clip));
                }
            }
        }
        for (link, members) in groups {
            let (home, _, first) = members[0];
            let mut tracks = HashSet::new();
            // A group also has to live in one sequence: clips in different sequences
            // cannot move together, and their frames are counted at different rates.
            let consistent = members.len() >= 2
                && members.iter().all(|(sequence_id, track_id, c)| {
                    *sequence_id == home
                        && tracks.insert(*track_id)
                        && c.start == first.start
                        && c.duration == first.duration
                        && c.source == first.source
                        && c.speed == first.speed
                        && c.ramp == first.ramp
                });
            if !consistent {
                return Err(ValidationError::InvalidLink { link });
            }
        }
        Ok(())
    }
}

/// Format rules apply to each sequence on its own: every sequence carries its own
/// size and rate, and they do not have to agree.
fn validate_format(sequence: &Sequence) -> Result<(), ValidationError> {
    let f = &sequence.format;
    let fail = |reason: &str| {
        Err(ValidationError::InvalidFormat {
            reason: reason.into(),
        })
    };
    if !f.frame_rate.is_valid() || f.frame_rate.as_f64() > 240.0 {
        return fail("frame rate must be positive and at most 240");
    }
    // H.264 and ProRes 4:2:2 need even dimensions.
    if f.width == 0 || f.height == 0 || !f.width.is_multiple_of(2) || !f.height.is_multiple_of(2) {
        return fail("width and height must be positive and even");
    }
    if f.width > MAX_DIMENSION || f.height > MAX_DIMENSION {
        return fail("width and height must be at most 8192");
    }
    if !SAMPLE_RATES.contains(&f.sample_rate) {
        return fail("sample rate must be 44100, 48000 or 96000");
    }
    Ok(())
}

/// Transform values a backend can actually draw: a positive, bounded scale, an opacity
/// between nothing and opaque, rotation inside one turn, and offsets that stay near the
/// frame.
fn in_range(t: Transform) -> bool {
    let scale_ok = (1..=MAX_SCALE).contains(&t.scale.x) && (1..=MAX_SCALE).contains(&t.scale.y);
    let offsets_ok = [t.position.x, t.position.y, t.anchor.x, t.anchor.y]
        .iter()
        .all(|v| v.abs() <= MAX_OFFSET);
    scale_ok && offsets_ok && (0..=MILLI).contains(&t.opacity) && t.rotation.abs() <= MAX_ROTATION
}

/// Keyframes only on a picture, inside the clip, in order with one to a frame, each
/// in range, and the clip's own transform equal to the first.
///
/// Two more than a command will set, because a cut through a keyframed clip puts a
/// keyframe on each side of the cut and must not be refused for it.
fn keyframes_ok(clip: &Clip, kind: TrackKind) -> bool {
    let keys = &clip.keyframes;
    if keys.is_empty() {
        return true;
    }
    kind == TrackKind::Video
        && keys.len() <= crate::model::MAX_KEYFRAMES + 2
        && keys.windows(2).all(|pair| pair[0].at < pair[1].at)
        && keys
            .iter()
            .all(|k| (0..clip.duration).contains(&k.at) && in_range(k.transform))
        && keys[0].transform == clip.transform
        && colour_ok(clip)
}

/// A colour on every keyframe or on none, each in range, and when it is on the
/// keyframes no colour effect beside it to disagree with them.
fn colour_ok(clip: &Clip) -> bool {
    let keys = &clip.keyframes;
    let coloured = keys.iter().filter(|k| k.color.is_some()).count();
    if coloured == 0 {
        return true;
    }
    coloured == keys.len()
        && keys
            .iter()
            .all(|k| k.color.is_some_and(|g| g.clamped() == g))
        && clip.effect(crate::effect::EffectKind::Color).is_none()
}

/// Fades that fit inside the clip, and a level that is in range and only on sound.
fn timing_ok(clip: &Clip, kind: TrackKind) -> bool {
    // Checked, because a file can claim any number: two fades that overflow when added
    // must read as too long, not wrap round to something that fits.
    // A transition is a kind of fade in, so it cannot be there without one, and its cut
    // is somewhere in it. Whether a clip
    // still ends where this one begins is kept true by the edits, not checked here.
    let dissolve_ok = clip
        .transition_in
        .is_none_or(|t| clip.fade_in > 0 && (0..=clip.fade_in).contains(&t.cut));
    let fades_ok = dissolve_ok
        && clip.fade_in >= 0
        && clip.fade_out >= 0
        && clip
            .fade_in
            .checked_add(clip.fade_out)
            .is_some_and(|both| both <= clip.duration);
    let gain_ok = match kind {
        TrackKind::Audio => (MIN_GAIN..=MAX_GAIN).contains(&clip.gain),
        // A picture has no level. Kept at zero for the reason an audio clip's
        // transform is kept at identity: nothing would ever apply it.
        TrackKind::Video => clip.gain == 0,
    };
    fades_ok && gain_ok
}

/// At most one effect of each kind, in the order they apply, each in range and each
/// of the kind its track takes.
fn effects_ok(clip: &Clip, kind: TrackKind) -> bool {
    let kinds: Vec<_> = clip.effects.iter().map(|e| e.kind()).collect();
    let ordered = kinds.windows(2).all(|pair| pair[0] < pair[1]);
    let right_kind = kinds
        .iter()
        .all(|k| k.is_audio() == (kind == TrackKind::Audio));
    (kind == TrackKind::Video || clip.color_nodes.is_empty())
        && crate::color::validate_chain(&clip.color_nodes).is_ok()
        && ordered
        && right_kind
        && clip.effects.iter().all(|e| e.is_valid() && !e.is_neutral())
}

fn check_name(name: &str) -> Result<(), ValidationError> {
    if name.chars().count() > MAX_NAME_LEN {
        Err(ValidationError::NameTooLong)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Clip, Offset, Scale, Sequence, SequenceFormat, Transform};
    use crate::testing::{media_with_av, project_with, still_image};

    fn clip_on(project: &mut Project, track_index: usize, start: Frame, duration: Frame) -> ClipId {
        let media_id = project.media[0].id;
        let clip = Clip::placed(
            "c",
            start,
            duration,
            None,
            ClipSource::Media {
                media_id,
                source_start: 0,
            },
        );
        let id = clip.id;
        let clips = &mut project.first_sequence_mut().tracks[track_index].clips;
        clips.push(clip);
        clips.sort_by_key(|c| c.start);
        id
    }

    /// A project with one scene and one clip on V1 that plays it.
    fn project_with_scene_clip() -> (Project, ClipId) {
        let mut p = project_with(vec![]);
        let scene = crate::scene::Scene::new("Scene 1");
        let clip = Clip::placed(
            "3D",
            0,
            48,
            None,
            ClipSource::Scene {
                scene_id: scene.id,
                source_start: 0,
            },
        );
        let id = clip.id;
        p.scenes.push(scene);
        p.first_sequence_mut().tracks[0].clips.push(clip);
        (p, id)
    }

    fn invalid_scene(p: &Project) -> bool {
        matches!(p.validate(), Err(ValidationError::InvalidScene { .. }))
    }

    #[test]
    fn a_scene_clip_of_any_length_is_valid() {
        let (mut p, _) = project_with_scene_clip();
        p.validate().unwrap();
        p.first_sequence_mut().tracks[0].clips[0].duration = 1_000_000;
        p.validate().unwrap();
    }

    #[test]
    fn rejects_a_scene_clip_naming_a_missing_scene() {
        let (mut p, id) = project_with_scene_clip();
        p.scenes.clear();
        assert!(matches!(
            p.validate(),
            Err(ValidationError::MissingScene { clip, .. }) if clip == id
        ));
    }

    #[test]
    fn rejects_a_scene_clip_on_an_audio_track() {
        let (mut p, _) = project_with_scene_clip();
        let clip = p.first_sequence_mut().tracks[0].clips.remove(0);
        p.first_sequence_mut().tracks[1].clips.push(clip);
        assert!(matches!(
            p.validate(),
            Err(ValidationError::KindMismatch { .. })
        ));
    }

    #[test]
    fn rejects_a_scene_clip_with_a_negative_source_start() {
        let (mut p, _) = project_with_scene_clip();
        let clip = &mut p.first_sequence_mut().tracks[0].clips[0];
        clip.source = clip.source.with_source_start(-1);
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidRange { .. })
        ));
    }

    #[test]
    fn rejects_two_scenes_with_one_id() {
        let (mut p, _) = project_with_scene_clip();
        let twin = p.scenes[0].clone();
        p.scenes.push(twin);
        assert!(matches!(
            p.validate(),
            Err(ValidationError::DuplicateId { .. })
        ));
    }

    #[test]
    fn rejects_two_nodes_with_one_id_in_a_scene() {
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[1].id = p.scenes[0].nodes[0].id;
        assert!(invalid_scene(&p));
    }

    #[test]
    fn rejects_a_scene_or_node_name_that_is_too_long() {
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[0].name = "n".repeat(MAX_NAME_LEN + 1);
        assert!(matches!(p.validate(), Err(ValidationError::NameTooLong)));
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].name = "n".repeat(MAX_NAME_LEN + 1);
        assert!(matches!(p.validate(), Err(ValidationError::NameTooLong)));
    }

    #[test]
    fn rejects_too_many_nodes() {
        use crate::scene::{NodeKind, SceneNode, Transform3, MAX_NODES};
        let (mut p, _) = project_with_scene_clip();
        while p.scenes[0].nodes.len() <= MAX_NODES {
            p.scenes[0]
                .nodes
                .push(SceneNode::new("n", NodeKind::Empty, Transform3::IDENTITY));
        }
        assert!(invalid_scene(&p));
    }

    #[test]
    fn rejects_a_script_over_the_limit_and_accepts_one_at_it() {
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].script = "x".repeat(crate::scene::MAX_SCRIPT_BYTES);
        p.validate().unwrap();
        p.scenes[0].script.push('x');
        assert!(invalid_scene(&p));
    }

    #[test]
    fn rejects_a_node_with_a_scale_of_zero() {
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[0].transform.scale.y = 0;
        assert!(invalid_scene(&p));
    }

    #[test]
    fn rejects_a_field_of_view_out_of_range() {
        use crate::scene::NodeKind;
        for fov in [0, 999, 180_000] {
            let (mut p, _) = project_with_scene_clip();
            p.scenes[0].nodes[1].kind = NodeKind::Camera { fov };
            assert!(invalid_scene(&p), "{fov}");
        }
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[1].kind = NodeKind::Camera { fov: 179_000 };
        p.validate().unwrap();
    }

    #[test]
    fn rejects_a_light_intensity_out_of_range() {
        use crate::scene::{LightKind, NodeKind};
        for intensity in [-1, 100_001] {
            let (mut p, _) = project_with_scene_clip();
            p.scenes[0].nodes[2].kind = NodeKind::Light {
                light: LightKind::Point,
                intensity,
            };
            assert!(invalid_scene(&p), "{intensity}");
        }
    }

    #[test]
    fn rejects_node_keyframes_out_of_order_twice_on_a_frame_or_before_the_start() {
        use crate::scene::{NodeKeyframe, Transform3};
        let key = |at| NodeKeyframe {
            at,
            transform: Transform3::IDENTITY,
        };
        for keys in [vec![key(5), key(2)], vec![key(2), key(2)], vec![key(-1)]] {
            let (mut p, _) = project_with_scene_clip();
            p.scenes[0].nodes[0].keyframes = keys;
            assert!(invalid_scene(&p));
        }
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[0].keyframes = vec![key(0), key(2)];
        p.validate().unwrap();
    }

    #[test]
    fn rejects_too_many_node_keyframes() {
        use crate::scene::{NodeKeyframe, Transform3, MAX_NODE_KEYFRAMES};
        let (mut p, _) = project_with_scene_clip();
        p.scenes[0].nodes[0].keyframes = (0..=MAX_NODE_KEYFRAMES as i64)
            .map(|at| NodeKeyframe {
                at,
                transform: Transform3::IDENTITY,
            })
            .collect();
        assert!(invalid_scene(&p));
    }

    #[test]
    fn rejects_a_node_keyframe_with_a_scale_of_zero() {
        use crate::scene::{NodeKeyframe, Transform3};
        let (mut p, _) = project_with_scene_clip();
        let mut transform = Transform3::IDENTITY;
        transform.scale.x = 0;
        p.scenes[0].nodes[0].keyframes = vec![NodeKeyframe { at: 0, transform }];
        assert!(invalid_scene(&p));
    }

    #[test]
    fn new_project_is_valid() {
        Project::new("Untitled", SequenceFormat::default())
            .validate()
            .unwrap();
    }

    #[test]
    fn rejects_overlapping_clips() {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 48);
        clip_on(&mut p, 0, 24, 48);
        assert!(matches!(p.validate(), Err(ValidationError::Overlap { .. })));
    }

    #[test]
    fn rejects_clip_past_media_end() {
        let mut p = project_with(vec![media_with_av(2)]);
        clip_on(&mut p, 0, 0, 49); // 2 s at 24 fps is 48 frames
        assert!(matches!(
            p.validate(),
            Err(ValidationError::SourceOutOfRange { .. })
        ));
    }

    #[test]
    fn rejects_odd_dimensions() {
        let mut p = project_with(vec![]);
        p.first_sequence_mut().format.width = 1921;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidFormat { .. })
        ));
    }

    #[test]
    fn rejects_a_project_with_no_sequences() {
        let mut p = project_with(vec![]);
        p.sequences.clear();
        assert!(matches!(p.validate(), Err(ValidationError::NoSequences)));
    }

    #[test]
    fn rejects_a_link_that_spans_two_sequences() {
        // Clips in different sequences cannot move together, and their frames are
        // counted at each sequence's own rate, so a link across them is meaningless.
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        let link = LinkId::new();
        p.first_sequence_mut().tracks[0].clips[0].link = Some(link);

        let format = p.first_sequence().format;
        let mut second = Sequence::new("Sequence 2", format);
        let mut clip = p.first_sequence().tracks[0].clips[0].clone();
        clip.id = crate::ids::ClipId::new();
        clip.link = Some(link);
        second.tracks[0].clips.push(clip);
        p.sequences.push(second);

        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidLink { .. })
        ));
    }

    #[test]
    fn accepts_two_sequences_with_different_formats() {
        let mut p = project_with(vec![]);
        let mut other = p.first_sequence().format;
        other.frame_rate = crate::time::Rational::new(25, 1);
        p.sequences.push(Sequence::new("Sequence 2", other));
        assert!(p.validate().is_ok());
    }

    #[test]
    fn rejects_singleton_link() {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        p.first_sequence_mut().tracks[0].clips[0].link = Some(LinkId::new());
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidLink { .. })
        ));
    }

    #[test]
    fn rejects_audio_only_media_on_video_track() {
        let mut audio = media_with_av(10);
        audio.video = None;
        audio.kind = MediaKind::Audio;
        let mut p = project_with(vec![audio]);
        clip_on(&mut p, 0, 0, 24);
        assert!(matches!(
            p.validate(),
            Err(ValidationError::KindMismatch { .. })
        ));
    }

    #[test]
    fn rejects_a_scale_of_zero() {
        // Nothing can draw it, and FFmpeg's scale filter needs a positive size.
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        p.first_sequence_mut().tracks[0].clips[0].transform.scale.x = 0;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidTransform { .. })
        ));
    }

    #[test]
    fn rejects_opacity_above_opaque() {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        p.first_sequence_mut().tracks[0].clips[0].transform.opacity = MILLI + 1;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidTransform { .. })
        ));
    }

    #[test]
    fn rejects_rotation_beyond_one_turn() {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        p.first_sequence_mut().tracks[0].clips[0].transform.rotation = MAX_ROTATION + 1;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidTransform { .. })
        ));
    }

    #[test]
    fn rejects_a_transform_on_an_audio_clip() {
        // The audio track is index 1 in a new sequence.
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 1, 0, 24);
        p.first_sequence_mut().tracks[1].clips[0].transform.opacity = MILLI / 2;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidTransform { .. })
        ));
    }

    #[test]
    fn accepts_a_transform_within_range() {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, 0, 0, 24);
        p.first_sequence_mut().tracks[0].clips[0].transform = Transform {
            position: Offset {
                x: -120_500,
                y: 4_000,
            },
            scale: Scale { x: 500, y: 500 },
            rotation: -90 * MILLI,
            anchor: Offset { x: 0, y: 250 },
            opacity: 750,
        };
        p.validate().unwrap();
    }

    // ---- speed, fades, level and effects ----

    use crate::effect::{Effect, Rgb};

    const VIDEO: usize = 0;
    const AUDIO: usize = 1;

    /// A project with one clip of 24 frames on the track at `track_index`.
    fn with_clip(track_index: usize) -> Project {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, track_index, 0, 24);
        p
    }

    fn only_clip(p: &mut Project, track_index: usize) -> &mut Clip {
        &mut p.first_sequence_mut().tracks[track_index].clips[0]
    }

    fn assert_timing_rejected(p: &Project) {
        assert!(
            matches!(p.validate(), Err(ValidationError::InvalidTiming { .. })),
            "{:?}",
            p.validate()
        );
    }

    fn assert_effects_rejected(p: &Project) {
        assert!(
            matches!(p.validate(), Err(ValidationError::InvalidEffects { .. })),
            "{:?}",
            p.validate()
        );
    }

    fn blur(radius: Milli) -> Effect {
        Effect::Blur { radius }
    }

    #[test]
    fn a_clip_with_nothing_done_to_it_is_valid() {
        with_clip(VIDEO).validate().unwrap();
        with_clip(AUDIO).validate().unwrap();
    }

    #[test]
    fn rejects_a_speed_outside_a_tenth_to_sixteen_times() {
        for speed in [0, -1000, MIN_SPEED - 1, MAX_SPEED + 1, i32::MAX] {
            let mut p = with_clip(VIDEO);
            only_clip(&mut p, VIDEO).speed = speed;
            assert_timing_rejected(&p);
        }
    }

    #[test]
    fn accepts_the_speeds_at_both_ends_of_the_range() {
        for speed in [MIN_SPEED, MILLI, MAX_SPEED] {
            let mut p = with_clip(VIDEO);
            let clip = only_clip(&mut p, VIDEO);
            // Ten frames at 16x read 160 of the 240 the media has.
            clip.duration = 10;
            clip.speed = speed;
            p.validate().unwrap_or_else(|e| panic!("{speed}: {e}"));
        }
    }

    #[test]
    fn rejects_fades_that_together_exceed_the_clip() {
        for (fade_in, fade_out) in [(25, 0), (0, 25), (13, 12), (24, 1)] {
            let mut p = with_clip(VIDEO);
            let clip = only_clip(&mut p, VIDEO);
            clip.fade_in = fade_in;
            clip.fade_out = fade_out;
            assert_timing_rejected(&p);
        }
    }

    #[test]
    fn rejects_a_negative_fade() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).fade_in = -1;
        assert_timing_rejected(&p);
        // Not rescued by a long fade out that makes the sum fit.
        let mut p = with_clip(AUDIO);
        let clip = only_clip(&mut p, AUDIO);
        clip.fade_in = -5;
        clip.fade_out = 10;
        assert_timing_rejected(&p);
    }

    #[test]
    fn accepts_fades_that_exactly_fill_the_clip() {
        let mut p = with_clip(VIDEO);
        let clip = only_clip(&mut p, VIDEO);
        clip.fade_in = 12;
        clip.fade_out = 12;
        p.validate().unwrap();
    }

    #[test]
    fn rejects_a_level_on_a_video_clip() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).gain = 1;
        assert_timing_rejected(&p);
    }

    #[test]
    fn rejects_a_level_outside_the_range_on_an_audio_clip() {
        for gain in [MIN_GAIN - 1, MAX_GAIN + 1] {
            let mut p = with_clip(AUDIO);
            only_clip(&mut p, AUDIO).gain = gain;
            assert_timing_rejected(&p);
        }
    }

    #[test]
    fn accepts_the_levels_at_both_ends_of_the_range() {
        for gain in [MIN_GAIN, 0, MAX_GAIN] {
            let mut p = with_clip(AUDIO);
            only_clip(&mut p, AUDIO).gain = gain;
            p.validate().unwrap();
        }
    }

    #[test]
    fn rejects_effects_out_of_the_order_they_apply_in() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).effects = vec![blur(1000), Effect::Deinterlace];
        assert_effects_rejected(&p);
        only_clip(&mut p, VIDEO).effects = vec![Effect::Deinterlace, blur(1000)];
        p.validate().unwrap();
    }

    #[test]
    fn rejects_two_effects_of_one_kind() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).effects = vec![blur(1000), blur(2000)];
        assert_effects_rejected(&p);
    }

    #[test]
    fn rejects_an_effect_that_changes_nothing() {
        for neutral in [
            blur(0),
            Effect::Sharpen { amount: 0 },
            Effect::Denoise { strength: 0 },
            Effect::Color {
                brightness: 0,
                contrast: MILLI,
                saturation: MILLI,
                gamma: MILLI,
            },
        ] {
            let mut p = with_clip(VIDEO);
            only_clip(&mut p, VIDEO).effects = vec![neutral.clone()];
            assert_effects_rejected(&p);
        }
        let mut p = with_clip(AUDIO);
        only_clip(&mut p, AUDIO).effects = vec![Effect::Pan { balance: 0 }];
        assert_effects_rejected(&p);
    }

    #[test]
    fn rejects_a_sound_effect_on_a_picture_and_a_picture_effect_on_a_sound() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).effects = vec![Effect::Pan { balance: 200 }];
        assert_effects_rejected(&p);
        let mut p = with_clip(AUDIO);
        only_clip(&mut p, AUDIO).effects = vec![blur(1000)];
        assert_effects_rejected(&p);
    }

    #[test]
    fn rejects_an_effect_with_a_number_out_of_range_or_a_path_unsafe_in_a_filter() {
        for bad in [
            blur(MILLI * 1000),
            Effect::Sharpen { amount: -1 },
            Effect::ChromaKey {
                color: Rgb { r: 0, g: 255, b: 0 },
                similarity: 5,
                blend: 0,
            },
            Effect::Lut {
                path: "relative.cube".into(),
            },
            Effect::Lut {
                path: "/luts/a,b.cube".into(),
            },
        ] {
            let mut p = with_clip(VIDEO);
            only_clip(&mut p, VIDEO).effects = vec![bad.clone()];
            assert_effects_rejected(&p);
        }
        let mut p = with_clip(AUDIO);
        only_clip(&mut p, AUDIO).effects = vec![Effect::Loudness { target_lufs: 0 }];
        assert_effects_rejected(&p);
    }

    #[test]
    fn accepts_a_full_valid_set_of_effects_in_order() {
        let mut p = with_clip(VIDEO);
        only_clip(&mut p, VIDEO).effects = vec![
            Effect::Deinterlace,
            Effect::Denoise { strength: 500 },
            Effect::Stabilize,
            Effect::Color {
                brightness: 100,
                contrast: MILLI,
                saturation: MILLI,
                gamma: MILLI,
            },
            Effect::Lut {
                path: "/luts/look.cube".into(),
            },
            blur(2000),
            Effect::Sharpen { amount: 1000 },
            Effect::ChromaKey {
                color: Rgb { r: 0, g: 255, b: 0 },
                similarity: 300,
                blend: 100,
            },
        ];
        p.validate().unwrap();
        let mut p = with_clip(AUDIO);
        only_clip(&mut p, AUDIO).effects = vec![
            Effect::Pan { balance: -300 },
            Effect::Loudness {
                target_lufs: -14_000,
            },
        ];
        p.validate().unwrap();
    }

    /// A linked picture and sound, both 24 frames from source 0.
    fn linked_pair() -> Project {
        let mut p = project_with(vec![media_with_av(10)]);
        clip_on(&mut p, VIDEO, 0, 24);
        clip_on(&mut p, AUDIO, 0, 24);
        let link = LinkId::new();
        only_clip(&mut p, VIDEO).link = Some(link);
        only_clip(&mut p, AUDIO).link = Some(link);
        p
    }

    #[test]
    fn rejects_a_link_group_whose_members_differ_in_speed() {
        let mut p = linked_pair();
        p.validate().unwrap();
        only_clip(&mut p, AUDIO).speed = 2 * MILLI;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::InvalidLink { .. })
        ));
    }

    #[test]
    fn accepts_a_link_group_that_shares_a_speed() {
        let mut p = linked_pair();
        only_clip(&mut p, VIDEO).speed = 2 * MILLI;
        only_clip(&mut p, AUDIO).speed = 2 * MILLI;
        p.validate().unwrap();
    }

    #[test]
    fn a_link_group_may_differ_in_fades_level_and_effects() {
        // Those belong to one side of a pair, unlike the timing that keeps it in step.
        let mut p = linked_pair();
        only_clip(&mut p, VIDEO).fade_in = 5;
        only_clip(&mut p, VIDEO).effects = vec![blur(1000)];
        only_clip(&mut p, AUDIO).gain = -6000;
        p.validate().unwrap();
    }

    #[test]
    fn rejects_a_retimed_clip_that_reads_past_the_end_of_its_media() {
        // 2 s of media is 48 frames. Thirty timeline frames at 2x read sixty.
        let mut p = project_with(vec![media_with_av(2)]);
        clip_on(&mut p, VIDEO, 0, 30);
        only_clip(&mut p, VIDEO).speed = 2 * MILLI;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::SourceOutOfRange { .. })
        ));
    }

    #[test]
    fn a_retimed_clip_may_run_up_to_the_last_frame_of_its_media_and_no_further() {
        let mut p = project_with(vec![media_with_av(2)]);
        clip_on(&mut p, VIDEO, 0, 24);
        only_clip(&mut p, VIDEO).speed = 2 * MILLI;
        p.validate().unwrap();

        // At half speed, 96 frames read 48, but 97 read 48.5, which rounds up to 49.
        let mut p = project_with(vec![media_with_av(2)]);
        clip_on(&mut p, VIDEO, 0, 96);
        only_clip(&mut p, VIDEO).speed = MILLI / 2;
        p.validate().unwrap();
        only_clip(&mut p, VIDEO).duration = 97;
        assert!(matches!(
            p.validate(),
            Err(ValidationError::SourceOutOfRange { .. })
        ));
    }

    #[test]
    fn a_slow_clip_can_be_longer_than_its_media() {
        let mut p = project_with(vec![media_with_av(2)]);
        clip_on(&mut p, VIDEO, 0, 480);
        only_clip(&mut p, VIDEO).speed = MIN_SPEED;
        p.validate().unwrap();
    }

    #[test]
    fn a_still_image_is_not_limited_by_its_speed() {
        let mut p = project_with(vec![still_image()]);
        clip_on(&mut p, VIDEO, 0, 24 * 60);
        only_clip(&mut p, VIDEO).speed = MAX_SPEED;
        p.validate().unwrap();
    }
    #[test]
    fn still_image_has_no_length_limit() {
        let mut p = project_with(vec![still_image()]);
        clip_on(&mut p, 0, 0, 24 * 600);
        p.validate().unwrap();
    }
}
