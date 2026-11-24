//! OpenTimelineIO JSON (`.otio`), the canonical interchange format.
//!
//! Written directly as JSON because the Rust OTIO bindings are immature. Uses the
//! `Timeline.1`, `Stack.1`, `Track.1`, `Clip.2`, `Gap.1` and `ExternalReference.1`
//! schemas. Every OTIO time uses the sequence rate, matching the document's single time
//! unit. Studio ids go in `metadata.studio` so a future importer can round-trip, and a
//! clip's transform goes there too, for the reason `transform_json` gives.

use super::{file_url, sequence_items, Item};
use crate::model::{units, Clip, Project, Sequence, Track, TrackKind, Transform, MILLI};
use crate::time::Frame;
use serde_json::{json, Value};

/// Serialize the project's sequence as an OTIO timeline.
pub fn export(project: &Project, sequence: &Sequence) -> String {
    let rate = sequence.format.frame_rate.as_f64();
    let tracks: Vec<Value> = ordered_tracks(sequence)
        .map(|track| track_json(project, sequence, track, rate))
        .collect();
    let mut timeline = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": sequence.name,
        "global_start_time": null,
        "metadata": {
            "studio": {
                "projectId": project.id,
                "sequenceId": sequence.id,
                "projectName": project.name,
                "width": sequence.format.width,
                "height": sequence.format.height,
                "frameRate": sequence.format.frame_rate,
                "sampleRate": sequence.format.sample_rate,
            }
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "source_range": null,
            "effects": [],
            "markers": [],
            "enabled": true,
            "metadata": {},
            "children": tracks,
        }
    });
    if let Some(configuration) = sequence.timeline_color {
        timeline["metadata"]["studio"]["timelineColor"] = json!(configuration);
    }
    serde_json::to_string_pretty(&timeline).expect("json values always serialize")
}

/// OTIO stacks list children bottom to top; for audio the order has no visual meaning,
/// so tracks keep document order with video first.
fn ordered_tracks(sequence: &Sequence) -> impl Iterator<Item = &Track> {
    let tracks = &sequence.tracks;
    tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .chain(tracks.iter().filter(|t| t.kind == TrackKind::Audio))
}

fn track_json(project: &Project, sequence: &Sequence, track: &Track, rate: f64) -> Value {
    let children: Vec<Value> = sequence_items(track)
        .into_iter()
        .flat_map(|item| match item {
            Item::Gap(duration) => vec![json!({
                "OTIO_SCHEMA": "Gap.1",
                "name": "",
                "source_range": range(0, duration, rate),
                "effects": [],
                "markers": [],
                "enabled": true,
                "metadata": {},
            })],
            // A clip with no media is a layer that was not baked. It leaves a gap its
            // own length so the clips after it stay where they are.
            Item::Clip(clip) if project.media_for(&clip.source).is_none() => vec![json!({
                "OTIO_SCHEMA": "Gap.1",
                "name": "",
                "source_range": range(0, clip.duration, rate),
                "effects": [],
                "markers": [],
                "enabled": true,
                "metadata": {},
            })],
            Item::Clip(clip) => {
                let mut items = Vec::new();
                if let Some(transition) = clip.transition_in {
                    items.push(transition_json(transition, clip.fade_in, rate));
                }
                // The cut is where the transition was put, not where the document
                // holds the edit, so each clip is written as it would be with a plain
                // cut there: the earlier one longer by what was rolled off its tail,
                // the later one shorter by what was rolled onto its head.
                let lead = clip.transition_in.map_or(0, |t| t.cut);
                let trail = track
                    .clips
                    .iter()
                    .find(|next| next.start == clip.end())
                    .and_then(|next| next.transition_in)
                    .map_or(0, |t| t.cut);
                items.push(clip_json(project, sequence, clip, rate, (lead, trail)));
                items
            }
        })
        .collect();
    json!({
        "OTIO_SCHEMA": "Track.1",
        "name": track.name,
        "kind": match track.kind {
            TrackKind::Video => "Video",
            TrackKind::Audio => "Audio",
        },
        "source_range": null,
        "effects": [],
        "markers": [],
        "enabled": track.enabled,
        "metadata": { "studio": { "trackId": track.id, "locked": track.locked } },
        "children": children,
    })
}

fn clip_json(
    project: &Project,
    sequence: &Sequence,
    clip: &Clip,
    rate: f64,
    (lead, trail): (Frame, Frame),
) -> Value {
    let (source_start, source_length) = clip.source_span(lead, clip.duration - lead + trail);
    let media = project
        .media_for(&clip.source)
        .expect("validated project references existing media");
    let available = media
        .frames_at(sequence.format.frame_rate)
        .map_or(Value::Null, |total| range(0, total, rate));
    let mut metadata = studio_metadata(clip, media.id);
    if let Some(source) = media.video.as_ref().and_then(|video| video.color) {
        metadata["sourceColor"] = json!(source);
    }
    json!({
        "OTIO_SCHEMA": "Clip.2",
        "name": clip.name,
        // The stretch of media the clip reads, which at another speed is not the
        // length it has on the timeline. OTIO works the timeline length out from this
        // and the time warp below, the way it does for any retimed clip.
        "source_range": range(source_start, source_length, rate),
        "media_references": {
            "DEFAULT_MEDIA": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "name": media.name,
                "target_url": file_url(&media.path, ""),
                "available_range": available,
                "available_image_bounds": null,
                "metadata": {},
            }
        },
        "active_media_reference_key": "DEFAULT_MEDIA",
        "effects": time_warp(clip),
        "markers": [],
        "enabled": clip.enabled,
        "metadata": { "studio": metadata },
    })
}

/// A transition into the clip that follows it in the track, as OTIO's own.
///
/// It sits between the two clips. `in_offset` is how much of it falls before the cut
/// and `out_offset` how much after. OTIO names one kind, the dissolve; every other is
/// `Custom`, with Studio's name for it in the metadata and as the name a person reads.
fn transition_json(transition: crate::model::Transition, frames: Frame, rate: f64) -> Value {
    let time = |frames: Frame| json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": rate, "value": frames as f64 });
    let dissolve = transition.kind == crate::model::TransitionKind::CrossDissolve;
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": if dissolve { "Dissolve" } else { transition.kind.title() },
        "transition_type": if dissolve { "SMPTE_Dissolve" } else { "Custom" },
        "in_offset": time(transition.cut),
        "out_offset": time(frames - transition.cut),
        "metadata": { "studio": { "kind": transition.kind } },
    })
}

fn studio_metadata(clip: &Clip, media_id: crate::ids::MediaId) -> Value {
    let mut studio = json!({
        "clipId": clip.id,
        "mediaId": media_id,
        "link": clip.link,
    });
    // Left out entirely when there is nothing to say, so a cut that never used a
    // transform exports exactly the file it always did.
    if !clip.transform.is_identity() {
        studio["transform"] = transform_json(clip.transform);
    }
    // The same rule for everything else done to a clip. None of it has an OTIO
    // schema a reader would act on, apart from the speed, which is also written as a
    // time warp; it is here so that a Studio importer gets the document back exactly.
    if clip.speed != MILLI {
        studio["speed"] = json!(clip.speed);
    }
    if clip.ramp != 0 {
        studio["ramp"] = json!(clip.ramp);
    }
    if clip.fade_in != 0 || clip.fade_out != 0 {
        studio["fadeIn"] = json!(clip.fade_in);
        studio["fadeOut"] = json!(clip.fade_out);
        studio["transitionIn"] = json!(clip.transition_in);
    }
    if !clip.keyframes.is_empty() {
        studio["keyframes"] = serde_json::to_value(&clip.keyframes).expect("keyframes serialize");
    }
    if clip.blend != crate::model::BlendMode::Normal {
        studio["blend"] = json!(clip.blend);
    }
    if clip.gain != 0 {
        studio["gain"] = json!(clip.gain);
    }
    // Only the nodes that do something: the transforms a clip is laid in with convert
    // nothing on footage that is already Rec.709, and a clip nobody graded carries
    // nothing across.
    let graded: Vec<_> = crate::color::effective(&clip.color_nodes).collect();
    if !graded.is_empty() {
        studio["colorNodes"] = serde_json::to_value(&graded).expect("nodes serialize");
    }
    if !clip.effects.is_empty() {
        studio["effects"] = serde_json::to_value(&clip.effects).expect("effects serialize");
    }
    studio
}

/// A constant speed change, as the one retime every OTIO reader understands.
///
/// `LinearTimeWarp` is in the core schema, so unlike a transform this is not Studio's
/// own invention carried as metadata: Resolve and anything built on OTIO will play the
/// clip at this speed.
fn time_warp(clip: &Clip) -> Value {
    if clip.speed == MILLI {
        return json!([]);
    }
    json!([{
        "OTIO_SCHEMA": "LinearTimeWarp.1",
        "name": "Speed",
        "effect_name": "LinearTimeWarp",
        "time_scalar": units(clip.speed),
        "metadata": {},
    }])
}

/// The transform, in the document's own units, under Studio's namespace.
///
/// Not an OTIO effect. OTIO has no schema for an affine transform (OTIO issue 253), and
/// its maintainers' advice for anything the format does not model is to carry it as
/// metadata rather than invent an effect name no reader understands: a reader that does
/// not know Studio then ignores it instead of mis-drawing the clip. Emit a schema
/// instead if OTIO ever grows one.
///
/// The values are the document's own thousandths rather than the normalized floats the
/// FCP7 path writes, because nothing but Studio reads this namespace and an importer
/// should get the document back exactly, which is what the rest of `metadata.studio` is
/// for. They are already resolution independent in the sense that matters: positions are
/// offsets from the centre of the frame and scale is a factor of the fitted picture, so
/// relinking to media of another resolution does not move anything.
fn transform_json(transform: Transform) -> Value {
    serde_json::to_value(transform).expect("a transform serializes")
}

fn range(start: Frame, duration: Frame, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": time(start, rate),
        "duration": time(duration, rate),
    })
}

fn time(value: Frame, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": rate, "value": value as f64 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_edit;

    #[test]
    fn writes_gaps_between_clips_and_both_track_kinds() {
        let project = sample_edit();
        let value: Value =
            serde_json::from_str(&export(&project, project.first_sequence())).unwrap();
        let tracks = value["tracks"]["children"].as_array().unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["kind"], "Video");
        assert_eq!(tracks[1]["kind"], "Audio");
        let children = tracks[0]["children"].as_array().unwrap();
        let schemas: Vec<_> = children
            .iter()
            .map(|c| c["OTIO_SCHEMA"].as_str().unwrap())
            .collect();
        assert_eq!(schemas, vec!["Gap.1", "Clip.2", "Gap.1", "Clip.2"]);
        assert_eq!(children[0]["source_range"]["duration"]["value"], 12.0);
        assert_eq!(children[1]["source_range"]["start_time"]["value"], 6.0);
        assert_eq!(
            children[1]["media_references"]["DEFAULT_MEDIA"]["target_url"],
            "file:///footage/shot.mov"
        );
    }

    /// `sample_edit` after transforming its first V1 clip, parsed back.
    fn with_transform(build: impl FnOnce(crate::ids::ClipId) -> crate::edit::EditCommand) -> Value {
        let project = sample_edit();
        let command = build(project.first_sequence().tracks[0].clips[0].id);
        let project = crate::edit::apply(&project, &command).unwrap().0;
        serde_json::from_str(&export(&project, project.first_sequence())).unwrap()
    }

    #[test]
    fn an_untransformed_clip_carries_no_transform_key() {
        // A project that never used a transform exports the file it always did.
        let project = sample_edit();
        let text = export(&project, project.first_sequence());
        assert!(!text.contains("transform"), "{text}");
    }

    #[test]
    fn a_transform_rides_in_studios_metadata_in_the_documents_own_units() {
        use crate::model::{Offset, Scale, MILLI};
        let value = with_transform(|clip| crate::edit::EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: Some(Offset {
                x: 480 * MILLI,
                y: -270 * MILLI,
            }),
            scale: Some(Scale { x: 450, y: 450 }),
            rotation: Some(-8 * MILLI),
            anchor: None,
            opacity: Some(800),
        });
        let video = &value["tracks"]["children"][0]["children"][1];
        let transform = &video["metadata"]["studio"]["transform"];
        // Thousandths, exactly as the document holds them, so an importer round-trips.
        assert_eq!(transform["position"]["x"], 480_000);
        assert_eq!(transform["position"]["y"], -270_000);
        assert_eq!(transform["scale"]["x"], 450);
        assert_eq!(transform["rotation"], -8_000);
        assert_eq!(transform["opacity"], 800);
        // Not an effect: OTIO has no schema for one, and a reader that does not know
        // Studio has to ignore this rather than mis-draw the clip.
        assert_eq!(video["effects"], json!([]));
    }

    #[test]
    fn the_sound_half_of_a_pair_carries_nothing() {
        use crate::model::{Scale, MILLI};
        let value = with_transform(|clip| crate::edit::EditCommand::SetClipsTransform {
            clip_ids: vec![clip],
            position: None,
            scale: Some(Scale {
                x: MILLI / 2,
                y: MILLI / 2,
            }),
            rotation: None,
            anchor: None,
            opacity: None,
        });
        let audio = &value["tracks"]["children"][1]["children"][1];
        assert!(audio["metadata"]["studio"]["transform"].is_null());
    }

    // ---- speed, fades, level and effects ----

    use crate::edit::EditCommand;
    use crate::effect::Effect;
    use crate::ids::ClipId;

    /// `sample_edit` after the commands `build` returns for the first picture clip and
    /// the first sound clip (both 12..60 on the timeline), as the text of the file.
    fn exported_after(build: impl FnOnce(ClipId, ClipId) -> Vec<EditCommand>) -> String {
        let mut project = sample_edit();
        let tracks = &project.first_sequence().tracks;
        let (video, audio) = (tracks[0].clips[0].id, tracks[1].clips[0].id);
        for command in build(video, audio) {
            project = crate::edit::apply(&project, &command).unwrap().0;
        }
        export(&project, project.first_sequence())
    }

    fn parsed(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    fn retime(factor: crate::model::Milli) -> impl FnOnce(ClipId, ClipId) -> Vec<EditCommand> {
        move |video, _| {
            vec![EditCommand::SetClipsSpeed {
                clip_ids: vec![video],
                speed: factor,
            }]
        }
    }

    #[test]
    fn a_project_nothing_was_done_to_writes_none_of_the_new_keys() {
        let project = sample_edit();
        let text = export(&project, project.first_sequence());
        for key in [
            "LinearTimeWarp",
            "time_scalar",
            "\"speed\"",
            "\"fadeIn\"",
            "\"fadeOut\"",
            "\"gain\"",
            "\"effects\": [\n",
        ] {
            // An empty `effects` list is written on every item and is how it always
            // was; one with something in it opens onto a new line.
            assert!(!text.contains(key), "{key} in {text}");
        }
        let value = parsed(&text);
        let clip = &value["tracks"]["children"][0]["children"][1];
        assert_eq!(clip["effects"], json!([]));
        assert_eq!(
            clip["metadata"]["studio"].as_object().unwrap().len(),
            3,
            "clipId, mediaId and link, as before"
        );
    }

    #[test]
    fn a_retimed_clip_writes_a_linear_time_warp_and_the_length_of_media_it_reads() {
        // 48 frames of media from frame 6, at 2x: 24 frames of timeline.
        let value = parsed(&exported_after(retime(2000)));
        let video = &value["tracks"]["children"][0]["children"][1];
        assert_eq!(video["source_range"]["start_time"]["value"], 6.0);
        assert_eq!(
            video["source_range"]["duration"]["value"], 48.0,
            "the media read, not the 24 frames it fills"
        );
        let effects = video["effects"].as_array().unwrap();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0]["OTIO_SCHEMA"], "LinearTimeWarp.1");
        assert_eq!(effects[0]["effect_name"], "LinearTimeWarp");
        assert_eq!(effects[0]["time_scalar"], 2.0);
        // The timeline around it is laid out by the length it has there.
        let schemas: Vec<_> = value["tracks"]["children"][0]["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["OTIO_SCHEMA"].as_str().unwrap(),
                    c["source_range"]["duration"]["value"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            schemas,
            vec![
                ("Gap.1", 12.0),
                ("Clip.2", 48.0),
                ("Gap.1", 64.0),
                ("Clip.2", 24.0)
            ]
        );
    }

    #[test]
    fn the_sound_of_a_retimed_pair_is_retimed_in_the_file_too() {
        let value = parsed(&exported_after(retime(2000)));
        let sound = &value["tracks"]["children"][1]["children"][1];
        assert_eq!(sound["effects"][0]["time_scalar"], 2.0);
        assert_eq!(sound["source_range"]["duration"]["value"], 48.0);
    }

    #[test]
    fn a_slowed_clip_writes_a_scalar_below_one_and_rounds_the_media_up() {
        // Half speed would be 96 frames, but the next clip is 88 frames on, so it stops
        // there and reads 44 frames of media.
        let value = parsed(&exported_after(retime(500)));
        let video = &value["tracks"]["children"][0]["children"][1];
        assert_eq!(video["effects"][0]["time_scalar"], 0.5);
        assert_eq!(video["source_range"]["duration"]["value"], 44.0);

        let value = parsed(&exported_after(retime(1500)));
        let video = &value["tracks"]["children"][0]["children"][1];
        assert_eq!(video["effects"][0]["time_scalar"], 1.5);
        // 32 frames at 1.5x read 48.
        assert_eq!(video["source_range"]["duration"]["value"], 48.0);
    }

    #[test]
    fn speed_is_also_carried_in_studios_metadata_so_an_importer_gets_the_document_back() {
        let value = parsed(&exported_after(retime(2000)));
        let video = &value["tracks"]["children"][0]["children"][1];
        assert_eq!(video["metadata"]["studio"]["speed"], 2000);
    }

    #[test]
    fn fades_gain_and_effects_ride_in_studios_metadata_only() {
        let text = exported_after(|video, audio| {
            vec![
                EditCommand::SetClipsFade {
                    clip_ids: vec![video],
                    fade_in: Some(6),
                    fade_out: Some(9),
                },
                EditCommand::SetClipsGain {
                    clip_ids: vec![audio],
                    gain: -4500,
                },
                EditCommand::SetClipsEffect {
                    clip_ids: vec![video],
                    effect: Effect::Blur { radius: 2500 },
                },
            ]
        });
        let value = parsed(&text);
        let video = &value["tracks"]["children"][0]["children"][1];
        let sound = &value["tracks"]["children"][1]["children"][1];
        assert_eq!(video["metadata"]["studio"]["fadeIn"], 6);
        assert_eq!(video["metadata"]["studio"]["fadeOut"], 9);
        assert_eq!(
            video["metadata"]["studio"]["effects"],
            json!([{"type": "blur", "radius": 2500}])
        );
        // The fade is the same on the sound, because it reached the whole pair.
        assert_eq!(sound["metadata"]["studio"]["fadeIn"], 6);
        assert_eq!(sound["metadata"]["studio"]["gain"], -4500);
        assert!(video["metadata"]["studio"]["gain"].is_null());
        // None of it is an OTIO effect a reader would act on, and none is a retime.
        assert_eq!(video["effects"], json!([]));
        assert_eq!(sound["effects"], json!([]));
        assert!(!text.contains("LinearTimeWarp"));
        // The clips that were not touched say nothing.
        let other = &value["tracks"]["children"][0]["children"][3];
        assert!(other["metadata"]["studio"]["fadeIn"].is_null());
    }

    #[test]
    fn a_clip_at_normal_speed_after_a_retime_back_exports_the_file_it_always_did() {
        let mut project = sample_edit();
        let base = export(&project, project.first_sequence());
        let video = project.first_sequence().tracks[0].clips[0].id;
        for speed in [2000, 1000] {
            project = crate::edit::apply(
                &project,
                &EditCommand::SetClipsSpeed {
                    clip_ids: vec![video],
                    speed,
                },
            )
            .unwrap()
            .0;
        }
        // Nothing of the retime is left in the file.
        assert_eq!(export(&project, project.first_sequence()), base);
    }

    #[test]
    fn a_centred_transition_is_written_with_the_cut_where_it_was_put() {
        use crate::edit::{apply, EditCommand, TrackChoice};
        use crate::testing::{media_with_av, project_with};
        let mut project = project_with(vec![media_with_av(10)]);
        let (sequence_id, media_id) = (project.first_sequence().id, project.media[0].id);
        let v1 = project.first_sequence().tracks[0].id;
        for start in [0, 48] {
            project = apply(
                &project,
                &EditCommand::InsertMedia {
                    sequence_id,
                    media_id,
                    start,
                    source_start: 24,
                    duration: Some(48),
                    video_track: TrackChoice::Track(v1),
                    audio_track: TrackChoice::Skip,
                },
            )
            .unwrap()
            .0;
        }
        let second = project.first_sequence().tracks[0].clips[1].id;
        project = apply(
            &project,
            &EditCommand::SetClipsTransition {
                clip_ids: vec![second],
                frames: 12,
                kind: None,
                align: None,
            },
        )
        .unwrap()
        .0;
        let value: Value =
            serde_json::from_str(&export(&project, project.first_sequence())).unwrap();
        let children = &value["tracks"]["children"][0]["children"];
        // Six frames either side of the cut, and each clip the length it has with a
        // plain cut there: the document rolled the edit back, the file does not.
        assert_eq!(children[1]["transition_type"], "SMPTE_Dissolve");
        assert_eq!(children[1]["in_offset"]["value"], 6.0);
        assert_eq!(children[1]["out_offset"]["value"], 6.0);
        for (child, start) in [(0, 24.0), (2, 24.0)] {
            let range = &children[child]["source_range"];
            assert_eq!(range["start_time"]["value"], start);
            assert_eq!(range["duration"]["value"], 48.0);
        }
    }
}
