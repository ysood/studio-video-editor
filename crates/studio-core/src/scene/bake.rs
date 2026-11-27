//! The seam between scenes and everything below the document (ADR-0011).
//!
//! A scene clip is drawn by a window, so the preview, the render and the handoff never
//! see one: they are given a project in which each scene clip plays a baked movie, as
//! any clip plays a file. [`bake_requests`] says which movies a project needs and
//! [`baked`] swaps them in. Nothing here draws; the caller owns the cache the movies
//! live in and hands it back as a lookup.

use crate::ids::{MediaId, SceneId, SequenceId};
use crate::model::{
    ClipSource, Fingerprint, MediaAsset, MediaKind, Project, Sequence, SequenceFormat, VideoInfo,
};
use crate::scene::Scene;
use crate::time::{Frame, Rational};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use ts_rs::TS;
use uuid::Uuid;

/// Names one bake: what the scene is (its background included), how big and how fast
/// it is drawn, and how many frames. An edit that changes any of those misses the cache, and nothing has to
/// invalidate anything. The scene's name and id are left out on purpose: renaming must
/// not bake again, and two scenes that are the same picture are one movie.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(transparent)]
#[ts(export)]
pub struct BakeKey(pub String);

/// A hash that is the same on every machine and every Rust version, which
/// `DefaultHasher` promises not to be. The key names a file that outlives the process.
pub(super) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

impl BakeKey {
    pub fn new(scene: &Scene, format: &SequenceFormat, frames: Frame) -> Self {
        let mut bytes = serde_json::to_vec(&(&scene.nodes, &scene.script))
            .expect("nodes and a script always serialise");
        bytes.push(0);
        let numbers = [
            u64::from(format.width),
            u64::from(format.height),
            u64::from(format.frame_rate.num),
            u64::from(format.frame_rate.den),
            frames as u64,
        ];
        for number in numbers {
            bytes.extend(number.to_le_bytes());
        }
        // Appended only when there is one, so a scene without a background keeps the
        // key, and the movie, it had before scenes could have one.
        if let Some(color) = scene.background {
            bytes.extend([1, color.r, color.g, color.b]);
        }
        Self(format!("{:016x}", fnv1a(&bytes)))
    }

    /// The id of the media a bake stands in as, the same every time for one key so a
    /// project that is resolved twice names its baked clips the same way.
    fn media_id(&self) -> MediaId {
        let hash = u64::from_str_radix(&self.0, 16).unwrap_or_default();
        MediaId(Uuid::from_u64_pair(hash, !hash))
    }
}

/// One movie a project needs: a scene as one sequence plays it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BakeRequest {
    pub key: BakeKey,
    pub scene_id: SceneId,
    pub sequence_id: SequenceId,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    /// Every frame any clip of the scene in this sequence reads, so a retimed or split
    /// clip is covered by the one movie.
    #[ts(type = "number")]
    pub frames: Frame,
}

/// A movie that is on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Baked {
    pub path: String,
}

/// The project with its bakes swapped in, and the scene clips that had none.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// Has no scene clip in it: each is a media clip, or gone.
    pub project: Project,
    /// The clips that were taken out for want of a bake.
    pub missing: Vec<crate::ids::ClipId>,
}

/// One request for each scene a sequence plays, in the order of the sequences and then
/// of the bin. A clip counts whether or not it is enabled: a bake is cheap to keep and
/// switching a clip on should not have to wait for one.
pub fn bake_requests(project: &Project) -> Vec<BakeRequest> {
    let mut requests = Vec::new();
    for sequence in &project.sequences {
        for scene in &project.scenes {
            if let Some(frames) = frames_read(sequence, scene.id) {
                requests.push(request(scene, sequence, frames));
            }
        }
    }
    requests
}

fn request(scene: &Scene, sequence: &Sequence, frames: Frame) -> BakeRequest {
    let format = &sequence.format;
    BakeRequest {
        key: BakeKey::new(scene, format, frames),
        scene_id: scene.id,
        sequence_id: sequence.id,
        width: format.width,
        height: format.height,
        frame_rate: format.frame_rate,
        frames,
    }
}

/// The frames of `scene` that `sequence` reads, or `None` when it plays none.
fn frames_read(sequence: &Sequence, scene: SceneId) -> Option<Frame> {
    sequence
        .clips()
        .filter(|(_, clip)| clip.source.scene_id() == Some(scene))
        .map(|(_, clip)| clip.source_end())
        .max()
}

/// Swap each scene clip for a clip of its baked movie, found through `find`. A clip
/// whose movie is not there is removed and named in `missing`, so the caller can say
/// what it left out instead of failing the whole project. Every other field of a clip
/// is kept as it was.
pub fn baked(project: &Project, find: &dyn Fn(&BakeKey) -> Option<Baked>) -> Resolved {
    let mut out = project.clone();
    let mut media_for: HashMap<(SceneId, SequenceId), MediaId> = HashMap::new();
    for request in bake_requests(project) {
        let Some(movie) = find(&request.key) else {
            continue;
        };
        let asset = media_of(project, &request, movie);
        media_for.insert((request.scene_id, request.sequence_id), asset.id);
        if out.media(asset.id).is_none() {
            out.media.push(asset);
        }
    }
    let mut missing = Vec::new();
    for sequence in &mut out.sequences {
        let sequence_id = sequence.id;
        for track in &mut sequence.tracks {
            track.clips.retain_mut(|clip| {
                let ClipSource::Scene {
                    scene_id,
                    source_start,
                } = clip.source
                else {
                    return true;
                };
                let Some(&media_id) = media_for.get(&(scene_id, sequence_id)) else {
                    missing.push(clip.id);
                    return false;
                };
                clip.source = ClipSource::Media {
                    media_id,
                    source_start,
                };
                true
            });
        }
    }
    Resolved {
        project: out,
        missing,
    }
}

/// The bin entry a baked movie stands in as. It is a ProRes file of the sequence's own
/// size and rate and exactly as long as the bake, so a clip that reads any of it is
/// inside it.
fn media_of(project: &Project, request: &BakeRequest, movie: Baked) -> MediaAsset {
    let name = project
        .scene(request.scene_id)
        .map(|scene| scene.name.clone())
        .unwrap_or_default();
    MediaAsset {
        id: request.key.media_id(),
        name,
        path: movie.path,
        kind: MediaKind::Video,
        duration_us: Some(request.frame_rate.frames_to_micros(request.frames)),
        video: Some(VideoInfo {
            rotation: None,
            color: None,
            width: request.width,
            height: request.height,
            frame_rate: request.frame_rate,
            codec: "prores".into(),
        }),
        audio: None,
        fingerprint: Fingerprint {
            size_bytes: 0,
            modified_unix_ms: 0,
        },
        proxy: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{apply, EditCommand, TrackChoice};
    use crate::model::SequenceFormat;
    use crate::scene::{NodeKind, SceneNode, Transform3};
    use crate::testing::{media_with_av, project_with};

    fn place(p: &mut Project, scene: SceneId, start: Frame, duration: Frame) -> crate::ids::ClipId {
        let command = EditCommand::InsertScene {
            sequence_id: p.first_sequence().id,
            scene_id: scene,
            start,
            duration: Some(duration),
            track: TrackChoice::Track(p.first_sequence().tracks[0].id),
        };
        let (next, report) = apply(p, &command).unwrap();
        *p = next;
        report.created_clips[0]
    }

    fn add(p: &mut Project, name: &str) -> SceneId {
        let (next, report) = apply(p, &EditCommand::AddScene { name: name.into() }).unwrap();
        *p = next;
        report.created_scene.unwrap()
    }

    /// One scene, played by one clip of 48 frames from frame 10.
    fn project() -> (Project, SceneId) {
        let mut p = project_with(vec![media_with_av(10)]);
        let scene = add(&mut p, "Logo");
        place(&mut p, scene, 10, 48);
        (p, scene)
    }

    fn key(p: &Project) -> BakeKey {
        bake_requests(p).remove(0).key
    }

    fn everything(_: &BakeKey) -> Option<Baked> {
        Some(Baked {
            path: "/bakes/a.mov".into(),
        })
    }

    #[test]
    fn the_hash_is_fixed_so_a_key_names_the_same_file_on_every_machine() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn identical_content_has_one_key_and_any_change_to_it_has_another() {
        let (p, id) = project();
        let base = key(&p);
        assert_eq!(base.0.len(), 16);

        // Another scene with the same nodes and script, under another id and name.
        let mut twin = p.scene(id).unwrap().clone();
        (twin.id, twin.name) = (SceneId::new(), "Twin".into());
        let format = p.first_sequence().format;
        assert_eq!(
            BakeKey::new(&twin, &format, 48),
            base,
            "two identical scenes share a bake"
        );

        let mut nodes = p.clone();
        nodes.scene_mut(id).unwrap().nodes.push(SceneNode::new(
            "Ball",
            NodeKind::Sphere,
            Transform3::IDENTITY,
        ));
        let mut script = p.clone();
        script.scene_mut(id).unwrap().script = "ctx.scene.fog = null;".into();
        let mut backed = p.clone();
        backed.scene_mut(id).unwrap().background = Some(crate::effect::Rgb { r: 0, g: 0, b: 0 });
        assert_ne!(key(&backed), base, "a background is part of the picture");
        let mut size = p.clone();
        size.first_sequence_mut().format.width = 1280;
        let mut rate = p.clone();
        rate.first_sequence_mut().format.frame_rate = Rational::new(30, 1);
        let mut shorter = p.clone();
        let clip = shorter.first_sequence().tracks[0].clips[0].id;
        let trim = EditCommand::TrimClip {
            clip_id: clip,
            edge: crate::edit::ClipEdge::End,
            frame: 20,
        };
        shorter = apply(&shorter, &trim).unwrap().0;
        for changed in [nodes, script, size, rate, shorter] {
            assert_ne!(key(&changed), base);
        }
    }

    #[test]
    fn renaming_a_scene_does_not_change_its_key() {
        let (mut p, id) = project();
        let base = key(&p);
        let rename = EditCommand::RenameScene {
            scene_id: id,
            name: "Another".into(),
        };
        p = apply(&p, &rename).unwrap().0;
        assert_eq!(key(&p), base);
    }

    #[test]
    fn a_request_covers_every_frame_any_clip_of_the_scene_reads() {
        let (mut p, scene) = project();
        place(&mut p, scene, 100, 24);
        let requests = bake_requests(&p);
        assert_eq!(requests.len(), 1, "one per scene and sequence");
        assert_eq!(requests[0].frames, 48, "the longer clip reads 0 to 48");
        let sequence = p.first_sequence_mut();
        let first = &mut sequence.tracks[0].clips[0];
        first.source = first.source.with_source_start(40);
        first.duration = 40;
        first.speed = 2000;
        assert_eq!(bake_requests(&p)[0].frames, 120, "40 + 80 source frames");
    }

    #[test]
    fn a_disabled_clip_still_asks_for_its_bake() {
        let (mut p, _) = project();
        p.first_sequence_mut().tracks[0].clips[0].enabled = false;
        assert_eq!(bake_requests(&p).len(), 1);
    }

    #[test]
    fn a_scene_in_two_sequences_is_two_requests_in_a_fixed_order() {
        let (mut p, scene) = project();
        let other = add(&mut p, "Other");
        place(&mut p, other, 0, 24);
        let command = EditCommand::AddSequence {
            name: "Square".into(),
            format: SequenceFormat {
                width: 1080,
                height: 1080,
                ..SequenceFormat::default()
            },
        };
        let (next, report) = apply(&p, &command).unwrap();
        p = next;
        let second = report.created_sequence.unwrap();
        let track = p.sequence(second).unwrap().tracks[0].id;
        let command = EditCommand::InsertScene {
            sequence_id: second,
            scene_id: scene,
            start: 0,
            duration: Some(12),
            track: TrackChoice::Track(track),
        };
        p = apply(&p, &command).unwrap().0;
        let order: Vec<_> = bake_requests(&p)
            .iter()
            .map(|r| (r.scene_id, r.width))
            .collect();
        assert_eq!(order, [(scene, 1920), (other, 1920), (scene, 1080)]);
        assert_eq!(bake_requests(&p), bake_requests(&p));
    }

    #[test]
    fn a_baked_clip_keeps_everything_but_its_source() {
        let (mut p, _) = project();
        let clip = &mut p.first_sequence_mut().tracks[0].clips[0];
        clip.fade_in = 6;
        clip.transform.opacity = 500;
        let before = clip.clone();
        let resolved = baked(&p, &everything);
        assert!(resolved.missing.is_empty());
        let after = &resolved.project.first_sequence().tracks[0].clips[0];
        let mut expected = before;
        expected.source = after.source.clone();
        assert_eq!(after, &expected);
        let ClipSource::Media {
            media_id,
            source_start,
        } = after.source
        else {
            panic!("still a scene clip");
        };
        assert_eq!(source_start, 0, "the scene clip's own start is kept");
        let media = resolved.project.media(media_id).unwrap();
        assert_eq!(media.path, "/bakes/a.mov");
        assert_eq!(media.name, "Logo");
        assert_eq!(media.video.as_ref().unwrap().codec, "prores");
        assert!(media.audio.is_none() && media.proxy.is_none());
    }

    #[test]
    fn the_resolved_project_is_valid_and_has_no_scene_clip() {
        let (mut p, scene) = project();
        place(&mut p, scene, 100, 24);
        let resolved = baked(&p, &everything);
        resolved.project.validate().unwrap();
        assert!(resolved
            .project
            .all_clips()
            .all(|(_, c)| c.source.scene_id().is_none()));
        assert_eq!(resolved.project.media.len(), p.media.len() + 1, "one movie");
    }

    #[test]
    fn a_retimed_clip_and_an_ntsc_rate_stay_inside_the_movie() {
        let (mut p, _) = project();
        p.first_sequence_mut().format.frame_rate = Rational::new(24000, 1001);
        let clip = &mut p.first_sequence_mut().tracks[0].clips[0];
        clip.speed = 3000;
        clip.duration = 47;
        let resolved = baked(&p, &everything);
        resolved.project.validate().unwrap();
    }

    #[test]
    fn the_same_bake_has_the_same_media_id_every_time() {
        let (p, _) = project();
        let id = |p: &Project| baked(p, &everything).project.media.last().unwrap().id;
        assert_eq!(id(&p), id(&p));
        assert_eq!(id(&p), key(&p).media_id());
    }

    #[test]
    fn a_clip_without_a_bake_is_removed_and_listed() {
        let (mut p, scene) = project();
        let other = add(&mut p, "Other");
        let kept = place(&mut p, other, 100, 24);
        let gone = p.first_sequence().tracks[0].clips[0].id;
        let wanted = key(&p);
        let find = |k: &BakeKey| {
            (*k != wanted).then(|| Baked {
                path: "/b.mov".into(),
            })
        };
        let resolved = baked(&p, &find);
        assert_eq!(resolved.missing, [gone]);
        let ids: Vec<_> = resolved.project.all_clips().map(|(_, c)| c.id).collect();
        assert_eq!(ids, [kept]);
        resolved.project.validate().unwrap();
        assert!(p.scene(scene).is_some());
    }

    #[test]
    fn a_project_with_no_scene_clips_comes_back_equal() {
        let p = project_with(vec![media_with_av(10)]);
        let resolved = baked(&p, &everything);
        assert_eq!(resolved.project, p);
        assert!(resolved.missing.is_empty());
        let mut with_unused_scene = p.clone();
        add(&mut with_unused_scene, "Idle");
        assert_eq!(
            baked(&with_unused_scene, &everything).project,
            with_unused_scene
        );
    }
}
