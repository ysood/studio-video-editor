//! The render plan's tests, which read the whole of it: a plan is one argument
//! vector and the modules only divide who contributes to it.

use super::*;
use crate::edit::EditCommand;
use crate::ids::ClipId;
use crate::model::{Milli, Offset, Scale, MILLI};
use crate::testing::sample_edit;

fn h264() -> RenderSettings {
    RenderSettings::new(VideoCodec::H264)
}

#[test]
fn plans_one_input_per_enabled_clip() {
    let project = sample_edit();
    let plan = plan(
        &project,
        project.first_sequence(),
        &h264(),
        Path::new("/out/cut.mp4"),
    )
    .unwrap();
    // Two lavfi bases plus two video and two audio clip inputs.
    assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 6);
    assert_eq!(plan.duration_frames, 124);
    assert_eq!(plan.args.last().unwrap(), "file:/out/cut.mp4");
    let graph = &plan.args[plan
        .args
        .iter()
        .position(|a| a == "-filter_complex")
        .unwrap()
        + 1];
    assert!(
        graph.contains("setpts=PTS-STARTPTS+round(0.500000/TB)"),
        "{graph}"
    );
    assert!(graph.contains("adelay=24000S:all=1"), "{graph}");
    assert!(graph.contains("amix=inputs=3"));
}

#[test]
fn seeks_to_source_start() {
    let project = sample_edit();
    let plan = plan(
        &project,
        project.first_sequence(),
        &h264(),
        Path::new("/out/cut.mp4"),
    )
    .unwrap();
    let seeks: Vec<_> = plan
        .args
        .windows(2)
        .filter(|w| w[0] == "-ss")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(seeks, vec!["0.250000", "0.000000", "0.250000", "0.000000"]);
}

#[test]
fn disabled_tracks_are_left_out() {
    let mut project = sample_edit();
    project.first_sequence_mut().tracks[1].enabled = false;
    let plan = plan(
        &project,
        project.first_sequence(),
        &h264(),
        Path::new("/out/cut.mp4"),
    )
    .unwrap();
    assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 4);
}

#[test]
fn empty_timeline_is_an_error() {
    let project = crate::testing::project_with(vec![]);
    assert_eq!(
        plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("/out/x.mp4")
        ),
        Err(RenderError::EmptyTimeline)
    );
}

#[test]
fn ntsc_sample_offsets_are_exact() {
    // 24 frames at 24000/1001 last exactly 1.001 s, which is 48_048 samples at 48 kHz.
    assert_eq!(samples(Rational::new(24000, 1001), 24, 48_000), 48_048);
}

/// The filter graph for `sample_edit` after transforming its first V1 clip. The
/// command is built from the clip id, because ids are fresh on every fixture.
fn with_transform(build: impl FnOnce(ClipId) -> EditCommand) -> String {
    let project = sample_edit();
    let command = build(project.first_sequence().tracks[0].clips[0].id);
    let project = crate::edit::apply(&project, &command).unwrap().0;
    let plan = plan(
        &project,
        project.first_sequence(),
        &h264(),
        Path::new("/out/cut.mp4"),
    )
    .unwrap();
    let i = plan
        .args
        .iter()
        .position(|a| a == "-filter_complex")
        .unwrap();
    plan.args[i + 1].clone()
}

/// A command that changes nothing, for checking the untransformed graph.
fn untouched(clip: ClipId) -> EditCommand {
    EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: None,
        rotation: None,
        anchor: None,
        opacity: None,
    }
}

#[test]
fn an_untransformed_clip_runs_the_filters_it_always_did() {
    let graph = with_transform(untouched);
    assert!(!graph.contains("rotate="), "{graph}");
    assert!(!graph.contains("colorchannelmixer"), "{graph}");
    // One scale per video clip: the fit, and no transform pass on top of it.
    assert_eq!(graph.matches("scale=").count(), 2, "{graph}");
    assert!(graph.contains("overlay=x=(W-w)/2:y=(H-h)/2:"), "{graph}");
}

#[test]
fn a_clip_is_overlaid_at_its_own_size_so_the_layer_under_it_shows() {
    // The old graph padded every clip out to the frame with opaque black, which made
    // the highest track cover everything below it. Nothing may pad any more.
    let graph = with_transform(untouched);
    assert!(!graph.contains("pad="), "{graph}");
}

#[test]
fn scale_rotation_and_opacity_each_add_their_filter() {
    let graph = with_transform(|clip| EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: Some(Scale { x: 500, y: 250 }),
        rotation: Some(30 * MILLI),
        anchor: None,
        opacity: Some(800),
    });
    assert!(graph.contains("trunc(iw*0.500000/2)*2"), "{graph}");
    assert!(graph.contains("trunc(ih*0.250000/2)*2"), "{graph}");
    assert!(graph.contains("rotate=0.523598776"), "{graph}");
    assert!(graph.contains("c=none"), "transparent corners: {graph}");
    assert!(graph.contains("colorchannelmixer=aa=0.800000"), "{graph}");
}

#[test]
fn position_shifts_the_overlay_from_the_centre() {
    let graph = with_transform(|clip| EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: Some(Offset {
            x: 40 * MILLI,
            y: -10 * MILLI,
        }),
        scale: None,
        rotation: None,
        anchor: None,
        opacity: None,
    });
    assert!(
        graph.contains("overlay=x=(W-w)/2+40.000:y=(H-h)/2-10.000:"),
        "{graph}"
    );
}

#[test]
fn rotation_turns_about_the_anchor_not_the_centre() {
    // An anchor 100 px right of centre, scaled by half, is 50 px out in the scaled
    // picture. Turning 30 degrees clockwise about it moves the picture's centre by
    // (50cos30, 50sin30) = (43.3, 25), and the overlay takes that back off.
    let graph = with_transform(|clip| EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: Some(Scale { x: 500, y: 500 }),
        rotation: Some(30 * MILLI),
        anchor: Some(Offset {
            x: 100 * MILLI,
            y: 0,
        }),
        opacity: None,
    });
    assert!(
        graph.contains("overlay=x=(W-w)/2-43.301:y=(H-h)/2-25.000:"),
        "{graph}"
    );
}

#[test]
fn an_anchor_alone_moves_the_picture() {
    // Premiere's convention: position places the anchor, so pulling the anchor to
    // the right slides the picture left to keep the anchor where position put it.
    let graph = with_transform(|clip| EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: None,
        rotation: None,
        anchor: Some(Offset {
            x: 100 * MILLI,
            y: 0,
        }),
        opacity: None,
    });
    assert!(graph.contains("overlay=x=(W-w)/2-100.000:"), "{graph}");
}

// ---- speed, fades, level, effects and render controls ----

use crate::effect::{Effect, Rgb};

const OUT: &str = "/out/cut.mp4";

/// `sample_edit` after the commands `build` returns, which gets the ids of the
/// first picture clip and the first sound clip (both 12..60 on the timeline).
fn edited(build: impl FnOnce(ClipId, ClipId) -> Vec<EditCommand>) -> Project {
    let mut project = sample_edit();
    let tracks = &project.first_sequence().tracks;
    let (video, audio) = (tracks[0].clips[0].id, tracks[1].clips[0].id);
    for command in build(video, audio) {
        project = crate::edit::apply(&project, &command)
            .unwrap_or_else(|e| panic!("{command:?}: {e}"))
            .0;
    }
    project
}

fn planned(project: &Project, settings: &RenderSettings) -> RenderPlan {
    plan(project, project.first_sequence(), settings, Path::new(OUT)).unwrap()
}

fn graph_of(plan: &RenderPlan) -> String {
    let i = plan
        .args
        .iter()
        .position(|a| a == "-filter_complex")
        .unwrap();
    plan.args[i + 1].clone()
}

fn graph(project: &Project) -> String {
    graph_of(&planned(project, &h264()))
}

/// What the filter chain between `from` and the label that ends it is, such as
/// `[2:v]` to `[v2]`: the filters one clip goes through before it is stacked or
/// mixed.
fn chain<'a>(graph: &'a str, from: &str, to: &str) -> &'a str {
    let begin = graph
        .find(from)
        .unwrap_or_else(|| panic!("{from} in {graph}"))
        + from.len();
    let end = begin
        + graph[begin..]
            .find(to)
            .unwrap_or_else(|| panic!("{to} in {graph}"));
    &graph[begin..end]
}

/// The first picture clip's chain (input 2) and the first sound clip's (input 4).
fn video_chain_of(graph: &str) -> &str {
    chain(graph, "[2:v]", "[v2]")
}

fn audio_chain_of(graph: &str) -> &str {
    chain(graph, "[4:a]", "[a4]")
}

fn joined(plan: &RenderPlan) -> String {
    plan.args.join(" ")
}

fn speed(clip: ClipId, speed: Milli) -> EditCommand {
    EditCommand::SetClipsSpeed {
        clip_ids: vec![clip],
        speed,
    }
}

fn set_effect(clip: ClipId, effect: Effect) -> EditCommand {
    EditCommand::SetClipsEffect {
        clip_ids: vec![clip],
        effect,
    }
}

fn settings_with(build: impl FnOnce(&mut RenderSettings)) -> RenderSettings {
    let mut settings = h264();
    build(&mut settings);
    settings
}

fn invalid_settings(result: Result<RenderPlan, RenderError>) -> String {
    match result {
        Err(RenderError::InvalidSettings(why)) => why,
        other => panic!("expected InvalidSettings, got {other:?}"),
    }
}

#[test]
fn the_graph_of_a_project_nothing_was_done_to_is_exactly_the_one_it_always_was() {
    let graph = graph(&sample_edit());
    let picture = |input: usize, at: &str| {
        format!(
            "[{input}:v]fps=24/1,scale=1920:1080:force_original_aspect_ratio=decrease,\
             setsar=1,format=yuva420p,setpts=PTS-STARTPTS+round({at}/TB)[v{input}];"
        )
    };
    let sound = |input: usize, delay: u32| {
        format!(
            "[{input}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,\
             asetpts=PTS-STARTPTS,adelay={delay}S:all=1[a{input}];"
        )
    };
    let overlay = |under: &str, input: usize| {
        format!(
            "[{under}][v{input}]overlay=x=(W-w)/2:y=(H-h)/2:eval=init:eof_action=pass:\
             format=auto[s{input}];"
        )
    };
    let expected = format!(
        "{}{}{}{}{}{}[s3]format=yuv420p[vout];\
         [1:a][a4][a5]amix=inputs=3:duration=first:dropout_transition=0:normalize=0[aout]",
        picture(2, "0.500000"),
        overlay("0:v", 2),
        picture(3, "4.166667"),
        overlay("s2", 3),
        sound(4, 24_000),
        sound(5, 200_000),
    );
    assert_eq!(graph, expected);
}

#[test]
fn nothing_new_appears_in_the_graph_of_a_clip_that_asks_for_nothing() {
    let graph = graph(&sample_edit());
    for filter in [
        "setpts=(PTS",
        "fade=",
        "afade",
        "volume",
        "atempo",
        "yadif",
        "hqdn3d",
        "deshake",
        "eq=",
        "lut3d",
        "gblur",
        "unsharp",
        "chromakey",
        "pan=",
        "loudnorm",
    ] {
        assert!(!graph.contains(filter), "{filter} in {graph}");
    }
}

#[test]
fn a_clip_at_normal_speed_after_a_retime_back_is_the_old_graph_again() {
    let base = graph(&sample_edit());
    let project = edited(|video, _| vec![speed(video, 2 * MILLI), speed(video, MILLI)]);
    assert_eq!(graph(&project), base);
}

#[test]
fn speed_retimes_the_picture_with_setpts_before_the_frame_rate_conform() {
    for (factor, expected) in [
        (2 * MILLI, "0.500000"),
        (MILLI / 2, "2.000000"),
        (MILLI / 4, "4.000000"),
        (4 * MILLI, "0.250000"),
        (16 * MILLI, "0.062500"),
    ] {
        let project = edited(|video, _| vec![speed(video, factor)]);
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        assert!(
            picture.starts_with(&format!("setpts=(PTS-STARTPTS)*{expected},fps=24/1")),
            "{factor}: {picture}"
        );
    }
}

#[test]
fn speed_does_not_retime_a_still_image() {
    let mut project = crate::testing::project_with(vec![crate::testing::still_image()]);
    let (media, sequence, v1) = (
        project.media[0].id,
        project.first_sequence().id,
        project.first_sequence().tracks[0].id,
    );
    project = crate::edit::apply(
        &project,
        &EditCommand::InsertMedia {
            sequence_id: sequence,
            media_id: media,
            start: 0,
            source_start: 0,
            duration: Some(48),
            video_track: crate::edit::TrackChoice::Track(v1),
            audio_track: crate::edit::TrackChoice::Skip,
        },
    )
    .unwrap()
    .0;
    let clip = project.first_sequence().tracks[0].clips[0].id;
    project = crate::edit::apply(&project, &speed(clip, 4 * MILLI))
        .unwrap()
        .0;
    let graph =
        graph_of(&plan(&project, project.first_sequence(), &h264(), Path::new(OUT)).unwrap());
    assert!(!graph.contains("setpts=(PTS"), "{graph}");
}

#[test]
fn speed_chains_atempo_so_that_each_stays_between_half_and_double() {
    let cases: [(Milli, Vec<&str>); 6] = [
        (MILLI / 4, vec!["atempo=0.5", "atempo=0.500000"]),
        (MILLI / 2, vec!["atempo=0.500000"]),
        (2 * MILLI, vec!["atempo=2.000000"]),
        (4 * MILLI, vec!["atempo=2.0", "atempo=2.000000"]),
        (
            16 * MILLI,
            vec!["atempo=2.0", "atempo=2.0", "atempo=2.0", "atempo=2.000000"],
        ),
        (1500, vec!["atempo=1.500000"]),
    ];
    for (factor, expected) in cases {
        let project = edited(|video, _| vec![speed(video, factor)]);
        let graph = graph(&project);
        let sound = audio_chain_of(&graph);
        let found: Vec<&str> = sound
            .split(',')
            .filter(|f| f.starts_with("atempo"))
            .collect();
        assert_eq!(found, expected, "{factor}: {sound}");
        // After the timestamps are reset and before the delay that places it.
        let tempo = sound.find("atempo").unwrap();
        assert!(
            sound.find("asetpts=PTS-STARTPTS").unwrap() < tempo,
            "{sound}"
        );
        assert!(tempo < sound.find("adelay").unwrap(), "{sound}");
    }
}

#[test]
fn no_atempo_at_normal_speed() {
    let project = edited(|video, _| vec![speed(video, 2 * MILLI), speed(video, MILLI)]);
    assert!(!graph(&project).contains("atempo"));
}

#[test]
fn a_retimed_clip_reads_the_media_it_shows_and_places_it_by_its_timeline_length() {
    // 48 frames from media frame 6 at 2x: 24 frames on the timeline starting at 12,
    // reading 2 s of media from 0.25 s.
    let project = edited(|video, _| vec![speed(video, 2 * MILLI)]);
    let plan = planned(&project, &h264());
    let first = plan.args.iter().position(|a| a == "-ss").unwrap();
    assert_eq!(
        &plan.args[first..first + 4],
        ["-ss", "0.250000", "-t", "2.000000"]
    );
    let graph = graph_of(&plan);
    assert!(
        video_chain_of(&graph).ends_with("setpts=PTS-STARTPTS+round(0.500000/TB)"),
        "still placed at 12 frames"
    );
    // The mix runs to the end of the longest clip, which is the other one.
    assert_eq!(plan.duration_frames, 124);
}

#[test]
fn gain_adds_a_volume_in_decibels_to_the_sound_only() {
    let project = edited(|_, audio| {
        vec![EditCommand::SetClipsGain {
            clip_ids: vec![audio],
            gain: -6000,
        }]
    });
    let graph = graph(&project);
    let sound = audio_chain_of(&graph);
    assert!(sound.contains(",volume=-6.000dB,"), "{sound}");
    assert!(!video_chain_of(&graph).contains("volume"));
    // Only the first sound clip was changed.
    assert_eq!(graph.matches("volume").count(), 1, "{graph}");

    let project = edited(|_, audio| {
        vec![EditCommand::SetClipsGain {
            clip_ids: vec![audio],
            gain: 3500,
        }]
    });
    assert!(audio_chain_of(&graph_of(&planned(&project, &h264()))).contains("volume=3.500dB"));
}

#[test]
fn gain_comes_after_the_retime_and_before_the_effects() {
    let project = edited(|video, audio| {
        vec![
            speed(video, 2 * MILLI),
            EditCommand::SetClipsGain {
                clip_ids: vec![audio],
                gain: -3000,
            },
            set_effect(audio, Effect::Pan { balance: 400 }),
        ]
    });
    let graph = graph(&project);
    let sound = audio_chain_of(&graph);
    let at = |needle: &str| {
        sound
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}: {sound}"))
    };
    assert!(at("atempo") < at("volume"));
    assert!(at("volume") < at("pan="));
}

#[test]
fn fades_are_written_on_the_alpha_of_the_picture_and_the_level_of_the_sound() {
    // 48 frames, 12 in and 6 out: a half second in, and the last quarter second
    // starting at 1.75 s.
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(12),
            fade_out: Some(6),
        }]
    });
    let graph = graph(&project);
    let picture = video_chain_of(&graph);
    assert!(
        picture.contains("fade=t=in:st=0:d=0.500000:alpha=1,fade=t=out:st=1.750000:d=0.250000:alpha=1,setpts=PTS-STARTPTS+round(0.500000/TB)"),
        "{picture}"
    );
    let sound = audio_chain_of(&graph);
    assert!(
        sound.contains(
            "afade=t=in:st=0:d=0.500000,afade=t=out:st=1.750000:d=0.250000,adelay=24000S"
        ),
        "{sound}"
    );
    // The other clips have none.
    assert_eq!(graph.matches("alpha=1").count(), 2, "{graph}");
    assert_eq!(graph.matches("afade").count(), 2, "{graph}");
}

#[test]
fn a_fade_in_alone_leaves_out_the_fade_out_and_the_other_way_round() {
    let only_in = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(24),
            fade_out: None,
        }]
    });
    let g = graph(&only_in);
    assert!(g.contains("fade=t=in:st=0:d=1.000000:alpha=1"));
    assert!(!g.contains("fade=t=out"));
    let only_out = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: None,
            fade_out: Some(24),
        }]
    });
    let g = graph(&only_out);
    assert!(g.contains("fade=t=out:st=1.000000:d=1.000000:alpha=1"));
    assert!(!g.contains("fade=t=in"));
    assert!(g.contains("afade=t=out:st=1.000000:d=1.000000"));
}

#[test]
fn a_fade_is_timed_in_the_clip_and_then_the_clip_is_placed() {
    // Placed last: a fade at "0 s" has to mean the clip's own first frame, not the
    // frame the timeline's first clip begins on.
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(12),
            fade_out: None,
        }]
    });
    let graph = graph(&project);
    let picture = video_chain_of(&graph);
    assert!(picture.find("fade=").unwrap() < picture.rfind("setpts=PTS-STARTPTS+").unwrap());
}

#[test]
fn each_effect_adds_its_own_filter_with_the_expected_numbers() {
    let cases: Vec<(Effect, &str)> = vec![
        (Effect::Deinterlace, "yadif"),
        (
            Effect::Denoise { strength: 500 },
            "hqdn3d=4.000:3.000:6.000:4.500",
        ),
        (Effect::Stabilize, "deshake"),
        (
            Effect::Color {
                brightness: 300,
                contrast: 1200,
                saturation: 0,
                gamma: 1500,
            },
            "eq=brightness=0.300:contrast=1.200:saturation=0.000:gamma=1.500",
        ),
        (
            Effect::Lut {
                path: "/luts/Film Look.cube".into(),
            },
            "lut3d=file='/luts/Film Look.cube'",
        ),
        (Effect::Blur { radius: 2500 }, "gblur=sigma=2.500"),
        (Effect::Sharpen { amount: 1500 }, "unsharp=5:5:1.500:5:5:0"),
        (
            Effect::ChromaKey {
                color: Rgb { r: 0, g: 255, b: 0 },
                similarity: 300,
                blend: 100,
            },
            "chromakey=0x00FF00:0.300:0.100",
        ),
    ];
    for (effect, filter) in cases {
        let project = edited(|video, _| vec![set_effect(video, effect.clone())]);
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        assert!(
            picture.split(',').any(|f| f == filter),
            "{effect:?}: {filter} not in {picture}"
        );
        // Only on the clip it was set on.
        assert_eq!(graph.matches(filter).count(), 1, "{effect:?}");
    }
}

#[test]
fn the_key_colour_is_written_in_upper_case_hex_with_every_digit() {
    let project = edited(|video, _| {
        vec![set_effect(
            video,
            Effect::ChromaKey {
                color: Rgb {
                    r: 1,
                    g: 171,
                    b: 15,
                },
                similarity: 1000,
                blend: 0,
            },
        )]
    });
    assert!(graph(&project).contains("chromakey=0x01AB0F:1.000:0.000"));
}

#[test]
fn the_sound_effects_add_their_own_filters() {
    let cases = [
        (
            Effect::Pan { balance: -500 },
            "pan=stereo|c0=1.000*c0|c1=0.500*c1",
        ),
        (
            Effect::Pan { balance: 250 },
            "pan=stereo|c0=0.750*c0|c1=1.000*c1",
        ),
        (
            Effect::Pan { balance: 1000 },
            "pan=stereo|c0=0.000*c0|c1=1.000*c1",
        ),
    ];
    for (effect, filter) in cases {
        let project = edited(|_, audio| vec![set_effect(audio, effect.clone())]);
        let graph = graph(&project);
        assert!(
            audio_chain_of(&graph).split(',').any(|f| f == filter),
            "{effect:?}: {}",
            audio_chain_of(&graph)
        );
    }
    let project = edited(|_, audio| {
        vec![set_effect(
            audio,
            Effect::Loudness {
                target_lufs: -14_000,
            },
        )]
    });
    let graph = graph(&project);
    // The normaliser hands back 192 kHz, so the rate is set again straight after.
    assert!(
        audio_chain_of(&graph).contains("loudnorm=I=-14.0:TP=-1.5:LRA=11,aresample=48000,adelay"),
        "{}",
        audio_chain_of(&graph)
    );
}

#[test]
fn picture_effects_apply_in_the_documented_order_whatever_order_they_were_set_in() {
    let all = vec![
        Effect::ChromaKey {
            color: Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        },
        Effect::Sharpen { amount: 1000 },
        Effect::Blur { radius: 2000 },
        Effect::Lut {
            path: "/luts/a.cube".into(),
        },
        Effect::Color {
            brightness: 100,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        },
        Effect::Stabilize,
        Effect::Denoise { strength: 400 },
        Effect::Deinterlace,
    ];
    let mut reversed = all.clone();
    reversed.reverse();
    let order = [
        "yadif",
        "fps=",
        "hqdn3d",
        "deshake",
        "scale=",
        "setsar=1",
        "eq=",
        "lut3d",
        "gblur",
        "unsharp",
        "format=yuva420p",
        "chromakey",
        "setpts=PTS-STARTPTS+",
    ];
    let mut graphs = Vec::new();
    for effects in [all, reversed] {
        let project = edited(|video, _| {
            effects
                .iter()
                .map(|e| set_effect(video, e.clone()))
                .collect()
        });
        let graph = graph(&project);
        let picture = video_chain_of(&graph);
        let mut last = 0;
        for needle in order {
            let at = picture[last..]
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} after {last} in {picture}"));
            last += at + needle.len();
        }
        graphs.push(graph);
    }
    assert_eq!(graphs[0], graphs[1], "the same document, the same graph");
}

#[test]
fn the_key_comes_before_a_rotation_and_fades_come_after_it() {
    let project = edited(|video, _| {
        vec![
            set_effect(
                video,
                Effect::ChromaKey {
                    color: Rgb { r: 0, g: 255, b: 0 },
                    similarity: 300,
                    blend: 100,
                },
            ),
            EditCommand::SetClipsTransform {
                clip_ids: vec![video],
                position: None,
                scale: None,
                rotation: Some(10 * MILLI),
                anchor: None,
                opacity: Some(800),
            },
            EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(6),
                fade_out: None,
            },
        ]
    });
    let graph = graph(&project);
    let picture = video_chain_of(&graph);
    let at = |needle: &str| {
        picture
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}: {picture}"))
    };
    assert!(at("chromakey") < at("rotate="));
    assert!(at("rotate=") < at("colorchannelmixer"));
    assert!(at("colorchannelmixer") < at("fade=t=in"));
}

#[test]
fn sound_effects_come_before_the_fades_that_shape_them() {
    let project = edited(|video, audio| {
        vec![
            EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(6),
                fade_out: None,
            },
            set_effect(audio, Effect::Pan { balance: 300 }),
        ]
    });
    let graph = graph(&project);
    let sound = audio_chain_of(&graph);
    assert!(
        sound.find("pan=").unwrap() < sound.find("afade").unwrap(),
        "{sound}"
    );
}

#[test]
fn a_range_renders_only_the_clips_that_overlap_it() {
    let project = sample_edit();
    // The first pair is 12..60 and the second 100..124.
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 30, end: 70 });
    });
    let plan = planned(&project, &settings);
    // Two lavfi bases and the first pair's two inputs.
    assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 4);
    assert_eq!(plan.duration_frames, 40);
    assert_eq!(plan.duration_us, 1_666_667);
    let graph = graph_of(&plan);
    assert!(graph.contains("amix=inputs=2"), "{graph}");
    assert!(!graph.contains("[5:a]"), "{graph}");
}

#[test]
fn a_range_reports_its_own_length_not_the_timelines() {
    let project = sample_edit();
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 24, end: 48 });
    });
    let plan = planned(&project, &settings);
    assert_eq!((plan.duration_frames, plan.duration_us), (24, 1_000_000));
    let joined = joined(&plan);
    // The black canvas, the silent bed and the output are all one second long.
    assert!(joined.contains("d=1.000000"), "{joined}");
    assert!(joined.contains("-t 1.000000 -i anullsrc"), "{joined}");
    assert!(joined.contains("-r 24/1 -t 1.000000"), "{joined}");
}

#[test]
fn a_range_that_starts_inside_a_clip_seeks_into_its_media_and_places_it_at_zero() {
    let project = sample_edit();
    // 12..60 starting at media frame 6; the range begins 18 frames in and takes the
    // rest of the clip.
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 30, end: 70 });
    });
    let plan = planned(&project, &settings);
    let seeks: Vec<_> = plan
        .args
        .windows(4)
        .filter(|w| w[0] == "-ss")
        .map(|w| (w[1].as_str(), w[3].as_str()))
        .collect();
    // Media frame 6 + 18 = 24 is one second; the 30 frames left last 1.25 s.
    assert_eq!(
        seeks,
        vec![("1.000000", "1.250000"), ("1.000000", "1.250000")]
    );
    let graph = graph_of(&plan);
    assert!(
        video_chain_of(&graph).ends_with("setpts=PTS-STARTPTS+round(0.000000/TB)"),
        "{graph}"
    );
    assert!(
        // Only one picture clip is in range, so the sound is the next input.
        chain(&graph, "[3:a]", "[a3]").ends_with("adelay=0S:all=1"),
        "{graph}"
    );
}

#[test]
fn a_range_that_reaches_a_later_clip_places_it_relative_to_the_range() {
    let project = sample_edit();
    let settings = settings_with(|s| {
        s.range = Some(FrameRange {
            start: 50,
            end: 110,
        });
    });
    let plan = planned(&project, &settings);
    let graph = graph_of(&plan);
    // The first clip's last ten frames, then the second clip's first ten, 50 frames
    // after the range begins.
    assert_eq!(plan.args.iter().filter(|a| *a == "-i").count(), 6);
    let seeks: Vec<_> = plan
        .args
        .windows(4)
        .filter(|w| w[0] == "-ss")
        .map(|w| (w[1].as_str(), w[3].as_str()))
        .collect();
    // 6 + 38 = 44 frames is 1.833333 s; ten frames last 0.416667 s.
    assert_eq!(seeks[0], ("1.833333", "0.416667"),);
    assert_eq!(seeks[1], ("0.000000", "0.416667"));
    assert!(
        graph.contains("setpts=PTS-STARTPTS+round(2.083333/TB)"),
        "{graph}"
    );
    assert!(graph.contains("adelay=100000S:all=1"), "{graph}");
}

#[test]
fn a_range_past_the_last_clip_is_cut_short_at_the_end_of_the_timeline() {
    let project = sample_edit();
    let settings = settings_with(|s| {
        s.range = Some(FrameRange {
            start: 100,
            end: 1_000_000,
        });
    });
    let plan = planned(&project, &settings);
    assert_eq!(plan.duration_frames, 24);
}

#[test]
fn a_range_of_the_whole_timeline_is_the_same_render_as_none() {
    let project = sample_edit();
    let whole = settings_with(|s| s.range = Some(FrameRange { start: 0, end: 124 }));
    assert_eq!(planned(&project, &whole), planned(&project, &h264()));
}

#[test]
fn a_range_that_cuts_a_fade_times_it_on_the_clips_own_clock() {
    // A fade in 12 frames long, entered 6 frames in, has to start half way up, so the
    // stretch's first frame is put 6 frames into the clip for the fade to count from.
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(12),
            fade_out: Some(12),
        }]
    });
    // The clip is 12..60; the range takes 18..54, 6 frames in and 36 long.
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 18, end: 54 });
    });
    let graph = graph_of(&planned(&project, &settings));
    let picture = video_chain_of(&graph);
    // The fade out begins 36 frames into the clip, which is 1.5 s, whatever the range.
    assert!(
        picture.contains(
            "setpts=PTS-STARTPTS+round(0.250000/TB),fade=t=in:st=0:d=0.500000:alpha=1,\
             fade=t=out:st=1.500000:d=0.500000:alpha=1,setpts=PTS-STARTPTS+round(0.000000/TB)"
        ),
        "{picture}"
    );
    // Only one picture clip is in range, so the sound is the next input. It is put
    // back on the output's clock before it is delayed, because the mix reads that.
    let sound = chain(&graph, "[3:a]", "[a3]");
    assert!(
        sound.contains(
            "asetpts=PTS-STARTPTS+round(0.250000/TB),afade=t=in:st=0:d=0.500000,\
             afade=t=out:st=1.500000:d=0.500000,asetpts=PTS-STARTPTS,adelay=0S:all=1"
        ),
        "{sound}"
    );
}

#[test]
fn a_range_that_begins_inside_a_fade_out_fades_what_is_left_of_it() {
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: None,
            fade_out: Some(12),
        }]
    });
    // The clip is 12..60 and its fade out is 48..60. The range 50..60 is inside it.
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 50, end: 60 });
    });
    let graph = graph_of(&planned(&project, &settings));
    let picture = video_chain_of(&graph);
    assert!(
        picture.contains(
            "setpts=PTS-STARTPTS+round(1.583333/TB),fade=t=out:st=1.500000:d=0.500000:alpha=1"
        ),
        "{picture}"
    );
    assert!(!picture.contains("fade=t=in"), "{picture}");
}

#[test]
fn a_still_inside_a_fade_is_timed_on_the_clips_own_clock() {
    // Frame 20 is 8 frames into a clip whose fade in lasts 12, so the one frame of
    // the still has to be a third of a second into the fade, not at its start.
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(12),
            fade_out: None,
        }]
    });
    let joined = still_of(&project, 20, "/out/a.png").unwrap().join(" ");
    assert!(
        joined.contains("setpts=PTS-STARTPTS+round(0.333333/TB),fade=t=in:st=0:d=0.500000:alpha=1"),
        "{joined}"
    );
    // Past the fade there is nothing to time.
    let joined = still_of(&project, 30, "/out/a.png").unwrap().join(" ");
    assert!(!joined.contains("fade="), "{joined}");
}

#[test]
fn a_range_that_does_not_reach_a_fade_leaves_it_out() {
    let project = edited(|video, _| {
        vec![EditCommand::SetClipsFade {
            clip_ids: vec![video],
            fade_in: Some(6),
            fade_out: Some(6),
        }]
    });
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 30, end: 40 });
    });
    let graph = graph_of(&planned(&project, &settings));
    assert!(!graph.contains("fade"), "{graph}");
}

#[test]
fn a_range_of_a_retimed_clip_reads_the_media_that_stretch_of_timeline_shows() {
    // 12..36 at 2x from media frame 6. The range is 18..30: 6 frames in, 12 long,
    // so it begins at media frame 6 + 12 = 18 (0.75 s) and reads 24 frames (1 s).
    let project = edited(|video, _| vec![speed(video, 2 * MILLI)]);
    let settings = settings_with(|s| {
        s.range = Some(FrameRange { start: 18, end: 30 });
    });
    let plan = planned(&project, &settings);
    let first = plan.args.iter().position(|a| a == "-ss").unwrap();
    assert_eq!(
        &plan.args[first..first + 4],
        ["-ss", "0.750000", "-t", "1.000000"]
    );
}

#[test]
fn a_range_that_makes_no_sense_is_refused() {
    let project = sample_edit();
    let cases = [
        (
            FrameRange { start: -1, end: 10 },
            "has to end after it starts",
        ),
        (
            FrameRange { start: 10, end: 10 },
            "has to end after it starts",
        ),
        (
            FrameRange { start: 20, end: 10 },
            "has to end after it starts",
        ),
        (
            FrameRange {
                start: 124,
                end: 200,
            },
            "after the end",
        ),
        (
            FrameRange {
                start: 5000,
                end: 6000,
            },
            "after the end",
        ),
    ];
    for (range, why) in cases {
        let settings = settings_with(|s| s.range = Some(range));
        let result = plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new(OUT),
        );
        let message = invalid_settings(result);
        assert!(message.contains(why), "{range:?}: {message}");
    }
}

#[test]
fn an_empty_timeline_is_refused_even_with_a_range() {
    let project = crate::testing::project_with(vec![]);
    let settings = settings_with(|s| s.range = Some(FrameRange { start: 0, end: 10 }));
    assert_eq!(
        plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new(OUT)
        ),
        Err(RenderError::EmptyTimeline)
    );
}

#[test]
fn an_output_path_that_is_not_absolute_is_refused() {
    let project = sample_edit();
    assert!(matches!(
        plan(
            &project,
            project.first_sequence(),
            &h264(),
            Path::new("cut.mp4")
        ),
        Err(RenderError::RelativePath(_))
    ));
}

#[test]
fn a_media_path_that_is_not_absolute_is_refused() {
    let mut project = sample_edit();
    project.media[0].path = "shot.mov".into();
    assert_eq!(
        plan(&project, project.first_sequence(), &h264(), Path::new(OUT)),
        Err(RenderError::RelativePath("shot.mov".into()))
    );
}

#[test]
fn hardware_encoding_of_prores_is_refused_with_a_reason() {
    let project = sample_edit();
    for codec in [VideoCodec::ProRes422Hq, VideoCodec::ProRes422Proxy] {
        let settings = settings_with(|s| {
            s.codec = codec;
            s.encoder = Encoder::Hardware;
        });
        let why = invalid_settings(plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new("/out/cut.mov"),
        ));
        assert!(why.contains("ProRes"), "{why}");
    }
}

#[test]
fn a_title_is_written_as_one_metadata_argument() {
    let project = sample_edit();
    let settings = settings_with(|s| s.title = Some("  Final cut; -y /etc/x  ".into()));
    let plan = planned(&project, &settings);
    let at = plan.args.iter().position(|a| a == "-metadata").unwrap();
    assert_eq!(plan.args[at + 1], "title=Final cut; -y /etc/x");
    // Before the output, never after it.
    assert!(at < plan.args.len() - 1);
    assert_eq!(plan.args.last().unwrap(), "file:/out/cut.mp4");
}

#[test]
fn no_title_or_a_blank_one_writes_no_metadata() {
    let project = sample_edit();
    for title in [None, Some(String::new()), Some("   ".to_string())] {
        let settings = settings_with(|s| s.title = title.clone());
        assert!(!planned(&project, &settings)
            .args
            .contains(&"-metadata".to_string()));
    }
}

#[test]
fn a_title_with_a_line_break_or_other_control_character_is_refused() {
    let project = sample_edit();
    for title in ["two\nlines", "carriage\rreturn", "tab\there", "nul\0byte"] {
        let settings = settings_with(|s| s.title = Some(title.into()));
        let result = plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new(OUT),
        );
        invalid_settings(result);
    }
}

#[test]
fn a_title_is_at_most_256_characters_not_bytes() {
    let project = sample_edit();
    let fits = settings_with(|s| s.title = Some("é".repeat(256)));
    planned(&project, &fits);
    let long = settings_with(|s| s.title = Some("a".repeat(257)));
    invalid_settings(plan(
        &project,
        project.first_sequence(),
        &long,
        Path::new(OUT),
    ));
}

#[test]
fn a_start_timecode_is_written_for_the_container() {
    let project = sample_edit();
    let settings = settings_with(|s| s.start_timecode = Some(" 01:00:00:00 ".into()));
    let plan = planned(&project, &settings);
    let at = plan.args.iter().position(|a| a == "-timecode").unwrap();
    assert_eq!(plan.args[at + 1], "01:00:00:00");
}

#[test]
fn a_blank_start_timecode_writes_none() {
    let project = sample_edit();
    let settings = settings_with(|s| s.start_timecode = Some("  ".into()));
    assert!(!planned(&project, &settings)
        .args
        .contains(&"-timecode".to_string()));
}

#[test]
fn a_start_timecode_that_is_not_one_is_refused() {
    let project = sample_edit();
    // The sequence runs at 24 frames a second, so frame 24 does not exist.
    for bad in [
        "1:00",
        "00:00:00:24",
        "abc",
        "00:60:00:00",
        "00:00:00:00:00",
        "-",
    ] {
        let settings = settings_with(|s| s.start_timecode = Some(bad.into()));
        let why = invalid_settings(plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new(OUT),
        ));
        assert!(why.contains(bad), "{bad}: {why}");
    }
}

/// The encoder arguments of a plan: everything after the output rate and length.
fn encoder_of(plan: &RenderPlan) -> String {
    let at = plan.args.iter().rposition(|a| a == "-t").unwrap();
    // Skip the output's "-t <length>", stop before the output file.
    plan.args[at + 2..plan.args.len() - 1].join(" ")
}

#[test]
fn software_h264_follows_the_quality() {
    let project = sample_edit();
    let cases = [
        (
            Quality::Draft,
            "-c:v libx264 -preset veryfast -crf 28 -c:a aac -b:a 160k -movflags +faststart",
        ),
        (
            Quality::Standard,
            "-c:v libx264 -preset medium -crf 23 -c:a aac -b:a 256k -movflags +faststart",
        ),
        (
            Quality::High,
            "-c:v libx264 -preset medium -crf 18 -c:a aac -b:a 320k -movflags +faststart",
        ),
    ];
    for (quality, expected) in cases {
        let settings = settings_with(|s| s.quality = quality);
        assert_eq!(encoder_of(&planned(&project, &settings)), expected);
    }
}

#[test]
fn a_bitrate_takes_the_place_of_the_quality_and_caps_the_peak() {
    let project = sample_edit();
    let args_for = |settings: RenderSettings| {
        plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new("/out/cut.mp4"),
        )
        .unwrap()
        .args
    };
    for codec in [VideoCodec::H264, VideoCodec::Hevc] {
        let args = args_for(RenderSettings {
            video_kbps: Some(8000),
            audio_kbps: Some(192),
            keyframe_interval: Some(48),
            ..RenderSettings::new(codec)
        });
        assert!(
            !args.contains(&"-crf".to_string()),
            "no rate factor as well"
        );
        let after = |flag: &str| args[args.iter().position(|a| a == flag).unwrap() + 1].clone();
        assert_eq!(after("-b:v"), "8000k");
        assert_eq!(after("-maxrate"), "12000k");
        assert_eq!(after("-bufsize"), "16000k");
        assert_eq!(after("-b:a"), "192k");
        assert_eq!(after("-g"), "48");
    }
    // Left out, nothing about the encode changes.
    let plain = args_for(h264());
    assert!(plain.contains(&"-crf".to_string()));
    assert!(!plain.contains(&"-g".to_string()) && !plain.contains(&"-b:v".to_string()));
}

#[test]
fn a_rate_out_of_range_or_asked_of_prores_is_refused_with_a_reason() {
    let project = sample_edit();
    let refuse = |settings: RenderSettings| {
        invalid_settings(plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new("/out/cut.mov"),
        ))
    };
    assert!(refuse(settings_with(|s| s.video_kbps = Some(50))).contains("videoKbps"));
    assert!(refuse(settings_with(|s| s.audio_kbps = Some(4000))).contains("audioKbps"));
    assert!(refuse(settings_with(|s| s.keyframe_interval = Some(0))).contains("keyframeInterval"));
    let prores = RenderSettings {
        video_kbps: Some(8000),
        ..RenderSettings::new(VideoCodec::ProRes422Hq)
    };
    assert!(refuse(prores).contains("ProRes has no bitrate"));
}

#[test]
fn software_hevc_follows_the_quality_and_is_tagged_for_quicktime() {
    let project = sample_edit();
    let cases = [
        (Quality::Draft, "-c:v libx265 -preset veryfast -crf 30 -tag:v hvc1 -c:a aac -b:a 160k -movflags +faststart"),
        (Quality::Standard, "-c:v libx265 -preset medium -crf 26 -tag:v hvc1 -c:a aac -b:a 256k -movflags +faststart"),
        (Quality::High, "-c:v libx265 -preset medium -crf 22 -tag:v hvc1 -c:a aac -b:a 320k -movflags +faststart"),
    ];
    for (quality, expected) in cases {
        let settings = settings_with(|s| {
            s.codec = VideoCodec::Hevc;
            s.quality = quality;
        });
        assert_eq!(encoder_of(&planned(&project, &settings)), expected);
    }
}

#[test]
fn prores_picks_its_profile_and_ignores_the_quality() {
    let project = sample_edit();
    for quality in [Quality::Draft, Quality::Standard, Quality::High] {
        for (codec, profile) in [
            (VideoCodec::ProRes422Hq, "3"),
            (VideoCodec::ProRes422Proxy, "0"),
        ] {
            let settings = settings_with(|s| {
                s.codec = codec;
                s.quality = quality;
            });
            let plan = plan(
                &project,
                project.first_sequence(),
                &settings,
                Path::new("/out/cut.mov"),
            )
            .unwrap();
            assert_eq!(
                encoder_of(&plan),
                format!("-c:v prores_ks -profile:v {profile} -vendor apl0 -c:a pcm_s24le")
            );
            assert!(graph_of(&plan).contains("[s3]format=yuv422p10le[vout]"));
        }
    }
}

#[test]
fn the_picture_is_converted_to_the_format_the_codec_wants() {
    let project = sample_edit();
    assert!(graph(&project).contains("[s3]format=yuv420p[vout]"));
}

#[test]
fn hardware_encoding_uses_videotoolbox_on_a_mac_and_is_refused_elsewhere() {
    let project = sample_edit();
    for (codec, quality, expected) in [
        (
            VideoCodec::H264,
            Quality::Draft,
            "-c:v h264_videotoolbox -q:v 40",
        ),
        (
            VideoCodec::H264,
            Quality::Standard,
            "-c:v h264_videotoolbox -q:v 55",
        ),
        (
            VideoCodec::H264,
            Quality::High,
            "-c:v h264_videotoolbox -q:v 70",
        ),
        (
            VideoCodec::Hevc,
            Quality::Draft,
            "-c:v hevc_videotoolbox -tag:v hvc1 -q:v 40",
        ),
        (
            VideoCodec::Hevc,
            Quality::High,
            "-c:v hevc_videotoolbox -tag:v hvc1 -q:v 70",
        ),
    ] {
        let settings = settings_with(|s| {
            s.codec = codec;
            s.quality = quality;
            s.encoder = Encoder::Hardware;
        });
        let result = plan(
            &project,
            project.first_sequence(),
            &settings,
            Path::new(OUT),
        );
        if cfg!(target_os = "macos") {
            let plan = result.unwrap();
            assert!(
                encoder_of(&plan).starts_with(expected),
                "{}",
                encoder_of(&plan)
            );
            assert!(encoder_of(&plan).contains("-c:a aac"));
        } else {
            assert!(invalid_settings(result).contains("Mac"));
        }
    }
}

#[test]
fn the_container_follows_the_codec() {
    assert_eq!(VideoCodec::H264.extension(), "mp4");
    assert_eq!(VideoCodec::Hevc.extension(), "mp4");
    assert_eq!(VideoCodec::ProRes422Hq.extension(), "mov");
    assert_eq!(VideoCodec::ProRes422Proxy.extension(), "mov");
}

#[test]
fn settings_left_out_of_a_request_take_their_defaults() {
    let settings: RenderSettings = serde_json::from_str(r#"{"codec":"hevc"}"#).unwrap();
    assert_eq!(
        settings,
        RenderSettings {
            codec: VideoCodec::Hevc,
            ..RenderSettings::new(VideoCodec::Hevc)
        }
    );
    assert_eq!(settings.quality, Quality::High);
    assert_eq!(settings.encoder, Encoder::Software);
    assert_eq!(settings.range, None);
    let settings: RenderSettings = serde_json::from_str(
        r#"{"codec":"proRes422Proxy","quality":"draft","encoder":"hardware",
            "range":{"start":1,"end":9},"title":"t","startTimecode":"01:00:00:00"}"#,
    )
    .unwrap();
    assert_eq!(settings.codec, VideoCodec::ProRes422Proxy);
    assert_eq!(settings.range, Some(FrameRange { start: 1, end: 9 }));
    assert_eq!(settings.start_timecode.as_deref(), Some("01:00:00:00"));
}

fn still_of(project: &Project, frame: Frame, output: &str) -> Result<Vec<String>, RenderError> {
    still_plan(project, project.first_sequence(), frame, Path::new(output))
}

#[test]
fn a_still_is_one_frame_of_the_same_graph_with_no_sound() {
    let project = sample_edit();
    // Frame 20 is 8 frames into the first clip, which starts at media frame 6.
    let args = still_of(&project, 20, "/out/frame.png").unwrap();
    let joined = args.join(" ");
    assert!(joined.contains("-frames:v 1"), "{joined}");
    assert!(joined.contains("-update 1"), "{joined}");
    assert!(!joined.contains("anullsrc"), "no silent bed: {joined}");
    assert!(!joined.contains("[aout]"), "{joined}");
    assert!(!joined.contains("amix"), "{joined}");
    assert!(!joined.contains(":a]"), "no sound clip: {joined}");
    assert!(joined.contains("-map [vout]"), "{joined}");
    assert!(
        joined.contains("scale=in_color_matrix=bt709,format=rgb24[vout]"),
        "{joined}"
    );
    // The black canvas and the one picture clip under the frame.
    assert_eq!(args.iter().filter(|a| *a == "-i").count(), 2);
    // Media frame 14 is 0.583333 s, and one frame lasts 0.041667 s.
    assert!(
        joined.contains("-ss 0.583333 -t 0.041667 -i file:/footage/shot.mov"),
        "{joined}"
    );
    assert!(
        joined.contains("color=c=black:s=1920x1080:r=24/1:d=0.041667"),
        "{joined}"
    );
    assert_eq!(args.last().unwrap(), "file:/out/frame.png");
}

#[test]
fn a_still_in_a_gap_has_only_the_black_canvas() {
    let project = sample_edit();
    let args = still_of(&project, 70, "/out/gap.png").unwrap();
    assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);
    assert!(args
        .join(" ")
        .contains("[0:v]scale=in_color_matrix=bt709,format=rgb24[vout]"));
}

#[test]
fn a_still_follows_the_extension_for_its_format() {
    let project = sample_edit();
    let png = still_of(&project, 20, "/out/a.png").unwrap().join(" ");
    assert!(png.contains("-c:v png"), "{png}");
    for name in ["/out/a.jpg", "/out/a.JPEG", "/out/a.Jpg"] {
        let jpg = still_of(&project, 20, name).unwrap().join(" ");
        assert!(
            jpg.contains("-c:v mjpeg -q:v 2 -pix_fmt yuvj420p"),
            "{name}: {jpg}"
        );
    }
    assert!(still_of(&project, 20, "/out/a.PNG")
        .unwrap()
        .join(" ")
        .contains("-c:v png"));
}

#[test]
fn a_still_refuses_an_extension_it_cannot_write() {
    let project = sample_edit();
    for name in ["/out/a.gif", "/out/a.mp4", "/out/a", "/out/.png.txt"] {
        let result = still_of(&project, 20, name);
        assert!(
            matches!(result, Err(RenderError::InvalidSettings(_))),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn a_still_refuses_a_frame_that_is_not_on_the_timeline() {
    let project = sample_edit();
    // The timeline is 124 frames long, so 123 is its last.
    assert!(still_of(&project, 123, "/out/a.png").is_ok());
    assert!(still_of(&project, 0, "/out/a.png").is_ok());
    for frame in [-1, 124, 5000] {
        let result = still_of(&project, frame, "/out/a.png");
        assert!(
            matches!(result, Err(RenderError::InvalidSettings(_))),
            "{frame}: {result:?}"
        );
    }
}

#[test]
fn a_still_refuses_a_relative_path_and_an_empty_timeline() {
    let project = sample_edit();
    assert!(matches!(
        still_of(&project, 20, "a.png"),
        Err(RenderError::RelativePath(_))
    ));
    let empty = crate::testing::project_with(vec![]);
    assert_eq!(
        still_of(&empty, 0, "/out/a.png"),
        Err(RenderError::EmptyTimeline)
    );
}

#[test]
fn a_still_carries_the_effects_and_speed_of_the_frame_it_is_taken_from() {
    let project = edited(|video, _| {
        vec![
            speed(video, 2 * MILLI),
            set_effect(video, Effect::Blur { radius: 2000 }),
        ]
    });
    // Frame 18 is 6 frames into a clip at 2x from media frame 6: media frame 18,
    // which is 0.75 s in.
    let joined = still_of(&project, 18, "/out/a.png").unwrap().join(" ");
    assert!(joined.contains("gblur=sigma=2.000"), "{joined}");
    assert!(joined.contains("-ss 0.750000"), "{joined}");
}
#[test]
fn parses_progress_lines() {
    assert_eq!(parse_progress("out_time_us=1500000"), Some(1_500_000));
    assert_eq!(parse_progress("out_time_us=N/A"), None);
    assert_eq!(parse_progress("frame=10"), None);
}
