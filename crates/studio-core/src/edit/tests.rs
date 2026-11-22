//! The commands' tests. They read the whole of `edit`: a command is judged by what
//! the document looks like afterwards, not by which module did the work.

use super::*;
use crate::effect::{Effect, EffectKind};
use crate::ids::{ClipId, LinkId, MediaId, SequenceId, TrackId};
use crate::model::*;
use crate::testing::{media_with_av, project_with, still_image};
use crate::time::Frame;
use crate::validate::{MAX_OFFSET, MAX_SCALE};

struct Fixture {
    project: Project,
    media: MediaId,
    sequence: SequenceId,
    v1: TrackId,
    a1: TrackId,
}

fn fixture(seconds: i64) -> Fixture {
    let project = project_with(vec![media_with_av(seconds)]);
    Fixture {
        media: project.media[0].id,
        sequence: project.first_sequence().id,
        v1: project.first_sequence().tracks[0].id,
        a1: project.first_sequence().tracks[1].id,
        project,
    }
}

fn run(p: &mut Project, cmd: EditCommand) -> EditReport {
    let (next, report) = apply(p, &cmd).unwrap_or_else(|e| panic!("{cmd:?} failed: {e}"));
    *p = next;
    report
}

fn insert(f: &mut Fixture, start: Frame, source_start: Frame, duration: Frame) -> Vec<ClipId> {
    run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start,
            source_start,
            duration: Some(duration),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Track(f.a1),
        },
    )
    .created_clips
}

fn spans(p: &Project, track: TrackId) -> Vec<(Frame, Frame, Frame)> {
    p.track(track)
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start, c.duration, c.source.source_start()))
        .collect()
}

/// Link of the clip that begins on `start`, which identifies a half after a split.
fn link_at(p: &Project, track: TrackId, start: Frame) -> Option<LinkId> {
    p.track(track)
        .unwrap()
        .clips
        .iter()
        .find(|c| c.start == start)
        .expect("clip at start")
        .link
}

/// Only the field named changes; the rest of the transform is left where it was.
fn set(f: &mut Fixture, id: ClipId, command: EditCommand) -> Transform {
    run(&mut f.project, command);
    f.project.find_clip(id).expect("clip").1.transform
}

fn transform_of(f: &Fixture, id: ClipId) -> Transform {
    f.project.find_clip(id).expect("clip").1.transform
}

fn only_opacity(clip_ids: Vec<ClipId>, opacity: Milli) -> EditCommand {
    EditCommand::SetClipsTransform {
        clip_ids,
        position: None,
        scale: None,
        rotation: None,
        anchor: None,
        opacity: Some(opacity),
    }
}

#[test]
fn a_new_clip_starts_untransformed() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 24);
    for id in ids {
        assert!(transform_of(&f, id).is_identity());
    }
}

#[test]
fn sets_one_field_and_leaves_the_others() {
    let mut f = fixture(10);
    let video = insert(&mut f, 0, 0, 24)[0];
    let scaled = set(
        &mut f,
        video,
        EditCommand::SetClipsTransform {
            clip_ids: vec![video],
            position: None,
            scale: Some(Scale { x: 500, y: 500 }),
            rotation: None,
            anchor: None,
            opacity: None,
        },
    );
    assert_eq!(scaled.scale, Scale { x: 500, y: 500 });
    assert_eq!(scaled.opacity, MILLI, "opacity untouched");
    assert_eq!(scaled.position, Offset { x: 0, y: 0 });

    let faded = set(&mut f, video, only_opacity(vec![video], 250));
    assert_eq!(faded.opacity, 250);
    assert_eq!(faded.scale, Scale { x: 500, y: 500 }, "scale survives");
}

#[test]
fn clamps_a_scale_past_the_limit_instead_of_failing() {
    // A panel dragging a slider to its end should land on the limit.
    let mut f = fixture(10);
    let video = insert(&mut f, 0, 0, 24)[0];
    let t = set(
        &mut f,
        video,
        EditCommand::SetClipsTransform {
            clip_ids: vec![video],
            position: Some(Offset {
                x: MAX_OFFSET * 2,
                y: 0,
            }),
            scale: Some(Scale {
                x: MAX_SCALE + 1,
                y: 0,
            }),
            rotation: None,
            anchor: None,
            opacity: Some(MILLI * 9),
        },
    );
    assert_eq!(t.scale, Scale { x: MAX_SCALE, y: 1 });
    assert_eq!(t.position.x, MAX_OFFSET);
    assert_eq!(t.opacity, MILLI);
    f.project.validate().unwrap();
}

#[test]
fn rotation_comes_back_round_rather_than_stopping() {
    let mut f = fixture(10);
    let video = insert(&mut f, 0, 0, 24)[0];
    let t = set(
        &mut f,
        video,
        EditCommand::SetClipsTransform {
            clip_ids: vec![video],
            position: None,
            scale: None,
            rotation: Some(450 * MILLI),
            anchor: None,
            opacity: None,
        },
    );
    assert_eq!(t.rotation, 90 * MILLI);
}

#[test]
fn a_transform_does_not_reach_the_linked_audio() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 24);
    let (video, audio) = (ids[0], ids[1]);
    set(&mut f, video, only_opacity(vec![video], 500));
    assert_eq!(transform_of(&f, video).opacity, 500);
    assert!(
        transform_of(&f, audio).is_identity(),
        "the sound has no picture to move"
    );
}

#[test]
fn rejects_transforming_a_sound() {
    let mut f = fixture(10);
    let audio = insert(&mut f, 0, 0, 24)[1];
    assert_eq!(
        apply(&f.project, &only_opacity(vec![audio], 500)),
        Err(EditError::WrongTrackKind)
    );
}

#[test]
fn rejects_a_transform_on_a_locked_track() {
    let mut f = fixture(10);
    let video = insert(&mut f, 0, 0, 24)[0];
    lock(&mut f.project, f.v1);
    assert!(matches!(
        apply(&f.project, &only_opacity(vec![video], 500)),
        Err(EditError::TrackLocked { .. })
    ));
}

#[test]
fn transforms_several_clips_at_once() {
    let mut f = fixture(10);
    let first = insert(&mut f, 0, 0, 24)[0];
    let second = insert(&mut f, 48, 0, 24)[0];
    run(&mut f.project, only_opacity(vec![first, second], 600));
    assert_eq!(transform_of(&f, first).opacity, 600);
    assert_eq!(transform_of(&f, second).opacity, 600);
}

#[test]
fn both_halves_of_a_split_keep_the_transform() {
    let mut f = fixture(10);
    let video = insert(&mut f, 0, 0, 48)[0];
    run(&mut f.project, only_opacity(vec![video], 400));
    run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![video],
            at: 24,
        },
    );
    let faded = f
        .project
        .track(f.v1)
        .unwrap()
        .clips
        .iter()
        .filter(|c| c.transform.opacity == 400)
        .count();
    assert_eq!(faded, 2);
}

fn lock(p: &mut Project, track_id: TrackId) {
    run(
        p,
        EditCommand::SetTrackState {
            track_id,
            enabled: None,
            locked: Some(true),
        },
    );
}

#[test]
fn insert_creates_linked_video_and_audio() {
    let mut f = fixture(10);
    let created = insert(&mut f, 0, 0, 48);
    assert_eq!(created.len(), 2);
    let (_, v) = f.project.find_clip(created[0]).unwrap();
    let (_, a) = f.project.find_clip(created[1]).unwrap();
    assert!(v.link.is_some());
    assert_eq!(v.link, a.link);
}

#[test]
fn insert_onto_a_new_track_places_both_halves_and_reports_the_track() {
    let mut f = fixture(10);
    // The only audio track is locked, so the UI has no track to name for the sound.
    lock(&mut f.project, f.a1);
    let report = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(48),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::New,
        },
    );
    let a2 = *report.created_tracks.first().expect("made an audio track");
    assert_eq!(report.created_tracks, vec![a2]);
    assert_eq!(f.project.track(a2).unwrap().name, "A2");
    assert_eq!(report.created_clips.len(), 2);
    assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
    assert_eq!(spans(&f.project, a2), vec![(0, 48, 0)]);
    assert!(spans(&f.project, f.a1).is_empty());
    // Both halves landed, so they are still a linked pair.
    let link = link_at(&f.project, f.v1, 0);
    assert!(link.is_some());
    assert_eq!(link, link_at(&f.project, a2, 0));
}

#[test]
fn insert_onto_two_new_tracks_keeps_video_above_audio() {
    let mut f = fixture(10);
    let report = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(24),
            video_track: TrackChoice::New,
            audio_track: TrackChoice::New,
        },
    );
    let names: Vec<_> = report
        .created_tracks
        .iter()
        .map(|id| f.project.track(*id).unwrap().name.clone())
        .collect();
    assert_eq!(names, vec!["V2", "A2"]);
    let order: Vec<_> = f
        .project
        .sequence(f.sequence)
        .unwrap()
        .tracks
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(order, vec!["V1", "V2", "A1", "A2"]);
}

#[test]
fn insert_leaves_out_the_stream_it_is_told_to_skip() {
    let mut f = fixture(10);
    let report = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(48),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    );
    assert_eq!(report.created_clips.len(), 1);
    assert!(report.created_tracks.is_empty());
    assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
    assert!(spans(&f.project, f.a1).is_empty());
    // Nothing to link a lone picture to.
    assert_eq!(link_at(&f.project, f.v1, 0), None);
}

#[test]
fn insert_rejects_a_stream_the_media_does_not_have() {
    let p = project_with(vec![still_image()]);
    let sequence_id = p.first_sequence().id;
    let a1 = p.first_sequence().tracks[1].id;
    let v1 = p.first_sequence().tracks[0].id;
    let media_id = p.media[0].id;
    let err = apply(
        &p,
        &EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start: 0,
            source_start: 0,
            duration: Some(24),
            video_track: TrackChoice::Track(v1),
            audio_track: TrackChoice::Track(a1),
        },
    )
    .unwrap_err();
    assert!(matches!(err, EditError::InvalidArgument { .. }), "{err}");
}

#[test]
fn insert_rejects_skipping_every_stream() {
    let f = fixture(10);
    let err = apply(
        &f.project,
        &EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(24),
            video_track: TrackChoice::Skip,
            audio_track: TrackChoice::Skip,
        },
    )
    .unwrap_err();
    assert!(matches!(err, EditError::InvalidArgument { .. }), "{err}");
}

#[test]
fn insert_defaults_to_rest_of_media() {
    let mut f = fixture(10);
    let created = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 24,
            duration: None,
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    )
    .created_clips;
    assert_eq!(
        f.project.find_clip(created[0]).unwrap().1.duration,
        240 - 24
    );
}

#[test]
fn insert_overwrites_middle_of_existing_clip() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 100);
    insert(&mut f, 40, 0, 20);
    // Left remainder, new clip, right remainder with source advanced by 60 frames.
    assert_eq!(
        spans(&f.project, f.v1),
        vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
    );
    assert_eq!(
        spans(&f.project, f.a1),
        vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
    );
    f.project.validate().unwrap();
}

#[test]
fn overwriting_the_middle_of_a_linked_pair_keeps_both_halves_linked() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 100);
    insert(&mut f, 40, 0, 20);
    // Both sides of the pair were split the same way, so each pair of halves is a
    // link group of its own: video and audio stay together on both sides of the drop.
    let left = link_at(&f.project, f.v1, 0);
    let right = link_at(&f.project, f.v1, 60);
    assert!(left.is_some() && right.is_some());
    assert_eq!(left, link_at(&f.project, f.a1, 0));
    assert_eq!(right, link_at(&f.project, f.a1, 60));
    assert_ne!(left, right);
    // The halves are not linked to the clip that was dropped on them either.
    assert_ne!(left, link_at(&f.project, f.v1, 40));
    f.project.validate().unwrap();
}

#[test]
fn overwriting_the_end_of_a_linked_pair_keeps_the_link() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 100);
    insert(&mut f, 80, 0, 40);
    assert_eq!(spans(&f.project, f.v1), vec![(0, 80, 0), (80, 40, 0)]);
    assert_eq!(spans(&f.project, f.a1), vec![(0, 80, 0), (80, 40, 0)]);
    let trimmed = link_at(&f.project, f.v1, 0);
    assert!(trimmed.is_some());
    assert_eq!(trimmed, link_at(&f.project, f.a1, 0));
    f.project.validate().unwrap();
}

#[test]
fn overwriting_only_the_video_of_a_pair_unlinks_it() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 100);
    // Video only, so the audio under the drop keeps its timing and the pair cannot
    // stay in step. The link is the thing that gives way.
    run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 40,
            source_start: 0,
            duration: Some(20),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    );
    assert_eq!(
        spans(&f.project, f.v1),
        vec![(0, 40, 0), (40, 20, 0), (60, 40, 60)]
    );
    assert_eq!(spans(&f.project, f.a1), vec![(0, 100, 0)]);
    assert_eq!(link_at(&f.project, f.v1, 0), None);
    assert_eq!(link_at(&f.project, f.a1, 0), None);
    f.project.validate().unwrap();
}

#[test]
fn overwriting_a_pair_whose_audio_is_locked_unlinks_it() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 100);
    lock(&mut f.project, f.a1);
    // A locked track is never cut, so the pair cannot be overwritten whole: the video
    // takes the edit and the link dissolves rather than leaving the two out of sync.
    run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 40,
            source_start: 0,
            duration: Some(20),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    );
    assert_eq!(spans(&f.project, f.a1), vec![(0, 100, 0)]);
    assert_eq!(link_at(&f.project, f.v1, 0), None);
    assert_eq!(link_at(&f.project, f.a1, 0), None);
    f.project.validate().unwrap();
}

#[test]
fn add_sequence_appends_an_empty_one() {
    let mut f = fixture(10);
    let format = f.project.first_sequence().format;
    let report = run(
        &mut f.project,
        EditCommand::AddSequence {
            name: "Sequence 2".into(),
            format,
        },
    );
    let id = report.created_sequence.expect("reports the new sequence");
    assert_eq!(f.project.sequences.len(), 2);
    let added = f.project.sequence(id).expect("findable by id");
    assert_eq!(added.name, "Sequence 2");
    assert!(added.clips().next().is_none(), "starts empty");
    assert_eq!(added.tracks.len(), 2, "starts with V1 and A1");
}

#[test]
fn remove_sequence_refuses_the_last_one() {
    let f = fixture(10);
    let id = f.sequence;
    assert!(apply(&f.project, &EditCommand::RemoveSequence { sequence_id: id }).is_err());
}

#[test]
fn remove_sequence_drops_only_the_named_one() {
    let mut f = fixture(10);
    let format = f.project.first_sequence().format;
    let report = run(
        &mut f.project,
        EditCommand::AddSequence {
            name: "Sequence 2".into(),
            format,
        },
    );
    let added = report.created_sequence.expect("reports the new sequence");
    run(
        &mut f.project,
        EditCommand::RemoveSequence {
            sequence_id: f.sequence,
        },
    );
    assert_eq!(f.project.sequences.len(), 1);
    assert_eq!(f.project.first_sequence().id, added);
}

#[test]
fn a_sequence_rate_is_locked_only_by_its_own_clips() {
    // Clips in another sequence are counted against that sequence's rate, so they
    // have no say in whether this one can change.
    let mut f = fixture(10);
    let format = f.project.first_sequence().format;
    let report = run(
        &mut f.project,
        EditCommand::AddSequence {
            name: "Sequence 2".into(),
            format,
        },
    );
    let empty = report.created_sequence.expect("reports the new sequence");

    // Put a clip in the first sequence only.
    run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: Some(24),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    );

    let mut faster = format;
    faster.frame_rate = crate::time::Rational::new(25, 1);
    assert!(
        apply(
            &f.project,
            &EditCommand::SetSequenceFormat {
                sequence_id: f.sequence,
                format: faster,
            },
        )
        .is_err(),
        "the sequence holding the clip stays locked"
    );
    assert!(
        apply(
            &f.project,
            &EditCommand::SetSequenceFormat {
                sequence_id: empty,
                format: faster,
            },
        )
        .is_ok(),
        "the empty sequence is free to change"
    );
}

#[test]
fn insert_rejects_a_track_from_another_sequence() {
    let mut f = fixture(10);
    let format = f.project.first_sequence().format;
    let report = run(
        &mut f.project,
        EditCommand::AddSequence {
            name: "Sequence 2".into(),
            format,
        },
    );
    let other = report.created_sequence.expect("reports the new sequence");
    // f.v1 belongs to the first sequence, so naming the second is a contradiction.
    let cmd = EditCommand::InsertMedia {
        sequence_id: other,
        media_id: f.media,
        start: 0,
        source_start: 0,
        duration: Some(24),
        video_track: TrackChoice::Track(f.v1),
        audio_track: TrackChoice::Skip,
    };
    assert!(apply(&f.project, &cmd).is_err());
}

#[test]
fn insert_rejects_range_past_media_end() {
    let f = fixture(2);
    let cmd = EditCommand::InsertMedia {
        sequence_id: f.sequence,
        media_id: f.media,
        start: 0,
        source_start: 10,
        duration: Some(48),
        video_track: TrackChoice::Track(f.v1),
        audio_track: TrackChoice::Skip,
    };
    assert!(matches!(
        apply(&f.project, &cmd),
        Err(EditError::InvalidArgument { .. })
    ));
}

#[test]
fn insert_still_image_defaults_to_five_seconds() {
    let mut p = project_with(vec![still_image()]);
    let sequence_id = p.first_sequence().id;
    let v1 = p.first_sequence().tracks[0].id;
    let media_id = p.media[0].id;
    let created = run(
        &mut p,
        EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start: 0,
            source_start: 0,
            duration: None,
            video_track: TrackChoice::Track(v1),
            audio_track: TrackChoice::Skip,
        },
    )
    .created_clips;
    assert_eq!(p.find_clip(created[0]).unwrap().1.duration, 120);
}

#[test]
fn move_carries_linked_audio() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    run(
        &mut f.project,
        EditCommand::MoveClip {
            clip_id: ids[0],
            start: 100,
            track_id: None,
        },
    );
    assert_eq!(spans(&f.project, f.v1), vec![(100, 48, 0)]);
    assert_eq!(spans(&f.project, f.a1), vec![(100, 48, 0)]);
}

#[test]
fn move_to_another_track_keeps_audio_in_place_and_in_sync() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let v2 = run(
        &mut f.project,
        EditCommand::AddTrack {
            sequence_id: f.sequence,
            kind: TrackKind::Video,
        },
    )
    .created_tracks[0];
    run(
        &mut f.project,
        EditCommand::MoveClip {
            clip_id: ids[0],
            start: 10,
            track_id: Some(v2),
        },
    );
    assert_eq!(spans(&f.project, v2), vec![(10, 48, 0)]);
    assert!(spans(&f.project, f.v1).is_empty());
    assert_eq!(spans(&f.project, f.a1), vec![(10, 48, 0)]);
}

#[test]
fn move_onto_a_pair_overwrites_it_whole_and_keeps_its_link() {
    let mut f = fixture(10);
    let first = insert(&mut f, 0, 0, 48);
    let second = insert(&mut f, 100, 0, 48);
    run(
        &mut f.project,
        EditCommand::MoveClip {
            clip_id: second[0],
            start: 24,
            track_id: None,
        },
    );
    assert_eq!(spans(&f.project, f.v1), vec![(0, 24, 0), (24, 48, 0)]);
    assert_eq!(spans(&f.project, f.a1), vec![(0, 24, 0), (24, 48, 0)]);
    // The move cleared both tracks of the pair underneath, so it was trimmed on both
    // sides at once and stays linked.
    let (_, trimmed) = f.project.find_clip(first[0]).unwrap();
    assert!(trimmed.link.is_some());
    assert_eq!(trimmed.link, f.project.find_clip(first[1]).unwrap().1.link);
    let (_, moved) = f.project.find_clip(second[0]).unwrap();
    assert!(moved.link.is_some());
    assert_ne!(moved.link, trimmed.link);
}

#[test]
fn move_onto_one_side_of_a_pair_unlinks_it() {
    let mut f = fixture(10);
    let pair = insert(&mut f, 0, 0, 48);
    // A video-only clip, so moving it clears V1 alone.
    let lone = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 100,
            source_start: 0,
            duration: Some(48),
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    )
    .created_clips;
    run(
        &mut f.project,
        EditCommand::MoveClip {
            clip_id: lone[0],
            start: 24,
            track_id: None,
        },
    );
    assert_eq!(spans(&f.project, f.v1), vec![(0, 24, 0), (24, 48, 0)]);
    assert_eq!(spans(&f.project, f.a1), vec![(0, 48, 0)]);
    assert_eq!(f.project.find_clip(pair[0]).unwrap().1.link, None);
    assert_eq!(f.project.find_clip(pair[1]).unwrap().1.link, None);
}

#[test]
fn move_to_wrong_kind_is_rejected_without_change() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let before = f.project.clone();
    let cmd = EditCommand::MoveClip {
        clip_id: ids[0],
        start: 0,
        track_id: Some(f.a1),
    };
    assert_eq!(
        apply(&f.project, &cmd).unwrap_err(),
        EditError::WrongTrackKind
    );
    assert_eq!(f.project, before);
}

#[test]
fn move_before_zero_is_rejected() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 10, 0, 48);
    let cmd = EditCommand::MoveClip {
        clip_id: ids[0],
        start: -5,
        track_id: None,
    };
    assert!(apply(&f.project, &cmd).is_err());
}

#[test]
fn trim_start_clamps_to_media_start_and_neighbour() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 20);
    let ids = insert(&mut f, 50, 30, 40);
    // Media allows reaching back 30 frames (to 20), and the neighbour ends at 20.
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::Start,
            frame: 0,
        },
    );
    assert_eq!(spans(&f.project, f.v1)[1], (20, 70, 0));
    assert_eq!(spans(&f.project, f.a1)[1], (20, 70, 0));
}

#[test]
fn trim_end_clamps_to_media_end() {
    let mut f = fixture(2);
    let ids = insert(&mut f, 0, 0, 10);
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 1_000,
        },
    );
    assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 0)]);
}

#[test]
fn trim_never_shrinks_below_one_frame() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 10, 0, 10);
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 0,
        },
    );
    assert_eq!(spans(&f.project, f.v1), vec![(10, 1, 0)]);
}

#[test]
fn split_keeps_halves_linked_pairwise() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 100);
    let created = run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![ids[0]],
            at: 40,
        },
    )
    .created_clips;
    assert_eq!(created.len(), 2);
    assert_eq!(spans(&f.project, f.v1), vec![(0, 40, 0), (40, 60, 40)]);
    let left_link = f.project.find_clip(ids[0]).unwrap().1.link;
    let right_link = f.project.find_clip(created[0]).unwrap().1.link;
    assert!(left_link.is_some() && right_link.is_some());
    assert_ne!(left_link, right_link);
    f.project.validate().unwrap();
}

#[test]
fn split_outside_clip_changes_nothing() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 10);
    let before = f.project.clone();
    run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: ids.clone(),
            at: 10,
        },
    );
    assert_eq!(f.project, before);
}

#[test]
fn delete_removes_link_group() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 10);
    run(
        &mut f.project,
        EditCommand::DeleteClips {
            clip_ids: vec![ids[1]],
        },
    );
    assert!(f.project.all_clips().next().is_none());
}

#[test]
fn deleting_one_side_after_unlink_leaves_other() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 10);
    run(
        &mut f.project,
        EditCommand::UnlinkClips {
            clip_ids: vec![ids[0]],
        },
    );
    run(
        &mut f.project,
        EditCommand::DeleteClips {
            clip_ids: vec![ids[0]],
        },
    );
    assert_eq!(spans(&f.project, f.a1), vec![(0, 10, 0)]);
}

#[test]
fn locked_track_rejects_edits() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 10);
    lock(&mut f.project, f.a1);
    // Moving the video moves its linked audio, which sits on a locked track.
    let cmd = EditCommand::MoveClip {
        clip_id: ids[0],
        start: 50,
        track_id: None,
    };
    assert_eq!(
        apply(&f.project, &cmd).unwrap_err(),
        EditError::TrackLocked { track: f.a1 }
    );
}

#[test]
fn remove_media_in_use_is_rejected() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 10);
    let cmd = EditCommand::RemoveMedia { media_id: f.media };
    assert!(matches!(
        apply(&f.project, &cmd),
        Err(EditError::MediaInUse { .. })
    ));
}

#[test]
fn import_skips_duplicate_paths() {
    let mut f = fixture(10);
    let mut again = media_with_av(10);
    again.path = f.project.media[0].path.clone();
    let report = run(
        &mut f.project,
        EditCommand::ImportMedia {
            assets: vec![again],
        },
    );
    assert_eq!(f.project.media.len(), 1);
    assert_eq!(report.created_media, vec![f.media]);
}

#[test]
fn frame_rate_is_frozen_once_clips_exist() {
    let mut f = fixture(10);
    insert(&mut f, 0, 0, 10);
    let mut format = f.project.first_sequence().format;
    format.frame_rate = crate::time::Rational::new(25, 1);
    assert!(apply(
        &f.project,
        &EditCommand::SetSequenceFormat {
            sequence_id: f.sequence,
            format,
        }
    )
    .is_err());
    format.frame_rate = f.project.first_sequence().format.frame_rate;
    format.width = 3840;
    format.height = 2160;
    run(
        &mut f.project,
        EditCommand::SetSequenceFormat {
            sequence_id: f.sequence,
            format,
        },
    );
}

#[test]
fn add_video_track_stays_above_existing_video_and_before_audio() {
    let mut f = fixture(10);
    run(
        &mut f.project,
        EditCommand::AddTrack {
            sequence_id: f.sequence,
            kind: TrackKind::Video,
        },
    );
    let names: Vec<_> = f
        .project
        .first_sequence()
        .tracks
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, vec!["V1", "V2", "A1"]);
}

#[test]
fn commands_round_trip_through_json() {
    let cmd = EditCommand::TrimClip {
        clip_id: ClipId::new(),
        edge: ClipEdge::End,
        frame: 12,
    };
    let json = serde_json::to_string(&cmd).unwrap();
    assert!(json.contains("\"type\":\"TrimClip\""));
    assert!(json.contains("\"clipId\""));
    assert_eq!(serde_json::from_str::<EditCommand>(&json).unwrap(), cmd);
}

// ---- speed, fades, level and effects ----

fn clip_of(p: &Project, id: ClipId) -> &Clip {
    p.find_clip(id).expect("clip").1
}

fn retime(f: &mut Fixture, clip_ids: Vec<ClipId>, speed: Milli) {
    run(
        &mut f.project,
        EditCommand::SetClipsSpeed { clip_ids, speed },
    );
    f.project.validate().unwrap();
}

fn fade(f: &mut Fixture, clip_ids: Vec<ClipId>, fade_in: Option<Frame>, fade_out: Option<Frame>) {
    run(
        &mut f.project,
        EditCommand::SetClipsFade {
            clip_ids,
            fade_in,
            fade_out,
        },
    );
    f.project.validate().unwrap();
}

fn effect(f: &mut Fixture, clip: ClipId, effect: Effect) {
    run(
        &mut f.project,
        EditCommand::SetClipsEffect {
            clip_ids: vec![clip],
            effect,
        },
    );
    f.project.validate().unwrap();
}

fn kinds_of(f: &Fixture, id: ClipId) -> Vec<EffectKind> {
    clip_of(&f.project, id)
        .effects
        .iter()
        .map(Effect::kind)
        .collect()
}

fn blur(radius: Milli) -> Effect {
    Effect::Blur { radius }
}

#[test]
fn doubling_the_speed_halves_the_duration_and_keeps_the_source_range() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 10, 20, 48);
    retime(&mut f, vec![ids[0]], 2 * MILLI);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.start, clip.duration, clip.speed), (10, 24, 2 * MILLI));
    assert_eq!(clip.source.source_start(), 20);
    assert_eq!(clip.source_end(), 68, "still reads frames 20 to 68");
}

#[test]
fn halving_the_speed_doubles_the_duration_and_keeps_the_source_range() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 20, 48);
    retime(&mut f, vec![ids[0]], MILLI / 2);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.duration, 96);
    assert_eq!(clip.source.source_start(), 20);
    assert_eq!(clip.source_end(), 68);
}

#[test]
fn retiming_again_works_from_the_media_the_clip_shows_not_from_normal_speed() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    retime(&mut f, vec![ids[0]], 2 * MILLI);
    retime(&mut f, vec![ids[0]], 4 * MILLI);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.duration, 12);
    assert_eq!(clip.source_end(), 48);
    retime(&mut f, vec![ids[0]], MILLI);
    assert_eq!(clip_of(&f.project, ids[0]).duration, 48);
}

#[test]
fn a_clip_that_would_grow_into_its_neighbour_stops_at_the_neighbour() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let neighbour = insert(&mut f, 60, 100, 24);
    retime(&mut f, vec![ids[0]], MILLI / 2);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.duration, 60, "stopped where the next clip begins");
    assert_eq!(clip.source_end(), 30, "so it shows less of the media");
    assert_eq!(clip_of(&f.project, neighbour[0]).start, 60);
    assert_eq!(clip_of(&f.project, neighbour[0]).duration, 24);
}

#[test]
fn a_linked_pair_is_retimed_together_and_stays_a_valid_link() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    // Naming only the picture still reaches the sound.
    retime(&mut f, vec![ids[0]], 2 * MILLI);
    let (video, audio) = (clip_of(&f.project, ids[0]), clip_of(&f.project, ids[1]));
    assert_eq!((video.speed, audio.speed), (2 * MILLI, 2 * MILLI));
    assert_eq!((video.duration, audio.duration), (24, 24));
    assert!(video.link.is_some() && video.link == audio.link);
}

#[test]
fn a_linked_pair_takes_the_shortest_length_either_side_allows() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    // Only the sound has something close behind it.
    run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 60,
            source_start: 0,
            duration: Some(12),
            video_track: TrackChoice::Skip,
            audio_track: TrackChoice::Track(f.a1),
        },
    );
    retime(&mut f, vec![ids[0]], MILLI / 2);
    assert_eq!(clip_of(&f.project, ids[0]).duration, 60);
    assert_eq!(clip_of(&f.project, ids[1]).duration, 60);
    assert_eq!(
        clip_of(&f.project, ids[0]).link,
        clip_of(&f.project, ids[1]).link
    );
}

#[test]
fn a_speed_outside_the_range_is_clamped() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 240);
    retime(&mut f, vec![ids[0]], 5);
    assert_eq!(clip_of(&f.project, ids[0]).speed, MIN_SPEED);
    retime(&mut f, vec![ids[0]], 1_000_000);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.speed, MAX_SPEED);
    assert_eq!(clip.duration, 15, "240 frames at 16x");
    retime(&mut f, vec![ids[0]], -3);
    assert_eq!(clip_of(&f.project, ids[0]).speed, MIN_SPEED);
}

#[test]
fn a_still_image_keeps_its_length_when_its_speed_changes() {
    let project = project_with(vec![still_image()]);
    let mut f = Fixture {
        media: project.media[0].id,
        sequence: project.first_sequence().id,
        v1: project.first_sequence().tracks[0].id,
        a1: project.first_sequence().tracks[1].id,
        project,
    };
    let ids = run(
        &mut f.project,
        EditCommand::InsertMedia {
            sequence_id: f.sequence,
            media_id: f.media,
            start: 0,
            source_start: 0,
            duration: None,
            video_track: TrackChoice::Track(f.v1),
            audio_track: TrackChoice::Skip,
        },
    )
    .created_clips;
    let before = clip_of(&f.project, ids[0]).duration;
    retime(&mut f, vec![ids[0]], 4 * MILLI);
    assert_eq!(clip_of(&f.project, ids[0]).duration, before);
}

#[test]
fn a_retime_on_a_locked_track_is_refused_and_changes_nothing() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    lock(&mut f.project, f.a1);
    let before = f.project.clone();
    let result = apply(
        &f.project,
        &EditCommand::SetClipsSpeed {
            clip_ids: vec![ids[0]],
            speed: 2 * MILLI,
        },
    );
    assert!(matches!(result, Err(EditError::TrackLocked { .. })));
    assert_eq!(f.project, before);
}

#[test]
fn retiming_a_clip_that_does_not_exist_is_refused() {
    let f = fixture(10);
    let result = apply(
        &f.project,
        &EditCommand::SetClipsSpeed {
            clip_ids: vec![ClipId::new()],
            speed: 2 * MILLI,
        },
    );
    assert!(matches!(result, Err(EditError::NotFound { .. })));
}

/// A clip that was 0..24 on the timeline at double speed from media frame 20, so it
/// reads media frames 20 to 68.
fn doubled(f: &mut Fixture) -> Vec<ClipId> {
    let ids = insert(f, 0, 20, 48);
    retime(f, vec![ids[0]], 2 * MILLI);
    ids
}

#[test]
fn trimming_the_head_of_a_retimed_clip_advances_the_source_at_its_speed() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    let original = clip_of(&f.project, ids[0]).clone();
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::Start,
            frame: 6,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.start, clip.duration), (6, 18));
    assert_eq!(clip.source.source_start(), original.source_frame_at(6));
    assert_eq!(clip.source.source_start(), 32, "six frames at 2x is twelve");
    assert_eq!(
        clip.source_end(),
        original.source_end(),
        "the tail is untouched"
    );
    f.project.validate().unwrap();
}

#[test]
fn trimming_the_tail_of_a_retimed_clip_shortens_what_it_reads() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 12,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.duration, 12);
    assert_eq!(clip.source_end(), 44);
    f.project.validate().unwrap();
}

#[test]
fn extending_a_retimed_clip_stops_where_its_media_runs_out() {
    // 10 s of media is 240 frames. At 2x from frame 20 there are 220 left, which
    // is 110 frames of timeline, not 220.
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 1_000,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(clip.duration, 110);
    assert_eq!(clip.source_end(), 240);
    f.project.validate().unwrap();
}

#[test]
fn pulling_a_retimed_head_back_stops_where_its_media_begins() {
    // Starting at timeline frame 40 from media frame 20 at 2x, the head can come
    // back 10 frames of timeline before it reaches the first frame of the media.
    let mut f = fixture(10);
    let ids = insert(&mut f, 40, 20, 48);
    retime(&mut f, vec![ids[0]], 2 * MILLI);
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::Start,
            frame: 0,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.start, clip.source.source_start()), (30, 0));
    f.project.validate().unwrap();
}

#[test]
fn splitting_a_retimed_clip_gives_the_right_half_the_source_at_the_cut() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    let original = clip_of(&f.project, ids[0]).clone();
    let created = run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![ids[0]],
            at: 10,
        },
    )
    .created_clips;
    let (left, right) = (clip_of(&f.project, ids[0]), clip_of(&f.project, created[0]));
    assert_eq!((left.start, left.duration), (0, 10));
    assert_eq!((right.start, right.duration), (10, 14));
    assert_eq!(right.source.source_start(), original.source_frame_at(10));
    assert_eq!(right.source.source_start(), 40);
    assert_eq!((left.speed, right.speed), (2 * MILLI, 2 * MILLI));
    assert_eq!(left.source_end(), 40, "the halves meet in the media");
    assert_eq!(right.source_end(), original.source_end());
    f.project.validate().unwrap();
}

#[test]
fn overwriting_the_middle_of_a_retimed_clip_leaves_halves_that_read_the_right_media() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    let original = clip_of(&f.project, ids[0]).clone();
    insert(&mut f, 8, 0, 4);
    let clips = &f.project.track(f.v1).unwrap().clips;
    assert_eq!(clips.len(), 3);
    let (left, right) = (&clips[0], &clips[2]);
    assert_eq!((left.start, left.duration), (0, 8));
    assert_eq!((right.start, right.duration), (12, 12));
    assert_eq!(right.source.source_start(), original.source_frame_at(12));
    assert_eq!(right.source.source_start(), 44);
    assert_eq!(right.source_end(), original.source_end());
    assert_eq!(
        clips[1].speed, MILLI,
        "what was dropped in plays at normal speed"
    );
    assert_eq!((left.speed, right.speed), (2 * MILLI, 2 * MILLI));
    f.project.validate().unwrap();
}

#[test]
fn overwriting_the_head_of_a_retimed_clip_advances_its_source() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    let original = clip_of(&f.project, ids[0]).clone();
    insert(&mut f, 0, 0, 5);
    let clip = &f.project.track(f.v1).unwrap().clips[1];
    assert_eq!((clip.start, clip.duration), (5, 19));
    assert_eq!(clip.source.source_start(), original.source_frame_at(5));
    assert_eq!(clip.source_end(), original.source_end());
    f.project.validate().unwrap();
}

#[test]
fn overwriting_the_tail_of_a_retimed_clip_shortens_what_it_reads() {
    let mut f = fixture(10);
    let ids = doubled(&mut f);
    insert(&mut f, 20, 0, 10);
    let clip = &f.project.track(f.v1).unwrap().clips[0];
    assert_eq!(clip.id, ids[0]);
    assert_eq!(clip.duration, 20);
    assert_eq!(clip.source_end(), 60);
    f.project.validate().unwrap();
}

#[test]
fn a_split_of_a_clip_at_a_fractional_speed_starts_the_right_half_where_the_clip_was() {
    // QUESTION: at 1.5x the right half reads from floor(cut * 1.5) and then
    // advances by floor(offset * 1.5), so a frame after the cut can land one source
    // frame earlier than the unsplit clip would have read it. The document stays
    // valid and the halves still meet in the media; this records the current
    // behaviour rather than deciding whether the drift matters.
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    retime(&mut f, vec![ids[0]], 1500);
    let whole = clip_of(&f.project, ids[0]).clone();
    assert_eq!(whole.duration, 32);
    let created = run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![ids[0]],
            at: 5,
        },
    )
    .created_clips;
    let right = clip_of(&f.project, created[0]);
    assert_eq!(right.source.source_start(), whole.source_frame_at(5));
    assert_eq!(right.source.source_start(), 7);
    assert_eq!(right.source_frame_at(1), 8);
    assert_eq!(whole.source_frame_at(6), 9);
    f.project.validate().unwrap();
}

#[test]
fn a_fade_can_be_set_on_either_side_without_disturbing_the_other() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(6), None);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.fade_in, clip.fade_out), (6, 0));
    fade(&mut f, vec![ids[0]], None, Some(9));
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!(
        (clip.fade_in, clip.fade_out),
        (6, 9),
        "None keeps the fade in"
    );
    fade(&mut f, vec![ids[0]], Some(0), None);
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.fade_in, clip.fade_out), (0, 9), "zero is a cut");
}

#[test]
fn a_negative_fade_is_refused_and_changes_nothing() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    for (fade_in, fade_out) in [(Some(-1), None), (None, Some(-5)), (Some(3), Some(-1))] {
        let result = apply(
            &f.project,
            &EditCommand::SetClipsFade {
                clip_ids: vec![ids[0]],
                fade_in,
                fade_out,
            },
        );
        assert!(
            matches!(result, Err(EditError::InvalidArgument { .. })),
            "{fade_in:?} {fade_out:?}"
        );
    }
    assert_eq!(clip_of(&f.project, ids[0]).fade_in, 0);
}

#[test]
fn fades_longer_than_the_clip_are_clamped_with_the_fade_in_winning() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 24);
    fade(&mut f, vec![ids[0]], Some(20), Some(20));
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.fade_in, clip.fade_out), (20, 4));
    fade(&mut f, vec![ids[0]], Some(100), Some(10));
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.fade_in, clip.fade_out), (24, 0));
}

#[test]
fn a_fade_reaches_the_whole_link_group() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[1]], Some(6), Some(8));
    for id in &ids {
        let clip = clip_of(&f.project, *id);
        assert_eq!((clip.fade_in, clip.fade_out), (6, 8));
    }
}

#[test]
fn a_fade_on_a_locked_track_is_refused() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    lock(&mut f.project, f.v1);
    let result = apply(
        &f.project,
        &EditCommand::SetClipsFade {
            clip_ids: vec![ids[0]],
            fade_in: Some(3),
            fade_out: None,
        },
    );
    assert!(matches!(result, Err(EditError::TrackLocked { .. })));
}

#[test]
fn trimming_a_clip_shorter_than_its_fades_clamps_them() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(20), Some(20));
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 30,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.duration, clip.fade_in, clip.fade_out), (30, 20, 10));
    run(
        &mut f.project,
        EditCommand::TrimClip {
            clip_id: ids[0],
            edge: ClipEdge::End,
            frame: 12,
        },
    );
    let clip = clip_of(&f.project, ids[0]);
    assert_eq!((clip.duration, clip.fade_in, clip.fade_out), (12, 12, 0));
    f.project.validate().unwrap();
}

#[test]
fn splitting_gives_the_left_half_the_fade_in_and_the_right_half_the_fade_out() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(6), Some(8));
    let created = run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![ids[0]],
            at: 24,
        },
    )
    .created_clips;
    // created holds the right halves, picture then sound.
    for (left, right) in [(ids[0], created[0]), (ids[1], created[1])] {
        let (left, right) = (clip_of(&f.project, left), clip_of(&f.project, right));
        assert_eq!((left.fade_in, left.fade_out), (6, 0));
        assert_eq!((right.fade_in, right.fade_out), (0, 8));
    }
    f.project.validate().unwrap();
}

#[test]
fn an_overwrite_that_cuts_the_head_takes_the_fade_in_with_it() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(6), Some(8));
    insert(&mut f, 0, 0, 12);
    let remainder = &f.project.track(f.v1).unwrap().clips[1];
    assert_eq!(remainder.start, 12);
    assert_eq!((remainder.fade_in, remainder.fade_out), (0, 8));
    let sound = &f.project.track(f.a1).unwrap().clips[1];
    assert_eq!((sound.fade_in, sound.fade_out), (0, 8));
}

#[test]
fn an_overwrite_that_cuts_the_tail_takes_the_fade_out_with_it() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(6), Some(8));
    insert(&mut f, 40, 0, 20);
    let remainder = &f.project.track(f.v1).unwrap().clips[0];
    assert_eq!(remainder.duration, 40);
    assert_eq!((remainder.fade_in, remainder.fade_out), (6, 0));
}

#[test]
fn an_overwrite_through_the_middle_leaves_each_half_the_fade_on_its_own_edge() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    fade(&mut f, vec![ids[0]], Some(6), Some(8));
    insert(&mut f, 20, 0, 4);
    let clips = &f.project.track(f.v1).unwrap().clips;
    assert_eq!(clips.len(), 3);
    assert_eq!((clips[0].fade_in, clips[0].fade_out), (6, 0));
    assert_eq!((clips[1].fade_in, clips[1].fade_out), (0, 0));
    assert_eq!((clips[2].fade_in, clips[2].fade_out), (0, 8));
    f.project.validate().unwrap();
}

#[test]
fn the_gain_of_a_sound_is_set_and_clamped_at_both_ends() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let set = |f: &mut Fixture, gain: Milli| {
        run(
            &mut f.project,
            EditCommand::SetClipsGain {
                clip_ids: vec![ids[1]],
                gain,
            },
        );
        f.project.validate().unwrap();
        clip_of(&f.project, ids[1]).gain
    };
    assert_eq!(set(&mut f, -6000), -6000);
    assert_eq!(set(&mut f, 12_345), 12_345);
    assert_eq!(set(&mut f, -999_999), MIN_GAIN);
    assert_eq!(set(&mut f, 999_999), MAX_GAIN);
    assert_eq!(set(&mut f, 0), 0);
}

#[test]
fn a_picture_has_no_level_to_set() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let result = apply(
        &f.project,
        &EditCommand::SetClipsGain {
            clip_ids: vec![ids[0]],
            gain: -3000,
        },
    );
    assert_eq!(result.unwrap_err(), EditError::WrongTrackKind);
}

#[test]
fn the_level_does_not_reach_the_other_half_of_a_pair() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    run(
        &mut f.project,
        EditCommand::SetClipsGain {
            clip_ids: vec![ids[1]],
            gain: -3000,
        },
    );
    assert_eq!(clip_of(&f.project, ids[0]).gain, 0);
    assert_eq!(clip_of(&f.project, ids[1]).gain, -3000);
    assert_eq!(
        clip_of(&f.project, ids[0]).link,
        clip_of(&f.project, ids[1]).link,
        "and the link is still whole"
    );
    f.project.validate().unwrap();
}

#[test]
fn a_level_on_a_locked_track_is_refused() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    lock(&mut f.project, f.a1);
    let result = apply(
        &f.project,
        &EditCommand::SetClipsGain {
            clip_ids: vec![ids[1]],
            gain: -3000,
        },
    );
    assert!(matches!(result, Err(EditError::TrackLocked { .. })));
}

#[test]
fn setting_an_effect_of_a_kind_the_clip_has_replaces_it() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(2000));
    effect(&mut f, ids[0], blur(5000));
    assert_eq!(clip_of(&f.project, ids[0]).effects, vec![blur(5000)]);
}

#[test]
fn effects_end_up_sorted_by_kind_whatever_order_they_were_set_in() {
    let key = Effect::ChromaKey {
        color: crate::effect::Rgb { r: 0, g: 255, b: 0 },
        similarity: 300,
        blend: 100,
    };
    let color = Effect::Color {
        brightness: 100,
        contrast: 1000,
        saturation: 1000,
        gamma: 1000,
    };
    let orders = [
        vec![key.clone(), blur(1000), color.clone(), Effect::Deinterlace],
        vec![Effect::Deinterlace, color.clone(), blur(1000), key.clone()],
        vec![blur(1000), key.clone(), Effect::Deinterlace, color.clone()],
    ];
    for order in orders {
        let mut f = fixture(10);
        let ids = insert(&mut f, 0, 0, 48);
        for e in order {
            effect(&mut f, ids[0], e);
        }
        assert_eq!(
            kinds_of(&f, ids[0]),
            vec![
                EffectKind::Deinterlace,
                EffectKind::Color,
                EffectKind::Blur,
                EffectKind::ChromaKey
            ]
        );
    }
}

#[test]
fn sound_effects_are_sorted_too() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(
        &mut f,
        ids[1],
        Effect::Loudness {
            target_lufs: -14_000,
        },
    );
    effect(&mut f, ids[1], Effect::Pan { balance: -500 });
    assert_eq!(
        kinds_of(&f, ids[1]),
        vec![EffectKind::Pan, EffectKind::Loudness]
    );
}

#[test]
fn an_effect_does_not_reach_the_other_half_of_a_pair() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(1000));
    assert!(clip_of(&f.project, ids[1]).effects.is_empty());
}

#[test]
fn an_effect_that_changes_nothing_is_not_stored() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(0));
    effect(
        &mut f,
        ids[0],
        Effect::Color {
            brightness: 0,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        },
    );
    effect(&mut f, ids[1], Effect::Pan { balance: 0 });
    assert!(clip_of(&f.project, ids[0]).effects.is_empty());
    assert!(clip_of(&f.project, ids[1]).effects.is_empty());
}

#[test]
fn setting_a_neutral_effect_removes_the_one_of_that_kind() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(4000));
    effect(&mut f, ids[0], Effect::Sharpen { amount: 1000 });
    effect(&mut f, ids[0], blur(0));
    assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Sharpen]);
}

#[test]
fn effect_numbers_are_clamped_not_refused() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(9_000_000));
    effect(
        &mut f,
        ids[0],
        Effect::Color {
            brightness: 9000,
            contrast: -5,
            saturation: 99_000,
            gamma: 0,
        },
    );
    effect(&mut f, ids[0], Effect::Sharpen { amount: -4 });
    effect(
        &mut f,
        ids[0],
        Effect::ChromaKey {
            color: crate::effect::Rgb { r: 1, g: 2, b: 3 },
            similarity: 0,
            blend: 5000,
        },
    );
    let effects = &clip_of(&f.project, ids[0]).effects;
    assert_eq!(
        effects,
        &vec![
            Effect::Color {
                brightness: MILLI,
                contrast: 0,
                saturation: 3 * MILLI,
                gamma: 100,
            },
            blur(100 * MILLI),
            Effect::ChromaKey {
                color: crate::effect::Rgb { r: 1, g: 2, b: 3 },
                similarity: 10,
                blend: MILLI,
            },
        ],
        "the sharpen clamped to zero is neutral, so it is not kept"
    );
    effect(&mut f, ids[1], Effect::Pan { balance: 9000 });
    effect(&mut f, ids[1], Effect::Loudness { target_lufs: 0 });
    assert_eq!(
        clip_of(&f.project, ids[1]).effects,
        vec![
            Effect::Pan { balance: MILLI },
            Effect::Loudness { target_lufs: -5000 }
        ]
    );
}

#[test]
fn a_picture_effect_on_a_sound_and_a_sound_effect_on_a_picture_are_refused() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    for (clip, effect) in [
        (ids[1], blur(1000)),
        (ids[1], Effect::Deinterlace),
        (ids[0], Effect::Pan { balance: 100 }),
        (
            ids[0],
            Effect::Loudness {
                target_lufs: -14_000,
            },
        ),
    ] {
        let result = apply(
            &f.project,
            &EditCommand::SetClipsEffect {
                clip_ids: vec![clip],
                effect: effect.clone(),
            },
        );
        assert_eq!(result.unwrap_err(), EditError::WrongTrackKind, "{effect:?}");
    }
}

#[test]
fn a_lookup_table_needs_a_safe_absolute_path() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    for bad in [
        "luts/look.cube",
        "/luts/look.png",
        "/luts/it's.cube",
        "/luts/a:b.cube",
        "/luts/a,b.cube",
        "",
    ] {
        let result = apply(
            &f.project,
            &EditCommand::SetClipsEffect {
                clip_ids: vec![ids[0]],
                effect: Effect::Lut { path: bad.into() },
            },
        );
        assert!(
            matches!(result, Err(EditError::InvalidArgument { .. })),
            "{bad:?}"
        );
    }
    effect(
        &mut f,
        ids[0],
        Effect::Lut {
            path: "/luts/Film Look.cube".into(),
        },
    );
    assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Lut]);
}

#[test]
fn an_effect_on_a_locked_track_is_refused() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    lock(&mut f.project, f.v1);
    let result = apply(
        &f.project,
        &EditCommand::SetClipsEffect {
            clip_ids: vec![ids[0]],
            effect: blur(1000),
        },
    );
    assert!(matches!(result, Err(EditError::TrackLocked { .. })));
    let result = apply(
        &f.project,
        &EditCommand::RemoveClipsEffect {
            clip_ids: vec![ids[0]],
            kind: EffectKind::Blur,
        },
    );
    assert!(matches!(result, Err(EditError::TrackLocked { .. })));
}

#[test]
fn removing_an_effect_takes_off_that_kind_only() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(1000));
    effect(&mut f, ids[0], Effect::Deinterlace);
    run(
        &mut f.project,
        EditCommand::RemoveClipsEffect {
            clip_ids: vec![ids[0]],
            kind: EffectKind::Blur,
        },
    );
    assert_eq!(kinds_of(&f, ids[0]), vec![EffectKind::Deinterlace]);
    f.project.validate().unwrap();
}

#[test]
fn removing_a_kind_the_clip_lacks_changes_nothing_and_records_no_history() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    let before = f.project.clone();
    let mut editor = crate::history::Editor::opened(f.project);
    editor
        .apply(&EditCommand::RemoveClipsEffect {
            clip_ids: vec![ids[0]],
            kind: EffectKind::Blur,
        })
        .unwrap();
    assert_eq!(editor.project(), &before);
    let state = editor.history_state();
    assert!(!state.can_undo, "nothing to undo");
    assert!(!state.dirty);
}

#[test]
fn removing_an_effect_from_a_clip_that_does_not_exist_is_refused() {
    let f = fixture(10);
    let result = apply(
        &f.project,
        &EditCommand::RemoveClipsEffect {
            clip_ids: vec![ClipId::new()],
            kind: EffectKind::Blur,
        },
    );
    assert!(matches!(result, Err(EditError::NotFound { .. })));
}

#[test]
fn effects_speed_and_gain_survive_a_split_on_the_halves_that_own_them() {
    let mut f = fixture(10);
    let ids = insert(&mut f, 0, 0, 48);
    effect(&mut f, ids[0], blur(3000));
    retime(&mut f, vec![ids[0]], 2 * MILLI);
    run(
        &mut f.project,
        EditCommand::SetClipsGain {
            clip_ids: vec![ids[1]],
            gain: -2000,
        },
    );
    let created = run(
        &mut f.project,
        EditCommand::SplitClips {
            clip_ids: vec![ids[0]],
            at: 10,
        },
    )
    .created_clips;
    assert_eq!(clip_of(&f.project, created[0]).effects, vec![blur(3000)]);
    assert_eq!(clip_of(&f.project, created[1]).gain, -2000);
    assert_eq!(clip_of(&f.project, created[1]).speed, 2 * MILLI);
    f.project.validate().unwrap();
}

#[cfg(test)]
mod naming {
    use super::*;

    #[test]
    fn variant_is_the_tag_serde_writes() {
        // If these drifted, a caller would name a command the deserializer does not
        // answer to. Checked against serde itself rather than a list written twice.
        let command = EditCommand::RenameProject { name: "x".into() };
        let json = serde_json::to_value(&command).unwrap();
        assert_eq!(json["type"], command.variant());

        let command = EditCommand::UnlinkClips { clip_ids: vec![] };
        let json = serde_json::to_value(&command).unwrap();
        assert_eq!(json["type"], command.variant());
    }
}

#[cfg(test)]
mod keyframe_tests {
    use super::*;
    use crate::testing::sample_edit;

    /// The first video clip of the sample edit, which runs from frame 12 to 60.
    fn video(p: &Project) -> &Clip {
        &p.first_sequence().tracks[0].clips[0]
    }

    fn key(p: &Project, frame: Frame, x: Option<Milli>, opacity: Option<Milli>) -> EditCommand {
        EditCommand::SetClipKeyframe {
            clip_id: video(p).id,
            frame,
            position: x.map(|x| Offset { x, y: 0 }),
            scale: None,
            rotation: None,
            anchor: None,
            opacity,
            ease: None,
            color: None,
        }
    }

    fn after(p: &Project, command: EditCommand) -> Project {
        apply(p, &command).expect("the edit applies").0
    }

    /// A move from x = 0 at the clip's first frame to x = 470 pixels at its last.
    fn moving() -> Project {
        let p = sample_edit();
        let p = after(&p, key(&p, 12, Some(0), None));
        after(&p, key(&p, 59, Some(470_000), None))
    }

    fn xs(clip: &Clip) -> Vec<(Frame, Milli)> {
        clip.keyframes
            .iter()
            .map(|k| (k.at, k.transform.position.x))
            .collect()
    }

    #[test]
    fn a_keyframe_keeps_what_it_was_not_told_and_the_picture_goes_straight_between_two() {
        let p = moving();
        let clip = video(&p);
        assert_eq!(xs(clip), [(0, 0), (47, 470_000)]);
        // Ten thousandths of a pixel a frame... ten pixels a frame.
        assert_eq!(clip.transform_at(10).position.x, 100_000);
        assert_eq!(clip.transform_at(47).position.x, 470_000);
        // Held outside them.
        assert_eq!(clip.transform_at(-5).position.x, 0);
        assert_eq!(clip.transform_at(500).position.x, 470_000);
        // A third, setting only the opacity, takes its place on the line it is on.
        let p = after(&p, key(&p, 22, None, Some(500)));
        let clip = video(&p);
        assert_eq!(xs(clip), [(0, 0), (10, 100_000), (47, 470_000)]);
        assert_eq!(clip.keyframes[1].transform.opacity, 500);
        // And the clip's own transform is its first keyframe's, for a reader who
        // knows nothing of keyframes.
        assert_eq!(clip.transform, clip.keyframes[0].transform);
    }

    #[test]
    fn a_keyframe_outside_the_clip_or_on_a_sound_is_refused() {
        let p = sample_edit();
        assert!(apply(&p, &key(&p, 11, Some(0), None)).is_err(), "before it");
        assert!(apply(&p, &key(&p, 60, Some(0), None)).is_err(), "after it");
        let sound = p.first_sequence().tracks[1].clips[0].id;
        let on_sound = EditCommand::SetClipKeyframe {
            clip_id: sound,
            frame: 12,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(500),
            ease: None,
            color: None,
        };
        assert!(apply(&p, &on_sound).is_err());
    }

    #[test]
    fn a_keyframed_clip_has_no_one_transform_to_set_until_its_keyframes_are_removed() {
        let p = moving();
        let id = video(&p).id;
        let set = EditCommand::SetClipsTransform {
            clip_ids: vec![id],
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(500),
        };
        assert!(apply(&p, &set).is_err());

        // One removed, by the frame it is at.
        let p = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: Some(59),
            },
        );
        assert_eq!(xs(video(&p)), [(0, 0)]);
        assert!(
            apply(
                &p,
                &EditCommand::RemoveClipKeyframes {
                    clip_id: id,
                    frame: Some(30)
                }
            )
            .is_err(),
            "there is none at that frame"
        );
        // All removed: it sits where it started, and can be set again.
        let p = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: None,
            },
        );
        assert!(video(&p).keyframes.is_empty());
        assert!(apply(&p, &set).is_ok());
    }

    #[test]
    fn a_cut_leaves_both_halves_moving_as_the_whole_did() {
        let p = moving();
        let whole = video(&p).clone();
        let p = after(
            &p,
            EditCommand::SplitClips {
                clip_ids: vec![whole.id],
                at: 32,
            },
        );
        let clips = &p.first_sequence().tracks[0].clips;
        let (left, right) = (&clips[0], &clips[1]);
        assert_eq!(xs(left), [(0, 0), (19, 190_000)]);
        assert_eq!(xs(right), [(0, 200_000), (27, 470_000)]);
        // Every frame of the timeline shows what it showed before the cut.
        for frame in 12..60 {
            let (clip, into) = if frame < 32 {
                (left, frame - 12)
            } else {
                (right, frame - 32)
            };
            assert_eq!(
                clip.transform_at(into),
                whole.transform_at(frame - 12),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn trimming_keeps_each_keyframe_at_the_frame_of_the_timeline_it_was_set_at() {
        let p = moving();
        let whole = video(&p).clone();
        let trim = |p: &Project, edge, frame| {
            after(
                p,
                EditCommand::TrimClip {
                    clip_id: whole.id,
                    edge,
                    frame,
                },
            )
        };
        // In from the head by ten: it opens on what it was doing ten frames in.
        let trimmed = trim(&p, ClipEdge::Start, 22);
        assert_eq!(xs(video(&trimmed)), [(0, 100_000), (37, 470_000)]);
        // Back out again: it holds that for the ten frames before it.
        let back = trim(&trimmed, ClipEdge::Start, 12);
        assert_eq!(xs(video(&back)), [(10, 100_000), (47, 470_000)]);
        // In from the tail: it ends on what it was doing there.
        let short = trim(&p, ClipEdge::End, 40);
        assert_eq!(xs(video(&short)), [(0, 0), (27, 270_000)]);
    }

    #[test]
    fn a_retime_keeps_each_keyframe_at_its_share_of_the_clip() {
        let p = moving();
        let id = video(&p).id;
        let p = after(
            &p,
            EditCommand::SetClipsSpeed {
                clip_ids: vec![id],
                speed: 2000,
            },
        );
        let clip = video(&p);
        assert_eq!(clip.duration, 24);
        assert_eq!(xs(clip), [(0, 0), (23, 470_000)]);
    }
}

#[cfg(test)]
mod keyed_colour_tests {
    use super::*;
    use crate::effect::Grade;
    use crate::testing::sample_edit;

    fn video(p: &Project) -> &Clip {
        &p.first_sequence().tracks[0].clips[0]
    }

    fn key(p: &Project, frame: Frame, color: Option<Grade>) -> EditCommand {
        EditCommand::SetClipKeyframe {
            clip_id: video(p).id,
            frame,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: None,
            ease: None,
            color,
        }
    }

    fn after(p: &Project, command: EditCommand) -> Project {
        apply(p, &command).expect("the edit applies").0
    }

    fn bright(brightness: Milli) -> Option<Grade> {
        Some(Grade {
            brightness,
            ..Grade::NEUTRAL
        })
    }

    #[test]
    fn the_first_keyed_colour_starts_every_keyframe_from_the_colour_the_clip_had() {
        let p = sample_edit();
        let id = video(&p).id;
        // A grade as an ordinary effect, and two keyframes that say nothing of colour.
        let p = after(
            &p,
            EditCommand::SetClipsEffect {
                clip_ids: vec![id],
                effect: bright(200).unwrap().as_effect(),
            },
        );
        let p = after(&p, key(&p, 12, None));
        let p = after(&p, key(&p, 59, None));
        assert!(video(&p).keyframes.iter().all(|k| k.color.is_none()));

        // The last keyframe is given a colour. The first takes the clip's own, the
        // effect is gone, and in between the colour goes from one to the other.
        let p = after(&p, key(&p, 59, bright(670)));
        let clip = video(&p);
        assert!(clip.effect(EffectKind::Color).is_none());
        assert_eq!(clip.keyframes[0].color, bright(200));
        assert_eq!(clip.color_at(10).unwrap().brightness, 300);
        assert_eq!(clip.color_at(47).unwrap().brightness, 670);

        // One colour for the whole clip no longer means anything.
        let set = EditCommand::SetClipsEffect {
            clip_ids: vec![id],
            effect: bright(0).unwrap().as_effect(),
        };
        assert!(apply(&p, &set).is_err());

        // Taking the colour effect off takes it off the keyframes and keeps them.
        let off = after(
            &p,
            EditCommand::RemoveClipsEffect {
                clip_ids: vec![id],
                kind: EffectKind::Color,
            },
        );
        assert_eq!(video(&off).keyframes.len(), 2);
        assert!(video(&off).color_at(10).is_none());
        assert!(apply(&off, &set).is_ok());

        // Taking every keyframe off leaves the colour it started with, as an effect.
        let flat = after(
            &p,
            EditCommand::RemoveClipKeyframes {
                clip_id: id,
                frame: None,
            },
        );
        assert_eq!(
            video(&flat).effect(EffectKind::Color),
            Some(&bright(200).unwrap().as_effect())
        );
    }

    #[test]
    fn a_new_keyframe_on_a_coloured_clip_takes_the_colour_the_clip_has_there() {
        let p = sample_edit();
        let p = after(&p, key(&p, 12, bright(0)));
        let p = after(&p, key(&p, 59, bright(470)));
        let p = after(&p, key(&p, 22, None));
        let clip = video(&p);
        assert_eq!(clip.keyframes[1].color, bright(100));
        // And a cut puts the colour on both sides of itself with the transform.
        let p = after(
            &p,
            EditCommand::SplitClips {
                clip_ids: vec![clip.id],
                at: 42,
            },
        );
        let clips = &p.first_sequence().tracks[0].clips;
        assert_eq!(clips[0].keyframes.last().unwrap().color, bright(290));
        assert_eq!(clips[1].keyframes[0].color, bright(300));
    }
}

// ---- transitions ----

fn transition(ids: Vec<ClipId>, frames: Frame, align: Option<TransitionAlign>) -> EditCommand {
    EditCommand::SetClipsTransition {
        clip_ids: ids,
        frames,
        kind: None,
        align,
    }
}

/// Two shots cut together at frame 48, each with a second of media either side of
/// what it uses.
fn cut_with_handles() -> (Fixture, ClipId) {
    let mut f = fixture(10);
    insert(&mut f, 0, 24, 48);
    let second = insert(&mut f, 48, 24, 48);
    (f, second[0])
}

#[test]
fn a_new_transition_is_centred_on_the_cut_by_rolling_the_edit_back_half_its_length() {
    let (mut f, second) = cut_with_handles();
    run(&mut f.project, transition(vec![second], 12, None));
    // The cut was at 48. The edit is now six frames earlier, and nothing has moved:
    // the second shot still shows at frame 48 what it showed there before.
    assert_eq!(spans(&f.project, f.v1), vec![(0, 42, 24), (42, 54, 18)]);
    assert_eq!(spans(&f.project, f.a1), spans(&f.project, f.v1));
    for track in [f.v1, f.a1] {
        let clip = &f.project.track(track).unwrap().clips[1];
        assert_eq!(clip.fade_in, 12);
        assert_eq!(
            clip.transition_in,
            Some(Transition {
                kind: TransitionKind::CrossDissolve,
                cut: 6
            })
        );
    }
}

#[test]
fn taking_a_transition_off_puts_the_cut_back_where_it_was() {
    let (mut f, second) = cut_with_handles();
    let before = spans(&f.project, f.v1);
    run(&mut f.project, transition(vec![second], 12, None));
    run(&mut f.project, transition(vec![second], 0, None));
    assert_eq!(spans(&f.project, f.v1), before);
    let clip = &f.project.track(f.v1).unwrap().clips[1];
    assert_eq!((clip.fade_in, clip.transition_in), (0, None));
}

#[test]
fn asking_for_the_same_transition_twice_changes_nothing_the_second_time() {
    let (mut f, second) = cut_with_handles();
    run(&mut f.project, transition(vec![second], 12, None));
    let once = f.project.clone();
    run(&mut f.project, transition(vec![second], 12, None));
    assert_eq!(f.project, once);
}

#[test]
fn changing_the_length_or_the_kind_keeps_the_transition_on_its_cut() {
    let (mut f, second) = cut_with_handles();
    run(&mut f.project, transition(vec![second], 12, None));
    run(
        &mut f.project,
        EditCommand::SetClipsTransition {
            clip_ids: vec![second],
            frames: 20,
            kind: Some(TransitionKind::WipeLeft),
            align: None,
        },
    );
    // Still centred on 48: ten frames either side.
    assert_eq!(spans(&f.project, f.v1), vec![(0, 38, 24), (38, 58, 14)]);
    let clip = &f.project.track(f.v1).unwrap().clips[1];
    assert_eq!(
        clip.transition_in,
        Some(Transition {
            kind: TransitionKind::WipeLeft,
            cut: 10
        })
    );
}

#[test]
fn a_transition_can_start_or_end_on_the_cut() {
    let (mut f, second) = cut_with_handles();
    run(
        &mut f.project,
        transition(vec![second], 12, Some(TransitionAlign::Start)),
    );
    assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 24), (48, 48, 24)]);
    run(
        &mut f.project,
        transition(vec![second], 12, Some(TransitionAlign::End)),
    );
    assert_eq!(spans(&f.project, f.v1), vec![(0, 36, 24), (36, 60, 12)]);
    let clip = &f.project.track(f.v1).unwrap().clips[1];
    assert_eq!(clip.transition_in.map(|t| t.cut), Some(12));
}

#[test]
fn a_transition_leans_to_the_side_that_has_the_media() {
    // The second shot is used from its first frame, so it cannot begin any earlier
    // and the whole transition falls after the cut.
    let mut f = fixture(10);
    insert(&mut f, 0, 24, 48);
    let second = insert(&mut f, 48, 0, 48)[0];
    run(&mut f.project, transition(vec![second], 12, None));
    assert_eq!(spans(&f.project, f.v1), vec![(0, 48, 24), (48, 48, 0)]);

    // The first shot is used to its last frame, so the transition moves back to
    // where there is still some of it to play.
    let mut f = fixture(4);
    insert(&mut f, 0, 48, 48);
    let second = insert(&mut f, 48, 24, 48)[0];
    run(&mut f.project, transition(vec![second], 12, None));
    assert_eq!(spans(&f.project, f.v1), vec![(0, 36, 48), (36, 60, 12)]);
}

#[test]
fn a_transition_needs_a_clip_to_come_from() {
    let mut f = fixture(10);
    let lone = insert(&mut f, 24, 24, 48)[0];
    assert!(apply(&f.project, &transition(vec![lone], 12, None)).is_err());
}
