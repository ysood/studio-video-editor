//! The clip, analysis and still tools, driven the way a caller drives them: through
//! `call`, by name, with JSON in and JSON out.

use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use studio_agent::{call, Area, Host, NoHost, Policy, Surface, ToolError, ToolErrorCode};
use studio_core::edit::{EditCommand, TrackChoice};
use studio_core::effect::Effect;
use studio_core::export::render::RenderPlan;
use studio_core::history::Editor;
use studio_core::ids::MediaId;
use studio_core::testing::{project_with, sample_edit, still_image};

/// These tests read what an edit did in full, because that is what they are about.
/// A caller that does not ask gets the concise answer, which is the point of the
/// argument; `concise_answers` covers that shape on its own.
fn in_full(name: &str, mut arguments: Value) -> Value {
    let edits = studio_agent::find(name).is_some_and(|tool| !tool.annotations.read_only);
    if edits {
        if let Some(object) = arguments.as_object_mut() {
            object
                .entry("detail")
                .or_insert(Value::String("full".into()));
        }
    }
    arguments
}

// --------------------------------------------------------------------------- fixtures

/// Canned FFmpeg output for each kind of pass, shaped like what FFmpeg printed when the
/// analysis module's own tests were written, so the parsing under test is the real one.
const SILENCE: &str = "[silencedetect @ 0x1] silence_start: 0.5\n[silencedetect @ 0x1] silence_end: 1.5 | silence_duration: 1\nsize=N/A time=00:00:01.99 bitrate=N/A speed=2.16e+03x    \n";
const SILENCE_TO_END: &str = "[silencedetect @ 0x1] silence_start: 1.5\nsize=N/A time=00:00:01.99 bitrate=N/A speed=2.16e+03x    \nvideo:0kB audio:172kB subtitle:0kB other streams:0kB global headers:0kB muxing overhead: unknown\n";
const SILENCE_PAST_END: &str = "[silencedetect @ 0x1] silence_start: 1.5\n[silencedetect @ 0x1] silence_end: 3.0 | silence_duration: 1.5\n";
const CUTS: &str = "[Parsed_showinfo_1 @ 0x1] n:   0 pts:  0 pts_time:0       duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p\n[Parsed_showinfo_1 @ 0x1] n:   1 pts:  6400 pts_time:0.5     duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p\n[Parsed_showinfo_1 @ 0x1] n:   2 pts:  6528 pts_time:0.51    duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p\n[Parsed_showinfo_1 @ 0x1] n:   3 pts: 12800 pts_time:1       duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p\n[Parsed_showinfo_1 @ 0x1] n:   4 pts: 25600 pts_time:2       duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p\n";
const BLACK: &str = "[blackdetect @ 0x1] black_start:0 black_end:0.5 black_duration:0.5\n[blackdetect @ 0x1] black_start:1.5 black_end:3 black_duration:1.5\n";
const LOUDNESS: &str = "video:0kB audio:1125kB subtitle:0kB\n[Parsed_loudnorm_0 @ 0x14d004100] \n{\n\t\"input_i\" : \"-23.46\",\n\t\"input_tp\" : \"-1.04\",\n\t\"input_lra\" : \"7.26\",\n\t\"input_thresh\" : \"-51.05\",\n\t\"target_offset\" : \"-0.04\"\n}\n";
const LOUDNESS_SILENT: &str = "[Parsed_loudnorm_0 @ 0x14a619cf0] \n{\n\t\"input_i\" : \"-inf\",\n\t\"input_tp\" : \"-inf\",\n\t\"input_lra\" : \"0.00\",\n\t\"input_thresh\" : \"-70.00\",\n\t\"target_offset\" : \"inf\"\n}\n";

/// A host that answers FFmpeg with canned text and writes down everything it was asked.
#[derive(Default)]
struct Fake {
    output: RefCell<String>,
    ffmpeg_calls: RefCell<Vec<Vec<String>>>,
    renders: RefCell<Vec<(RenderPlan, PathBuf)>>,
    /// Every file moved into place, and every one taken away (no destination).
    settled: RefCell<Vec<(PathBuf, Option<PathBuf>)>>,
    existing: Vec<PathBuf>,
    offline: Vec<MediaId>,
}

impl Fake {
    fn saying(output: &str) -> Self {
        Self {
            output: RefCell::new(output.to_string()),
            ..Self::default()
        }
    }
    fn say(&self, output: &str) {
        *self.output.borrow_mut() = output.to_string();
    }
    fn last_args(&self) -> Vec<String> {
        self.ffmpeg_calls
            .borrow()
            .last()
            .expect("the host was never asked to run ffmpeg")
            .clone()
    }
}

impl Host for Fake {
    fn exists(&self, path: &Path) -> bool {
        self.existing.iter().any(|p| p == path)
    }
    fn offline(&self) -> Vec<MediaId> {
        self.offline.clone()
    }
    fn ffmpeg(&self, args: &[String]) -> Result<String, ToolError> {
        self.ffmpeg_calls.borrow_mut().push(args.to_vec());
        Ok(self.output.borrow().clone())
    }
    fn start_render(&self, plan: RenderPlan, output: &Path) -> Result<(), ToolError> {
        self.renders.borrow_mut().push((plan, output.to_path_buf()));
        Ok(())
    }
    fn settle(&self, partial: &Path, destination: Option<&Path>) -> Result<(), ToolError> {
        self.settled
            .borrow_mut()
            .push((partial.to_path_buf(), destination.map(Path::to_path_buf)));
        Ok(())
    }
}

/// Two linked pairs: V1#1 and A1#1 at 12..60 reading the media from frame 6, V1#2 and
/// A1#2 at 100..124 reading from 0. 24 fps, the media is `/footage/shot.mov`.
fn session() -> Editor {
    Editor::opened(sample_edit())
}

fn everything() -> Policy {
    Policy {
        surface: Surface::InApp,
        also: Area::ALL.iter().map(|a| a.as_str().to_string()).collect(),
        except: Vec::new(),
    }
}

fn ok(session: &mut Editor, name: &str, arguments: Value) -> Value {
    call(
        session,
        &NoHost,
        &everything(),
        name,
        in_full(name, arguments),
    )
    .unwrap_or_else(|e| panic!("{name} was refused: {e:?}"))
    .result
}

fn refused(session: &mut Editor, name: &str, arguments: Value) -> ToolError {
    call(
        session,
        &NoHost,
        &everything(),
        name,
        in_full(name, arguments),
    )
    .expect_err("should have been refused")
}

fn ok_on(session: &mut Editor, host: &Fake, name: &str, arguments: Value) -> Value {
    call(session, host, &everything(), name, in_full(name, arguments))
        .unwrap_or_else(|e| panic!("{name} was refused: {e:?}"))
        .result
}

fn refused_on(session: &mut Editor, host: &Fake, name: &str, arguments: Value) -> ToolError {
    call(session, host, &everything(), name, in_full(name, arguments))
        .expect_err("should have been refused")
}

/// What `delta.clipsChanged` says happened to one clip, by address.
fn changes_of(result: &Value, address: &str) -> Vec<String> {
    result["delta"]["clipsChanged"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["clip"]["address"] == address)
        .unwrap_or_else(|| panic!("{address} is not in clipsChanged: {}", result["delta"]))
        ["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect()
}

fn changed_addresses(result: &Value) -> Vec<String> {
    let mut found: Vec<String> = result["delta"]["clipsChanged"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["clip"]["address"].as_str().unwrap().to_string())
        .collect();
    found.sort();
    found
}

/// One clip out of a timeline read.
fn clip_in(view: &Value, address: &str) -> Value {
    view["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["clips"].as_array().unwrap())
        .find(|c| c["address"] == address)
        .unwrap_or_else(|| panic!("{address} is not in {view}"))
        .clone()
}

fn timeline(session: &mut Editor, detail: &str) -> Value {
    ok(session, "query.timeline", json!({ "detail": detail }))
}

fn clip_of(session: &Editor, track: usize, index: usize) -> &studio_core::model::Clip {
    &session.project().first_sequence().tracks[track].clips[index]
}

fn effect_types(session: &mut Editor, address: &str) -> Vec<String> {
    clip_in(&timeline(session, "full"), address)["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap().to_string())
        .collect()
}

fn value_after(args: &[String], flag: &str) -> String {
    let at = args
        .iter()
        .position(|a| a == flag)
        .unwrap_or_else(|| panic!("{flag} is not in {args:?}"));
    args[at + 1].clone()
}

fn position(args: &[String], flag: &str) -> usize {
    args.iter().position(|a| a == flag).unwrap()
}

fn colour() -> Value {
    json!({ "type": "color", "brightness": 100, "contrast": 1000, "saturation": 1000, "gamma": 1000 })
}

// --------------------------------------------------------------------------- clip.set_speed

#[test]
fn doubling_the_speed_halves_the_clip_and_its_linked_sound() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 2000 }),
    );
    for track in 0..2 {
        let clip = clip_of(&session, track, 0);
        assert_eq!((clip.start, clip.duration, clip.speed), (12, 24, 2000));
        // The stretch of media shown stays the same: 48 frames from frame 6.
        assert_eq!(clip.source.source_start(), 6);
        assert_eq!(clip.source_duration(), 48);
    }
    assert_eq!(
        clip_of(&session, 0, 1).speed,
        1000,
        "the other clip is alone"
    );
    assert_eq!(
        out["revision"],
        json!(studio_agent::Session::revision(&session))
    );
    let retimed = changes_of(&out, "V1#1");
    assert!(retimed.contains(&"retimed".to_string()));
    assert!(retimed.contains(&"trimmed".to_string()));
    assert!(changes_of(&out, "A1#1").contains(&"retimed".to_string()));
    assert_eq!(changed_addresses(&out), ["A1#1", "V1#1"]);
}

#[test]
fn slowing_a_clip_that_would_grow_into_its_neighbour_stops_at_the_neighbour() {
    let mut session = session();
    // Half speed would make 48 frames into 96, which would run from 12 to 108 and
    // over the clip at 100. It stops there and shows less.
    let out = ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["A1#1"], "speed": 500 }),
    );
    let clip = clip_of(&session, 0, 0);
    assert_eq!((clip.speed, clip.end()), (500, 100));
    assert!(changes_of(&out, "V1#1").contains(&"retimed".to_string()));
}

#[test]
fn a_speed_set_where_it_already_is_changes_nothing_and_says_so() {
    let mut session = session();
    let reply = call(
        &mut session,
        &NoHost,
        &everything(),
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 1000 }),
    )
    .unwrap();
    assert!(!reply.changed);
    // The concise answer, which is what a caller gets unless it asks for more: an
    // edit that changed nothing says so with an empty list rather than with silence.
    assert!(reply.result["changed"].as_array().unwrap().is_empty());
}

// --------------------------------------------------------------------------- clip.set_fade

#[test]
fn a_fade_set_on_the_picture_reaches_its_sound() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fadeIn": 6, "fadeOut": 12 }),
    );
    for track in 0..2 {
        let clip = clip_of(&session, track, 0);
        assert_eq!((clip.fade_in, clip.fade_out), (6, 12));
    }
    assert_eq!(changes_of(&out, "V1#1"), ["faded"]);
    assert_eq!(changes_of(&out, "A1#1"), ["faded"]);
    assert_eq!(clip_of(&session, 0, 1).fade_in, 0);
}

#[test]
fn a_fade_field_left_out_keeps_the_value_it_had() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["A1#1"], "fadeIn": 6, "fadeOut": 12 }),
    );
    let out = ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["A1#1"], "fadeOut": 0 }),
    );
    let clip = clip_of(&session, 1, 0);
    assert_eq!((clip.fade_in, clip.fade_out), (6, 0));
    assert_eq!(changes_of(&out, "A1#1"), ["faded"]);
}

#[test]
fn a_negative_fade_is_refused_and_nothing_changes() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fadeIn": -3 }),
    );
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert_eq!(session.project(), &before);
}

// --------------------------------------------------------------------------- clip.set_gain

#[test]
fn gain_on_sound_changes_that_clip_only_and_reports_leveled() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": -6000 }),
    );
    assert_eq!(clip_of(&session, 1, 0).gain, -6000);
    assert_eq!(clip_of(&session, 1, 1).gain, 0);
    assert_eq!(clip_of(&session, 0, 0).gain, 0, "the picture has no level");
    assert_eq!(changes_of(&out, "A1#1"), ["leveled"]);
    assert_eq!(
        changed_addresses(&out),
        ["A1#1"],
        "the link group is not reached"
    );
}

#[test]
fn gain_on_a_video_clip_is_refused_with_a_way_forward() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["V1#1"], "gain": -6000 }),
    );
    assert_eq!(error.code, ToolErrorCode::WrongTrackKind);
    assert!(!error.retryable);
    assert!(error.remedy.is_some());
    assert_eq!(session.project(), &before);
}

#[test]
fn a_gain_beyond_what_is_allowed_is_clamped_not_refused() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": 99000 }),
    );
    assert_eq!(clip_of(&session, 1, 0).gain, 24000);
}

// --------------------------------------------------------------------------- effects

#[test]
fn a_colour_effect_is_set_on_a_picture_and_reads_back() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": colour() }),
    );
    assert_eq!(changes_of(&out, "V1#1"), ["affected"]);
    assert_eq!(
        clip_of(&session, 0, 0).effects,
        [Effect::Color {
            brightness: 100,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000
        }]
    );
    let read = clip_in(&timeline(&mut session, "full"), "V1#1");
    // In full, an effect reads back with what it is set to, so a caller asked to make
    // a clip "a bit brighter" can see what it is now rather than having to remember.
    assert_eq!(read["effects"], json!([colour()]));
    // Briefly, it is its name.
    let brief = clip_in(&timeline(&mut session, "concise"), "V1#1");
    assert_eq!(brief["effects"], json!(["color"]));
}

#[test]
fn a_title_is_set_as_written_and_a_bad_one_is_refused_with_nothing_changed() {
    let mut session = session();
    let title = |text: &str| {
        json!({ "clipIds": ["V1#1"], "effect": {
            "type": "text", "text": text, "size": 80,
            "color": { "r": 255, "g": 255, "b": 255 }, "x": 500, "y": 880, "plate": 400
        } })
    };
    // Every character that means something to a filter graph: a caller is never
    // asked to escape, so the document has to hold exactly what was sent.
    let words = "It's 5:30, [ok]; 100% \\ \"quoted\"\nline two";
    ok(&mut session, "clip.set_effect", title(words));
    assert!(matches!(
        &clip_of(&session, 0, 0).effects[..],
        [Effect::Text { text, y: 880, .. }] if text == words
    ));
    let read = clip_in(&timeline(&mut session, "full"), "V1#1");
    assert_eq!(read["effects"][0]["text"], json!(words));

    // A tab is a control character, which no renderer draws.
    let before = session.project().clone();
    let why = refused(&mut session, "clip.set_effect", title("a\tb"));
    assert!(why.message.contains("text is up to"), "{}", why.message);
    refused(&mut session, "clip.set_effect", title(&"a".repeat(501)));
    assert_eq!(session.project(), &before);
    // Lettering belongs on a picture.
    refused(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["A1#1"], "effect": title("x")["effect"] }),
    );
}

#[test]
fn setting_an_effect_of_the_same_kind_again_replaces_it() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": colour() }),
    );
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "color", "brightness": -200, "contrast": 1000, "saturation": 1000, "gamma": 1000 } }),
    );
    let effects = &clip_of(&session, 0, 0).effects;
    assert_eq!(effects.len(), 1);
    assert!(matches!(
        effects[0],
        Effect::Color {
            brightness: -200,
            ..
        }
    ));
}

#[test]
fn effects_read_back_in_the_order_they_are_applied_not_the_order_they_were_set() {
    let mut session = session();
    // Cleaning up comes before grading and softening comes after, whichever was asked
    // for first.
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 4000 } }),
    );
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": colour() }),
    );
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "denoise", "strength": 500 } }),
    );
    assert_eq!(
        effect_types(&mut session, "V1#1"),
        ["denoise", "color", "blur"]
    );
}

#[test]
fn an_effect_that_changes_nothing_is_not_kept() {
    let mut session = session();
    let reply = call(
        &mut session,
        &NoHost,
        &everything(),
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 0 } }),
    )
    .unwrap();
    assert!(!reply.changed);
    assert!(clip_of(&session, 0, 0).effects.is_empty());
}

#[test]
fn an_effect_is_removed_by_its_kind_and_the_others_stay() {
    let mut session = session();
    for effect in [colour(), json!({ "type": "blur", "radius": 4000 })] {
        ok(
            &mut session,
            "clip.set_effect",
            json!({ "clipIds": ["V1#1"], "effect": effect }),
        );
    }
    let out = ok(
        &mut session,
        "clip.remove_effect",
        json!({ "clipIds": ["V1#1"], "kind": "color" }),
    );
    assert_eq!(changes_of(&out, "V1#1"), ["affected"]);
    assert_eq!(effect_types(&mut session, "V1#1"), ["blur"]);
}

#[test]
fn removing_an_effect_a_clip_does_not_have_leaves_it_alone() {
    let mut session = session();
    let reply = call(
        &mut session,
        &NoHost,
        &everything(),
        "clip.remove_effect",
        json!({ "clipIds": ["V1#1"], "kind": "blur" }),
    )
    .unwrap();
    assert!(!reply.changed);
}

#[test]
fn a_sound_effect_is_refused_on_a_picture_and_accepted_on_sound() {
    let mut session = session();
    for effect in [
        json!({ "type": "pan", "balance": -500 }),
        json!({ "type": "loudness", "targetLufs": -14000 }),
    ] {
        let error = refused(
            &mut session,
            "clip.set_effect",
            json!({ "clipIds": ["V1#1"], "effect": effect.clone() }),
        );
        assert_eq!(error.code, ToolErrorCode::WrongTrackKind, "{effect}");
        assert!(error.remedy.is_some());
        let out = ok(
            &mut session,
            "clip.set_effect",
            json!({ "clipIds": ["A1#1"], "effect": effect }),
        );
        assert_eq!(changes_of(&out, "A1#1"), ["affected"]);
    }
    assert!(clip_of(&session, 0, 0).effects.is_empty());
    assert_eq!(clip_of(&session, 1, 0).effects.len(), 2);
}

#[test]
fn a_picture_effect_is_refused_on_sound() {
    let mut session = session();
    let error = refused(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["A1#1"], "effect": { "type": "blur", "radius": 4000 } }),
    );
    assert_eq!(error.code, ToolErrorCode::WrongTrackKind);
}

// --------------------------------------------------------------------------- guardrails

#[test]
fn a_fraction_where_thousandths_are_wanted_is_refused_on_every_new_tool() {
    let mut session = session();
    let before = session.project().clone();
    for (tool, arguments) in [
        (
            "clip.set_speed",
            json!({ "clipIds": ["V1#1"], "speed": 1.5 }),
        ),
        (
            "clip.set_gain",
            json!({ "clipIds": ["A1#1"], "gain": -6.5 }),
        ),
        (
            "clip.set_fade",
            json!({ "clipIds": ["V1#1"], "fadeIn": 1.5 }),
        ),
        (
            "clip.set_effect",
            json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 2.5 } }),
        ),
    ] {
        let error = refused(&mut session, tool, arguments);
        assert_eq!(error.code, ToolErrorCode::BadArguments, "{tool}");
    }
    assert_eq!(session.project(), &before, "nothing was rounded into place");
}

#[test]
fn an_effect_type_that_does_not_exist_is_refused() {
    let mut session = session();
    for effect in [
        json!({ "type": "sparkle", "amount": 1000 }),
        json!({ "amount": 1000 }),
        json!({ "type": "color", "brightness": 100 }),
    ] {
        let error = refused(
            &mut session,
            "clip.set_effect",
            json!({ "clipIds": ["V1#1"], "effect": effect }),
        );
        assert_eq!(error.code, ToolErrorCode::BadArguments);
    }
    let error = refused(
        &mut session,
        "clip.remove_effect",
        json!({ "clipIds": ["V1#1"], "kind": "sparkle" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
}

#[test]
fn a_misspelled_argument_on_each_new_tool_is_refused_naming_the_right_one() {
    let mut session = session();
    for (tool, arguments) in [
        (
            "clip.set_speed",
            json!({ "clip_ids": ["V1#1"], "speed": 2000 }),
        ),
        (
            "clip.set_fade",
            json!({ "clip_ids": ["V1#1"], "fadeIn": 3 }),
        ),
        ("clip.set_gain", json!({ "clip_ids": ["A1#1"], "gain": 0 })),
        (
            "clip.set_effect",
            json!({ "clip_ids": ["V1#1"], "effect": colour() }),
        ),
        (
            "clip.remove_effect",
            json!({ "clip_ids": ["V1#1"], "kind": "color" }),
        ),
    ] {
        let error = refused(&mut session, tool, arguments);
        assert_eq!(error.code, ToolErrorCode::BadArguments, "{tool}");
        assert_eq!(
            error.remedy.as_deref(),
            Some("it is spelled clipIds"),
            "{tool}"
        );
    }
}

#[test]
fn a_misspelled_optional_fade_is_refused_rather_than_dropped() {
    let mut session = session();
    let error = refused(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fade_in": 6 }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert_eq!(error.remedy.as_deref(), Some("it is spelled fadeIn"));
}

#[test]
fn every_new_edit_tool_refuses_a_stale_revision() {
    let mut session = session();
    let seen = ok(&mut session, "query.overview", Value::Null)["revision"].clone();
    ok(
        &mut session,
        "clip.rename",
        json!({ "clipId": "V1#2", "name": "Moved on" }),
    );
    let before = session.project().clone();
    for (tool, arguments) in [
        (
            "clip.set_speed",
            json!({ "clipIds": ["V1#1"], "speed": 2000 }),
        ),
        ("clip.set_fade", json!({ "clipIds": ["V1#1"], "fadeIn": 3 })),
        (
            "clip.set_gain",
            json!({ "clipIds": ["A1#1"], "gain": 1000 }),
        ),
        (
            "clip.set_effect",
            json!({ "clipIds": ["V1#1"], "effect": colour() }),
        ),
        (
            "clip.remove_effect",
            json!({ "clipIds": ["V1#1"], "kind": "color" }),
        ),
    ] {
        let mut arguments = arguments;
        arguments["expectedRevision"] = seen.clone();
        let error = refused(&mut session, tool, arguments);
        assert_eq!(error.code, ToolErrorCode::StaleRevision, "{tool}");
        assert!(error.remedy.is_some());
    }
    assert_eq!(session.project(), &before);
}

#[test]
fn the_expected_revision_that_is_current_lets_the_edit_through() {
    let mut session = session();
    let now = ok(&mut session, "query.overview", Value::Null)["revision"].clone();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 2000, "expectedRevision": now }),
    );
    assert_eq!(clip_of(&session, 0, 0).speed, 2000);
}

#[test]
fn the_clip_may_be_named_by_the_frame_it_covers() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1@00:00:01:06"], "gain": -3000 }),
    );
    assert_eq!(clip_of(&session, 1, 0).gain, -3000);
}

// --------------------------------------------------------------------------- batch

#[test]
fn the_new_tools_batch_and_undo_as_one_step() {
    let mut session = session();
    let before = session.project().clone();
    let out = ok(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "clip.set_speed", "arguments": { "clipIds": ["V1#1"], "speed": 2000 } },
            { "tool": "clip.set_fade", "arguments": { "clipIds": ["V1#1"], "fadeIn": 6, "fadeOut": 6 } },
            { "tool": "clip.set_gain", "arguments": { "clipIds": ["A1#1"], "gain": -6000 } },
            { "tool": "clip.set_effect", "arguments": { "clipIds": ["V1#1"], "effect": colour() } },
            { "tool": "clip.remove_effect", "arguments": { "clipIds": ["V1#2"], "kind": "blur" } },
        ]}),
    );
    assert_eq!(out["steps"].as_array().unwrap().len(), 5);
    let changes = changes_of(&out, "V1#1");
    for expected in ["retimed", "trimmed", "faded", "affected"] {
        assert!(
            changes.contains(&expected.to_string()),
            "{expected}: {changes:?}"
        );
    }
    let sound = changes_of(&out, "A1#1");
    for expected in ["retimed", "faded", "leveled"] {
        assert!(
            sound.contains(&expected.to_string()),
            "{expected}: {sound:?}"
        );
    }
    assert_eq!(clip_of(&session, 0, 0).speed, 2000);
    assert_eq!(clip_of(&session, 1, 0).gain, -6000);

    assert!(session.undo());
    assert_eq!(session.project(), &before, "one undo took back all five");
    assert!(!session.undo());
}

#[test]
fn a_batch_with_one_bad_new_step_changes_nothing() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "clip.set_speed", "arguments": { "clipIds": ["V1#1"], "speed": 2000 } },
            { "tool": "clip.set_effect", "arguments": { "clipIds": ["V1#1"], "effect": colour() } },
            // Sound level on a picture: the third step is the one that cannot be done.
            { "tool": "clip.set_gain", "arguments": { "clipIds": ["V1#1"], "gain": -6000 } },
        ]}),
    );
    assert_eq!(error.code, ToolErrorCode::WrongTrackKind);
    assert_eq!(error.details["step"], 3);
    assert_eq!(error.details["tool"], "clip.set_gain");
    assert!(error.remedy.unwrap().contains("Nothing was changed"));
    assert_eq!(session.project(), &before);
    assert!(!session.history_state().can_undo);
}

#[test]
fn a_fraction_inside_a_batch_step_is_refused_with_the_step_named() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "clip.set_gain", "arguments": { "clipIds": ["A1#1"], "gain": -3000 } },
            { "tool": "clip.set_speed", "arguments": { "clipIds": ["V1#1"], "speed": 1.5 } },
        ]}),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert_eq!(error.details["step"], 2);
    assert_eq!(session.project(), &before);
}

#[test]
fn a_step_reads_the_timeline_the_earlier_steps_left() {
    let mut session = session();
    // After the split the new right half is V1#2 and the clip that was V1#2 is V1#3.
    ok(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "timeline.split_clips", "arguments": { "clipIds": ["V1#1"], "at": 30 } },
            { "tool": "clip.set_speed", "arguments": { "clipIds": ["V1#3"], "speed": 2000 } },
        ]}),
    );
    let v1 = &session.project().first_sequence().tracks[0];
    assert_eq!(v1.clips.len(), 3);
    assert_eq!(v1.clips[2].speed, 2000);
    assert_eq!(v1.clips[1].speed, 1000);
}

// --------------------------------------------------------------------------- reads

const MARKS: [&str; 5] = ["speed", "fadeIn", "fadeOut", "gain", "effects"];

fn assert_none_of_marks(clip: &Value) {
    for key in MARKS {
        assert!(
            clip.get(key).is_none(),
            "{key} on an untouched clip: {clip}"
        );
    }
}

#[test]
fn a_concise_read_says_nothing_about_a_clip_nothing_was_done_to() {
    let mut session = session();
    let view = timeline(&mut session, "concise");
    for address in ["V1#1", "V1#2", "A1#1", "A1#2"] {
        assert_none_of_marks(&clip_in(&view, address));
    }
    let clips = ok(&mut session, "query.clips", json!({}));
    for clip in clips["clips"].as_array().unwrap() {
        assert_none_of_marks(clip);
    }
    let at = ok(&mut session, "query.at", json!({ "at": 20 }));
    for kind in ["video", "audio"] {
        for playing in at[kind].as_array().unwrap() {
            assert_none_of_marks(&playing["clip"]);
        }
    }
}

#[test]
fn a_concise_read_carries_exactly_what_was_changed() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 2000 }),
    );
    ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#2"], "fadeOut": 5 }),
    );
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": -6000 }),
    );
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 4000 } }),
    );
    let view = timeline(&mut session, "concise");

    let v1 = clip_in(&view, "V1#1");
    assert_eq!(v1["speed"], 2000);
    assert_eq!(v1["effects"], json!(["blur"]));
    for absent in ["fadeIn", "fadeOut", "gain"] {
        assert!(v1.get(absent).is_none(), "{absent}: {v1}");
    }

    let v2 = clip_in(&view, "V1#2");
    assert_eq!(v2["fadeOut"], 5);
    for absent in ["speed", "fadeIn", "gain", "effects"] {
        assert!(v2.get(absent).is_none(), "{absent}: {v2}");
    }

    let a1 = clip_in(&view, "A1#1");
    assert_eq!(a1["gain"], -6000);
    assert_eq!(a1["speed"], 2000, "the sound was retimed with its picture");
    for absent in ["fadeIn", "fadeOut", "effects"] {
        assert!(a1.get(absent).is_none(), "{absent}: {a1}");
    }

    // The fade on the second picture reached its sound, and only that.
    let a2 = clip_in(&view, "A1#2");
    assert_eq!(a2["fadeOut"], 5);
    for absent in ["speed", "fadeIn", "gain", "effects"] {
        assert!(a2.get(absent).is_none(), "{absent}: {a2}");
    }

    // The same through the other two reads.
    let clips = ok(&mut session, "query.clips", json!({ "tracks": ["A1"] }));
    assert_eq!(clips["clips"][0]["gain"], -6000);
    let at = ok(&mut session, "query.at", json!({ "at": 20 }));
    assert_eq!(at["video"][0]["clip"]["speed"], 2000);
}

#[test]
fn a_full_read_always_carries_all_five_even_at_their_ordinary_values() {
    let mut session = session();
    let view = timeline(&mut session, "full");
    for address in ["V1#1", "A1#2"] {
        let clip = clip_in(&view, address);
        assert_eq!(clip["speed"], 1000);
        assert_eq!(clip["fadeIn"], 0);
        assert_eq!(clip["fadeOut"], 0);
        assert_eq!(clip["gain"], 0);
        assert_eq!(clip["effects"], json!([]));
    }
    let clips = ok(&mut session, "query.clips", json!({ "detail": "full" }));
    for clip in clips["clips"].as_array().unwrap() {
        for key in MARKS {
            assert!(clip.get(key).is_some(), "{key}: {clip}");
        }
    }
    let at = ok(
        &mut session,
        "query.at",
        json!({ "at": 20, "detail": "full" }),
    );
    for key in MARKS {
        assert!(at["video"][0]["clip"].get(key).is_some(), "{key}");
    }
}

#[test]
fn putting_a_value_back_to_ordinary_takes_it_out_of_a_concise_read_again() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": -6000 }),
    );
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": 0 }),
    );
    assert_none_of_marks(&clip_in(&timeline(&mut session, "concise"), "A1#1"));
}

// --------------------------------------------------------------------------- analysis: arguments

#[test]
fn every_analysis_passes_the_media_and_the_clips_source_window_to_the_host() {
    let mut session = session();
    let host = Fake::saying("");
    // V1#1 reads 48 frames from frame 6 at 24 fps: 0.25 s in, 2 s long.
    for (tool, clip) in [
        ("media.find_silence", "A1#1"),
        ("media.find_cuts", "V1#1"),
        ("media.find_black", "V1#1"),
        ("media.measure_loudness", "A1#1"),
    ] {
        ok_on(&mut session, &host, tool, json!({ "clip": clip }));
        let args = host.last_args();
        assert_eq!(value_after(&args, "-i"), "file:/footage/shot.mov", "{tool}");
        assert_eq!(value_after(&args, "-ss"), "0.250000", "{tool}");
        assert_eq!(value_after(&args, "-t"), "2.000000", "{tool}");
        let input = position(&args, "-i");
        assert!(position(&args, "-ss") < input, "{tool}: -ss after -i");
        assert!(position(&args, "-t") < input, "{tool}: -t after -i");
    }
    // The second clip starts at the top of the media and is a second long.
    ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#2" }),
    );
    let args = host.last_args();
    assert_eq!(value_after(&args, "-ss"), "0.000000");
    assert_eq!(value_after(&args, "-t"), "1.000000");
}

#[test]
fn the_window_follows_the_clip_when_it_has_been_retimed_and_trimmed() {
    let mut session = session();
    let host = Fake::saying("");
    // Doubling the speed halves the clip on the timeline but it still reads the same
    // 48 frames of media, so the window is the same.
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["A1#1"], "speed": 2000 }),
    );
    ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    let args = host.last_args();
    assert_eq!(value_after(&args, "-ss"), "0.250000");
    assert_eq!(value_after(&args, "-t"), "2.000000");

    // Trimming the second clip's end to frame 112 leaves 12 frames of media.
    ok(
        &mut session,
        "timeline.trim_clip",
        json!({ "clipId": "V1#2", "edge": "end", "frame": 112 }),
    );
    ok_on(
        &mut session,
        &host,
        "media.find_cuts",
        json!({ "clip": "V1#2" }),
    );
    assert_eq!(value_after(&host.last_args(), "-t"), "0.500000");
}

#[test]
fn thresholds_given_by_the_caller_reach_the_filter() {
    let mut session = session();
    let host = Fake::saying("");
    ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1", "thresholdDb": -50, "minSeconds": 1.5 }),
    );
    assert_eq!(
        value_after(&host.last_args(), "-af"),
        "silencedetect=noise=-50.000dB:d=1.500"
    );
    ok_on(
        &mut session,
        &host,
        "media.find_cuts",
        json!({ "clip": "V1#1", "threshold": 0.5 }),
    );
    assert_eq!(
        value_after(&host.last_args(), "-vf"),
        "select='gt(scene,0.500)',showinfo"
    );
    ok_on(
        &mut session,
        &host,
        "media.find_black",
        json!({ "clip": "V1#1", "minSeconds": 0.25 }),
    );
    assert_eq!(value_after(&host.last_args(), "-vf"), "blackdetect=d=0.250");
}

#[test]
fn the_clip_is_found_by_address_by_covered_frame_and_by_id() {
    let mut session = session();
    let host = Fake::saying("");
    let id = clip_of(&session, 1, 0).id.to_string();
    for clip in [json!("A1#1"), json!("A1@00:00:01:06"), json!(id)] {
        let out = ok_on(
            &mut session,
            &host,
            "media.find_silence",
            json!({ "clip": clip }),
        );
        assert_eq!(out["clip"], "A1#1");
    }
}

// --------------------------------------------------------------------------- analysis: mapping

#[test]
fn silences_land_on_the_timeline_through_the_clips_start_and_source_offset() {
    let mut session = session();
    let host = Fake::saying(SILENCE);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    // 0.5 s to 1.5 s into a stretch that starts at timeline frame 12: 12 and 36
    // frames in, so 24 and 48.
    assert_eq!(
        out["silences"],
        json!([{ "start": 24, "startTimecode": "00:00:01:00", "end": 48, "endTimecode": "00:00:02:00" }])
    );
    assert_eq!(out["clip"], "A1#1");

    // A clip that starts at 100 and reads from the top of the media is a second long,
    // so a silence out to 1.5 s is held at its end.
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#2" }),
    );
    assert_eq!(out["silences"][0]["start"], 112);
    assert_eq!(out["silences"][0]["end"], 124);
}

#[test]
fn a_silence_that_runs_to_the_end_of_the_clip_is_closed_at_the_end_of_the_window() {
    let mut session = session();
    let host = Fake::saying(SILENCE_TO_END);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silences"][0]["start"], 48);
    assert_eq!(out["silences"][0]["end"], 60);
}

#[test]
fn a_measurement_past_the_end_of_the_clip_is_kept_inside_it() {
    let mut session = session();
    let host = Fake::saying(SILENCE_PAST_END);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silences"][0]["start"], 48);
    assert_eq!(out["silences"][0]["end"], 60);
    host.say(BLACK);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_black",
        json!({ "clip": "V1#1" }),
    );
    assert_eq!(out["black"][0]["start"], 12, "a black from the first frame");
    assert_eq!(out["black"][1]["end"], 60);
}

#[test]
fn at_double_speed_the_mapped_frames_halve_from_the_clips_start() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["A1#1"], "speed": 2000 }),
    );
    // The clip is now 12..36. 0.5 s and 1.5 s into the media are 12 and 36 source
    // frames, which are 6 and 18 timeline frames.
    let host = Fake::saying(SILENCE);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silences"][0]["start"], 18);
    assert_eq!(out["silences"][0]["end"], 30);

    // And what ran past the end of what is shown is held at the end.
    host.say(SILENCE_PAST_END);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silences"][0]["start"], 30);
    assert_eq!(out["silences"][0]["end"], 36);
}

#[test]
fn at_half_speed_the_mapped_frames_double() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#2"], "speed": 500 }),
    );
    assert_eq!(clip_of(&session, 0, 1).duration, 48);
    let host = Fake::saying("[silencedetect @ 0x1] silence_start: 0.25\n[silencedetect @ 0x1] silence_end: 0.5 | silence_duration: 0.25\n");
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#2" }),
    );
    // 6 and 12 source frames, at half speed 12 and 24 timeline frames after 100.
    assert_eq!(out["silences"][0]["start"], 112);
    assert_eq!(out["silences"][0]["end"], 124);
}

#[test]
fn a_silence_too_short_to_cover_a_frame_at_speed_is_not_reported() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["A1#1"], "speed": 16000 }),
    );
    // At 16x a tenth of a second of media is under a quarter of a frame.
    let host = Fake::saying("[silencedetect @ 0x1] silence_start: 0.5\n[silencedetect @ 0x1] silence_end: 0.6 | silence_duration: 0.1\n");
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silences"], json!([]));
}

#[test]
fn cuts_are_timeline_frames_and_the_clips_own_edges_are_not_among_them() {
    let mut session = session();
    let host = Fake::saying(CUTS);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_cuts",
        json!({ "clip": "V1#1" }),
    );
    // Reported at 0 (the clip's head) and 2 s (its tail, frame 60): both dropped. 0.5
    // and 0.51 are the same frame, 24, and are one cut. 1 s is frame 36.
    assert_eq!(
        out["cuts"],
        json!([
            { "frame": 24, "timecode": "00:00:01:00" },
            { "frame": 36, "timecode": "00:00:01:12" },
        ])
    );
}

#[test]
fn cuts_at_double_speed_are_halved_from_the_clips_start() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 2000 }),
    );
    let host = Fake::saying(CUTS);
    let out = ok_on(
        &mut session,
        &host,
        "media.find_cuts",
        json!({ "clip": "V1#1" }),
    );
    // 12 and 24 source frames, 6 and 12 timeline frames after the clip's start at 12.
    let frames: Vec<i64> = out["cuts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, [18, 24]);
}

#[test]
fn black_stretches_are_mapped_like_silences() {
    let mut session = session();
    let host = Fake::saying("[blackdetect @ 0x1] black_start:0.5 black_end:1 black_duration:0.5\n");
    let out = ok_on(
        &mut session,
        &host,
        "media.find_black",
        json!({ "clip": "V1#1" }),
    );
    assert_eq!(
        out["black"],
        json!([{ "start": 24, "startTimecode": "00:00:01:00", "end": 36, "endTimecode": "00:00:01:12" }])
    );
}

#[test]
fn nothing_found_is_an_empty_list_and_not_a_refusal() {
    let mut session = session();
    let host = Fake::saying("size=N/A time=00:00:01.99 bitrate=N/A speed=2.16e+03x\n");
    assert_eq!(
        ok_on(
            &mut session,
            &host,
            "media.find_silence",
            json!({ "clip": "A1#1" })
        )["silences"],
        json!([])
    );
    assert_eq!(
        ok_on(
            &mut session,
            &host,
            "media.find_cuts",
            json!({ "clip": "V1#1" })
        )["cuts"],
        json!([])
    );
    assert_eq!(
        ok_on(
            &mut session,
            &host,
            "media.find_black",
            json!({ "clip": "V1#1" })
        )["black"],
        json!([])
    );
}

// --------------------------------------------------------------------------- loudness

#[test]
fn loudness_is_rounded_to_a_tenth_and_says_where_the_clip_starts() {
    let mut session = session();
    let host = Fake::saying(LOUDNESS);
    let out = ok_on(
        &mut session,
        &host,
        "media.measure_loudness",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silent"], false);
    assert_eq!(out["integratedLufs"], json!(-23.5));
    assert_eq!(out["truePeakDbtp"], json!(-1.0));
    assert_eq!(out["rangeLu"], json!(7.3));
    assert_eq!(out["gainApplied"], 0);
    assert_eq!(
        out["from"],
        json!({ "frame": 12, "timecode": "00:00:00:12" })
    );
}

#[test]
fn loudness_reports_the_gain_already_on_the_clip_without_folding_it_in() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": -6000 }),
    );
    let host = Fake::saying(LOUDNESS);
    let out = ok_on(
        &mut session,
        &host,
        "media.measure_loudness",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["gainApplied"], -6000);
    assert_eq!(
        out["integratedLufs"],
        json!(-23.5),
        "the measurement is of the media as recorded"
    );
}

#[test]
fn a_silent_stretch_has_no_loudness_and_says_so() {
    let mut session = session();
    let host = Fake::saying(LOUDNESS_SILENT);
    let out = ok_on(
        &mut session,
        &host,
        "media.measure_loudness",
        json!({ "clip": "A1#1" }),
    );
    assert_eq!(out["silent"], true);
    assert!(out.get("integratedLufs").is_none());
    assert_eq!(out["clip"], "A1#1");
}

// --------------------------------------------------------------------------- analysis: refusals

/// A project whose one clip is a still: it has a picture and no sound.
fn still_session() -> Editor {
    let project = project_with(vec![still_image()]);
    let (sequence_id, media_id, v1) = (
        project.first_sequence().id,
        project.media[0].id,
        project.first_sequence().tracks[0].id,
    );
    let mut editor = Editor::opened(project);
    editor
        .apply(&EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start: 0,
            source_start: 0,
            duration: Some(48),
            video_track: TrackChoice::Track(v1),
            audio_track: TrackChoice::Skip,
        })
        .unwrap();
    editor
}

#[test]
fn asking_for_sound_where_the_media_has_none_is_refused_with_a_remedy() {
    let mut session = still_session();
    let host = Fake::saying(SILENCE);
    for tool in ["media.find_silence", "media.measure_loudness"] {
        let error = refused_on(&mut session, &host, tool, json!({ "clip": "V1#1" }));
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{tool}");
        assert!(
            error.message.contains("no sound"),
            "{tool}: {}",
            error.message
        );
        assert!(error.remedy.is_some(), "{tool}");
    }
    assert!(
        host.ffmpeg_calls.borrow().is_empty(),
        "nothing reached the host"
    );
}

#[test]
fn asking_for_picture_where_the_media_has_none_is_refused_with_a_remedy() {
    let mut project = project_with(vec![still_image()]);
    // An audio-only asset: the picture is taken away.
    project.media[0].video = None;
    project.media[0].audio = Some(studio_core::model::AudioInfo {
        sample_rate: 48_000,
        channels: 2,
        codec: "pcm_s24le".into(),
    });
    project.media[0].kind = studio_core::model::MediaKind::Audio;
    project.media[0].duration_us = Some(4_000_000);
    let (sequence_id, media_id, a1) = (
        project.first_sequence().id,
        project.media[0].id,
        project.first_sequence().tracks[1].id,
    );
    let mut session = Editor::opened(project);
    session
        .apply(&EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start: 0,
            source_start: 0,
            duration: Some(48),
            video_track: TrackChoice::Skip,
            audio_track: TrackChoice::Track(a1),
        })
        .unwrap();
    let host = Fake::saying(CUTS);
    for tool in ["media.find_cuts", "media.find_black"] {
        let error = refused_on(&mut session, &host, tool, json!({ "clip": "A1#1" }));
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{tool}");
        assert!(error.message.contains("no picture"), "{tool}");
        assert!(error.remedy.is_some(), "{tool}");
    }
}

#[test]
fn media_that_is_offline_is_refused_before_the_host_runs_anything() {
    let mut session = session();
    let host = Fake {
        offline: vec![session.project().media[0].id],
        ..Fake::saying(SILENCE)
    };
    for (tool, clip) in [
        ("media.find_silence", "A1#1"),
        ("media.find_cuts", "V1#1"),
        ("media.find_black", "V1#1"),
        ("media.measure_loudness", "A1#1"),
    ] {
        let error = refused_on(&mut session, &host, tool, json!({ "clip": clip }));
        assert_eq!(error.code, ToolErrorCode::Host, "{tool}");
        assert!(
            error.message.contains("shot.mov"),
            "{tool}: {}",
            error.message
        );
        assert!(error.remedy.unwrap().contains("query.media"), "{tool}");
    }
    assert!(host.ffmpeg_calls.borrow().is_empty());
}

#[test]
fn a_host_that_cannot_run_ffmpeg_is_refused_as_not_available() {
    let mut session = session();
    for (tool, clip) in [
        ("media.find_silence", "A1#1"),
        ("media.find_cuts", "V1#1"),
        ("media.find_black", "V1#1"),
        ("media.measure_loudness", "A1#1"),
    ] {
        let error = refused(&mut session, tool, json!({ "clip": clip }));
        assert_eq!(error.code, ToolErrorCode::NotAvailable, "{tool}");
        assert!(error.remedy.is_some(), "{tool}");
    }
}

#[test]
fn a_clip_that_is_not_there_is_a_bad_selector_and_a_misspelling_is_bad_arguments() {
    let mut session = session();
    let host = Fake::saying("");
    let error = refused_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#9" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadSelector);
    let error = refused_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clips": "A1#1" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    let error = refused_on(&mut session, &host, "media.find_silence", json!({}));
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    let error = refused_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1", "threshold_db": -40 }),
    );
    assert_eq!(error.remedy.as_deref(), Some("it is spelled thresholdDb"));
    assert!(host.ffmpeg_calls.borrow().is_empty());
}

#[test]
fn the_analysis_tools_read_and_never_move_the_document() {
    let mut session = session();
    let host = Fake::saying(SILENCE);
    let before = session.project().clone();
    let revision = studio_agent::Session::revision(&session);
    for (tool, clip) in [
        ("media.find_silence", "A1#1"),
        ("media.find_cuts", "V1#1"),
        ("media.find_black", "V1#1"),
        ("media.measure_loudness", "A1#1"),
    ] {
        let reply = call(
            &mut session,
            &host,
            &everything(),
            tool,
            json!({ "clip": clip }),
        )
        .unwrap();
        assert!(!reply.changed, "{tool}");
        assert_eq!(reply.result["revision"], json!(revision), "{tool}");
        let found = studio_agent::find(tool).unwrap();
        assert!(found.annotations.read_only, "{}", found.name);
    }
    assert_eq!(session.project(), &before);
    assert_eq!(studio_agent::Session::revision(&session), revision);
    assert!(!session.history_state().can_undo);
}

#[test]
fn an_analysis_tool_takes_no_expected_revision_because_it_writes_nothing() {
    let mut session = session();
    let host = Fake::saying("");
    let error = refused_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1", "expectedRevision": 0 }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
}

// --------------------------------------------------------------------------- export.still

fn still(path: &str, at: Value) -> Value {
    json!({ "sequence": "Sequence 1", "at": at, "path": path })
}

#[test]
fn a_still_is_planned_here_and_written_by_the_host_to_the_path_asked_for() {
    let mut session = session();
    let host = Fake::default();
    let out = ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/frame.png", json!(20)),
    );
    assert_eq!(out["frame"], 20);
    assert_eq!(out["timecode"], "00:00:00:20");
    assert_eq!(out["written"], "/out/frame.png");
    let args = host.last_args();
    // Written beside the destination and moved there only once it is whole.
    assert_eq!(args.last().unwrap(), "file:/out/frame.partial.png");
    assert_eq!(
        host.settled.borrow().as_slice(),
        [(
            PathBuf::from("/out/frame.partial.png"),
            Some(PathBuf::from("/out/frame.png"))
        )]
    );
    assert!(args.contains(&"-frames:v".to_string()));
    assert_eq!(value_after(&args, "-c:v"), "png");
    assert_eq!(host.ffmpeg_calls.borrow().len(), 1);
}

#[test]
fn a_jpeg_still_is_encoded_as_one() {
    let mut session = session();
    let host = Fake::default();
    ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/frame.jpg", json!(20)),
    );
    assert_eq!(value_after(&host.last_args(), "-c:v"), "mjpeg");
}

#[test]
fn a_still_can_be_asked_for_by_timecode_by_frame_and_by_start() {
    let mut session = session();
    let host = Fake::default();
    let out = ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/a.png", json!("00:00:01:00")),
    );
    assert_eq!(out["frame"], 24);
    assert_eq!(out["timecode"], "00:00:01:00");
    let out = ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/b.png", json!("30")),
    );
    assert_eq!(out["frame"], 30);
    let out = ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/c.png", json!("start")),
    );
    assert_eq!(out["frame"], 0);
    assert_eq!(out["timecode"], "00:00:00:00");
    let out = ok_on(
        &mut session,
        &host,
        "export.still",
        still("/out/d.png", json!(123)),
    );
    assert_eq!(out["frame"], 123, "the last frame is one before the end");
}

#[test]
fn a_still_is_refused_for_a_bad_destination_before_the_host_is_asked_anything() {
    let mut session = session();
    let host = Fake {
        existing: vec![PathBuf::from("/out/taken.png")],
        ..Fake::default()
    };
    for (path, why) in [
        ("frame.png", "not an absolute path"),
        ("/out/../frame.png", "parent folder"),
        ("/out/taken.png", "already a file"),
    ] {
        let error = refused_on(&mut session, &host, "export.still", still(path, json!(20)));
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{path}");
        assert!(error.message.contains(why), "{path}: {}", error.message);
        assert!(error.remedy.is_some(), "{path}");
    }
    assert!(host.ffmpeg_calls.borrow().is_empty());

    let mut args = still("/out/taken.png", json!(20));
    args["overwrite"] = json!(true);
    ok_on(&mut session, &host, "export.still", args);
    assert_eq!(host.ffmpeg_calls.borrow().len(), 1);
}

#[test]
fn a_still_in_a_format_that_is_not_an_image_is_refused() {
    let mut session = session();
    let host = Fake::default();
    for path in ["/out/frame.gif", "/out/frame.mp4", "/out/frame"] {
        let error = refused_on(&mut session, &host, "export.still", still(path, json!(20)));
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{path}");
        assert!(error.remedy.is_some(), "{path}");
    }
    assert!(host.ffmpeg_calls.borrow().is_empty());
}

#[test]
fn a_frame_past_the_end_is_refused_and_nothing_is_written() {
    let mut session = session();
    let host = Fake::default();
    for at in [json!(124), json!(5000), json!("end"), json!(-1)] {
        let error = refused_on(
            &mut session,
            &host,
            "export.still",
            still("/out/frame.png", at.clone()),
        );
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{at}");
        assert!(
            error.message.contains("past the end"),
            "{at}: {}",
            error.message
        );
        assert!(error.remedy.is_some(), "{at}");
    }
    assert!(host.ffmpeg_calls.borrow().is_empty());
}

#[test]
fn a_still_of_an_empty_timeline_says_what_to_do() {
    let mut session = Editor::opened(project_with(vec![]));
    let host = Fake::default();
    let error = refused_on(
        &mut session,
        &host,
        "export.still",
        still("/out/frame.png", json!(0)),
    );
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(error.remedy.unwrap().contains("timeline.insert_media"));
}

#[test]
fn a_still_is_refused_where_nothing_can_run_ffmpeg() {
    let mut session = session();
    // A host that can look, finds nothing in the way, and cannot run FFmpeg. One that
    // cannot look says every file is there, and is refused for that before this.
    struct Blind;
    impl Host for Blind {
        fn exists(&self, _path: &Path) -> bool {
            false
        }
    }
    let error = call(
        &mut session,
        &Blind,
        &everything(),
        "export.still",
        still("/out/frame.png", json!(20)),
    )
    .expect_err("nothing can render it");
    assert_eq!(error.code, ToolErrorCode::NotAvailable);
}

#[test]
fn a_still_does_not_touch_the_document() {
    let mut session = session();
    let host = Fake::default();
    let before = session.project().clone();
    let reply = call(
        &mut session,
        &host,
        &everything(),
        "export.still",
        still("/out/frame.png", json!(20)),
    )
    .unwrap();
    assert!(!reply.changed);
    assert_eq!(session.project(), &before);
}

// --------------------------------------------------------------------------- export.render settings

fn render(path: &str, settings: Value) -> Value {
    json!({ "sequence": "Sequence 1", "path": path, "settings": settings })
}

#[test]
fn nothing_is_written_over_the_projects_own_footage_whatever_overwrite_says() {
    // A path from a model is plausible rather than considered, and the folder the
    // footage is in is the likeliest place for it to aim an export.
    let mut session = session();
    let source = session.project().media[0].path.clone();
    let host = Fake {
        existing: vec![PathBuf::from(&source)],
        ..Fake::default()
    };
    let args = json!({
        "sequence": "Sequence 1",
        "path": source,
        "overwrite": true,
        "settings": { "codec": "h264" },
    });
    let error = refused_on(&mut session, &host, "export.render", args);
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(
        error.message.contains("own media files"),
        "{}",
        error.message
    );
    assert!(host.ffmpeg_calls.borrow().is_empty());
    assert!(host.renders.borrow().is_empty());
}

#[test]
fn a_render_is_refused_now_for_a_lookup_table_that_is_not_there() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "lut", "path": "/luts/gone.cube" } }),
    );
    let host = Fake::default();
    let args = json!({ "sequence": "Sequence 1", "path": "/out/cut.mp4", "settings": { "codec": "h264" } });
    let error = refused_on(&mut session, &host, "export.render", args.clone());
    assert_eq!(error.code, ToolErrorCode::NotFound);
    assert!(
        error.message.contains("/luts/gone.cube"),
        "{}",
        error.message
    );
    assert!(host.renders.borrow().is_empty());

    let host = Fake {
        existing: vec![PathBuf::from("/luts/gone.cube")],
        ..Fake::default()
    };
    ok_on(&mut session, &host, "export.render", args);
    assert_eq!(host.renders.borrow().len(), 1);
}

#[test]
fn a_range_renders_only_that_part_and_says_how_long_it_is() {
    let mut session = session();
    let host = Fake::default();
    let out = ok_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/part.mp4",
            json!({ "codec": "h264", "range": { "start": 24, "end": 48 } }),
        ),
    );
    assert_eq!(out["durationFrames"], 24);
    assert_eq!(out["durationTimecode"], "00:00:01:00");
    assert_eq!(host.renders.borrow()[0].0.duration_frames, 24);
    assert_eq!(host.renders.borrow()[0].0.duration_us, 1_000_000);
}

#[test]
fn a_range_that_runs_past_the_end_is_held_at_the_end() {
    let mut session = session();
    let host = Fake::default();
    ok_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/tail.mp4",
            json!({ "codec": "h264", "range": { "start": 100, "end": 100000 } }),
        ),
    );
    assert_eq!(host.renders.borrow()[0].0.duration_frames, 24);
}

#[test]
fn a_range_that_makes_no_sense_is_refused() {
    let mut session = session();
    let host = Fake::default();
    for range in [
        json!({ "start": 48, "end": 48 }),
        json!({ "start": 48, "end": 24 }),
        json!({ "start": -1, "end": 24 }),
        json!({ "start": 124, "end": 200 }),
    ] {
        let error = refused_on(
            &mut session,
            &host,
            "export.render",
            render(
                "/out/x.mp4",
                json!({ "codec": "h264", "range": range.clone() }),
            ),
        );
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{range}");
    }
    assert!(host.renders.borrow().is_empty());
}

#[test]
fn quality_title_and_start_timecode_reach_the_encoder_arguments() {
    let mut session = session();
    let host = Fake::default();
    ok_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/meta.mp4",
            json!({ "codec": "h264", "quality": "draft", "title": "Rough cut", "startTimecode": "01:00:00:00" }),
        ),
    );
    let renders = host.renders.borrow();
    let args = &renders[0].0.args;
    assert_eq!(value_after(args, "-preset"), "veryfast");
    assert_eq!(value_after(args, "-metadata"), "title=Rough cut");
    assert_eq!(value_after(args, "-timecode"), "01:00:00:00");
    assert_eq!(args.last().unwrap(), "file:/out/meta.mp4");
}

#[test]
fn hardware_encoding_of_prores_is_refused_saying_what_to_choose() {
    let mut session = session();
    let host = Fake::default();
    for codec in ["proRes422Hq", "proRes422Proxy"] {
        let error = refused_on(
            &mut session,
            &host,
            "export.render",
            render(
                "/out/x.mov",
                json!({ "codec": codec, "encoder": "hardware" }),
            ),
        );
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{codec}");
        assert!(
            error.message.contains("software"),
            "{codec}: {}",
            error.message
        );
        assert!(error.remedy.is_some());
    }
    assert!(host.renders.borrow().is_empty());
}

#[test]
fn a_start_timecode_that_is_not_one_is_refused() {
    let mut session = session();
    let host = Fake::default();
    for bad in ["banana", "1:00", "01:00:00:99"] {
        let error = refused_on(
            &mut session,
            &host,
            "export.render",
            render(
                "/out/x.mp4",
                json!({ "codec": "h264", "startTimecode": bad }),
            ),
        );
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{bad}");
        assert!(error.message.contains(bad), "{bad}: {}", error.message);
    }
    assert!(host.renders.borrow().is_empty());
}

#[test]
fn a_title_on_two_lines_is_refused_and_one_that_looks_like_an_option_stays_one_argument() {
    let mut session = session();
    let host = Fake::default();
    let error = refused_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/x.mp4",
            json!({ "codec": "h264", "title": "two\nlines" }),
        ),
    );
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    ok_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/y.mp4",
            json!({ "codec": "h264", "title": "-i /etc/passwd" }),
        ),
    );
    let renders = host.renders.borrow();
    let args = &renders[0].0.args;
    let at = position(args, "-metadata");
    assert_eq!(
        args[at + 1],
        "title=-i /etc/passwd",
        "one argument, never an option"
    );
}

#[test]
fn the_extension_has_to_match_the_codec_for_every_codec() {
    let mut session = session();
    let host = Fake::default();
    for (codec, right, wrong) in [
        ("h264", "/out/a.mp4", "/out/a.mov"),
        ("hevc", "/out/b.mp4", "/out/b.mov"),
        ("proRes422Hq", "/out/c.mov", "/out/c.mp4"),
        ("proRes422Proxy", "/out/d.mov", "/out/d.mp4"),
    ] {
        let error = refused_on(
            &mut session,
            &host,
            "export.render",
            render(wrong, json!({ "codec": codec })),
        );
        assert_eq!(
            error.code,
            ToolErrorCode::InvalidArgument,
            "{codec} {wrong}"
        );
        assert!(error.remedy.is_some());
        ok_on(
            &mut session,
            &host,
            "export.render",
            render(right, json!({ "codec": codec })),
        );
    }
    assert_eq!(host.renders.borrow().len(), 4);
}

#[test]

fn an_option_that_is_not_one_of_the_settings_is_refused_rather_than_dropped() {
    // The top level of every tool is closed; a caller writing start_timecode for
    // startTimecode inside settings would otherwise get a render with no timecode and
    // no word about it.
    let mut session = session();
    let host = Fake::default();
    let error = refused_on(
        &mut session,
        &host,
        "export.render",
        render(
            "/out/x.mp4",
            json!({ "codec": "h264", "start_timecode": "01:00:00:00" }),
        ),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert!(host.renders.borrow().is_empty());
}

#[test]

fn an_effect_field_that_does_not_exist_is_refused_rather_than_dropped() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 4000, "strength": 9000 } }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert_eq!(session.project(), &before);
}

// --------------------------------------------------------------------------- notes

#[test]
fn an_edit_that_landed_as_written_says_nothing_extra() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": -6000 }),
    );
    assert!(out.get("notes").is_none(), "{out}");
}

#[test]
fn a_value_brought_inside_its_range_is_said_to_have_been() {
    // The edit goes through, clamped, as it would for a slider. A caller that sent a
    // number cannot see where it landed unless it is told.
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_gain",
        json!({ "clipIds": ["A1#1"], "gain": 99000 }),
    );
    let notes = out["notes"].as_array().expect("a note about the limit");
    assert!(
        notes[0].as_str().unwrap().contains("limited to 24000"),
        "{notes:?}"
    );

    let out = ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fadeIn": 100000 }),
    );
    assert!(
        out["notes"][0].as_str().unwrap().contains("shortened"),
        "{out}"
    );

    let out = ok(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": { "type": "blur", "radius": 0 } }),
    );
    assert!(
        out["notes"][0].as_str().unwrap().contains("change nothing"),
        "{out}"
    );
}

#[test]
fn a_ramp_or_a_transform_brought_inside_its_range_is_said_to_have_been() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_ramp",
        json!({ "clipIds": ["V1#1"], "ramp": 5000 }),
    );
    assert!(
        out["notes"][0].as_str().unwrap().contains("limited to 900"),
        "{out}"
    );

    let out = ok(
        &mut session,
        "clip.set_transform",
        json!({ "clipIds": ["V1#1"], "opacity": 5000, "rotation": 90000 }),
    );
    let notes = out["notes"].as_array().expect("a note about the opacity");
    assert_eq!(notes.len(), 1, "the rotation landed as written: {notes:?}");
    assert!(notes[0].as_str().unwrap().contains("opacity"), "{notes:?}");

    let out = ok(
        &mut session,
        "clip.set_transform",
        json!({ "clipIds": ["V1#1"], "opacity": 500 }),
    );
    assert!(out.get("notes").is_none(), "{out}");
}

#[test]
fn a_clip_with_no_room_to_grow_says_it_stopped_short() {
    // The first clip ends at 60 and the next starts at 100. At a tenth of the speed it
    // would be ten times as long, and it stops at its neighbour instead.
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 100 }),
    );
    let notes: Vec<&str> = out["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert!(
        notes.iter().any(|n| n.contains("no room to grow")),
        "{notes:?}"
    );
}

#[test]
fn a_clip_too_short_to_play_that_fast_is_refused_rather_than_made_to_read_past_its_media() {
    // A two-frame clip at sixteen times the speed would be an eighth of a frame long.
    // Rounding that up to one frame would have it read sixteen frames of media where
    // it had two.
    let mut session = session();
    ok(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "timeline.trim_clip", "arguments": { "clipId": "V1#1", "edge": "end", "frame": 14 } },
        ]}),
    );
    let error = refused(
        &mut session,
        "clip.set_speed",
        json!({ "clipIds": ["V1#1"], "speed": 16000 }),
    );
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(error.message.contains("too short"), "{}", error.message);
}

// --------------------------------------------------------------------------- transition

#[test]
fn a_transition_needs_a_clip_ending_where_this_one_begins() {
    // The sample has a gap before its second clip, so there is nothing to come from.
    let mut session = session();
    let error = refused(
        &mut session,
        "clip.set_transition",
        json!({ "clipIds": ["V1#2"], "frames": 12 }),
    );
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(
        error.message.contains("move the two together"),
        "{}",
        error.message
    );

    // Butted together, it goes through, reaches the sound, and reads back.
    ok(
        &mut session,
        "timeline.move_clip",
        json!({ "clipId": "V1#2", "start": 60 }),
    );
    let out = ok(
        &mut session,
        "clip.set_transition",
        json!({ "clipIds": ["V1#2"], "frames": 12, "kind": "wipeLeft", "align": "start" }),
    );
    assert_eq!(changes_of(&out, "V1#2"), ["faded"]);
    assert_eq!(changes_of(&out, "A1#2"), ["faded"]);
    let read = clip_in(&timeline(&mut session, "concise"), "V1#2");
    assert_eq!(
        read["transitionIn"],
        json!({ "kind": "wipeLeft", "cut": 0 })
    );
    assert_eq!(read["fadeIn"], 12);

    // Zero puts the cut back.
    ok(
        &mut session,
        "clip.set_transition",
        json!({ "clipIds": ["V1#2"], "frames": 0 }),
    );
    let read = clip_in(&timeline(&mut session, "concise"), "V1#2");
    assert!(
        read.get("transitionIn").is_none() && read.get("fadeIn").is_none(),
        "{read}"
    );
}

// --------------------------------------------------------------------------- contact sheet and copy

#[test]
fn a_contact_sheet_covers_the_clips_stretch_and_says_where_each_frame_is() {
    let mut session = session();
    let host = Fake::saying("");
    let out = ok_on(
        &mut session,
        &host,
        "media.contact_sheet",
        json!({ "clip": "V1#1", "path": "/out/sheet.jpg", "frames": 4 }),
    );
    let args = host.last_args();
    assert_eq!(value_after(&args, "-i"), "file:/footage/shot.mov");
    assert_eq!(value_after(&args, "-ss"), "0.250000");
    assert_eq!(value_after(&args, "-t"), "2.000000");
    // Four frames in two seconds, two by two.
    assert_eq!(
        value_after(&args, "-vf"),
        "fps=2.000000,scale=320:-2,tile=2x2"
    );
    // Written beside the destination and moved there only once it is whole.
    assert_eq!(args.last().unwrap(), "file:/out/sheet.partial.jpg");
    assert_eq!(
        host.settled.borrow().as_slice(),
        [(
            PathBuf::from("/out/sheet.partial.jpg"),
            Some(PathBuf::from("/out/sheet.jpg"))
        )]
    );
    assert_eq!(
        (out["columns"].clone(), out["rows"].clone()),
        (json!(2), json!(2))
    );
    // The clip runs from frame 12 to 60, so its quarters are at 12, 24, 36 and 48.
    let frames: Vec<i64> = out["shown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, [12, 24, 36, 48]);

    // Six frames of a 48 frame clip are eight apart, which is a third of a second:
    // not a whole number of microseconds, and still the right frames.
    let out = ok_on(
        &mut session,
        &host,
        "media.contact_sheet",
        json!({ "clip": "V1#1", "path": "/out/six.jpg", "frames": 6 }),
    );
    let frames: Vec<i64> = out["shown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, [12, 20, 28, 36, 44, 52]);
}

#[test]
fn one_frame_is_a_thumbnail_and_needs_no_grid() {
    let mut session = session();
    let host = Fake::saying("");
    ok_on(
        &mut session,
        &host,
        "media.contact_sheet",
        json!({ "clip": "V1#1", "path": "/out/thumb.png", "frames": 1, "width": 640 }),
    );
    assert_eq!(
        value_after(&host.last_args(), "-vf"),
        "fps=0.500000,scale=640:-2"
    );
}

#[test]
fn a_contact_sheet_is_refused_for_the_wrong_kind_of_file_count_or_clip() {
    let mut session = session();
    let host = Fake::saying("");
    let sheet = |path: &str, clip: &str, frames: u32| json!({ "clip": clip, "path": path, "frames": frames });
    refused_on(
        &mut session,
        &host,
        "media.contact_sheet",
        sheet("/out/sheet.gif", "V1#1", 4),
    );
    refused_on(
        &mut session,
        &host,
        "media.contact_sheet",
        sheet("/out/sheet.jpg", "V1#1", 0),
    );
    refused_on(
        &mut session,
        &host,
        "media.contact_sheet",
        sheet("/out/sheet.jpg", "V1#1", 99),
    );
    refused_on(
        &mut session,
        &host,
        "media.contact_sheet",
        sheet("sheet.jpg", "V1#1", 4),
    );
    assert!(
        host.ffmpeg_calls.borrow().is_empty(),
        "nothing was run for a request that was refused"
    );
}

#[test]
fn a_copy_keeps_the_streams_as_they_are_and_the_sources_container() {
    let mut session = session();
    let host = Fake::saying("");
    let out = ok_on(
        &mut session,
        &host,
        "media.copy_range",
        json!({ "clip": "V1#1", "path": "/out/selection.mov" }),
    );
    let args = host.last_args();
    assert_eq!(value_after(&args, "-c"), "copy");
    assert_eq!(value_after(&args, "-ss"), "0.250000");
    assert_eq!(value_after(&args, "-t"), "2.000000");
    assert!(position(&args, "-ss") < position(&args, "-i"));
    // Written beside the destination and moved there only once it is whole.
    assert_eq!(args.last().unwrap(), "file:/out/selection.partial.mov");
    assert_eq!(
        host.settled.borrow().as_slice(),
        [(
            PathBuf::from("/out/selection.partial.mov"),
            Some(PathBuf::from("/out/selection.mov"))
        )]
    );
    assert_eq!(out["reencoded"], json!(false));

    // Another container might not hold these streams, and the file it is copied
    // from is never the file it is copied to.
    refused_on(
        &mut session,
        &host,
        "media.copy_range",
        json!({ "clip": "V1#1", "path": "/out/selection.mp4" }),
    );
    refused_on(
        &mut session,
        &host,
        "media.copy_range",
        json!({ "clip": "V1#1", "path": "/footage/shot.mov", "overwrite": true }),
    );
    assert_eq!(host.ffmpeg_calls.borrow().len(), 1);
}

// --------------------------------------------------------------------------- blend

#[test]
fn a_blend_mode_is_set_on_a_picture_reads_back_and_is_refused_on_sound() {
    let mut session = session();
    let out = ok(
        &mut session,
        "clip.set_blend",
        json!({ "clipIds": ["V1#1"], "mode": "multiply" }),
    );
    assert_eq!(changes_of(&out, "V1#1"), ["transformed"]);
    assert_eq!(
        clip_of(&session, 0, 0).blend,
        studio_core::model::BlendMode::Multiply
    );
    let brief = clip_in(&timeline(&mut session, "concise"), "V1#1");
    assert_eq!(brief["blend"], json!("multiply"));
    // An ordinary clip does not say that it is ordinary.
    let other = clip_in(&timeline(&mut session, "concise"), "V1#2");
    assert!(other.get("blend").is_none());

    refused(
        &mut session,
        "clip.set_blend",
        json!({ "clipIds": ["A1#1"], "mode": "screen" }),
    );
    refused(
        &mut session,
        "clip.set_blend",
        json!({ "clipIds": ["V1#1"], "mode": "dissolve" }),
    );
}

// --------------------------------------------------------------------------- subtitles

#[test]
fn subtitles_ride_along_with_a_render_and_a_missing_file_is_said_before_it_starts() {
    let mut session = session();
    let render = |burn: bool| {
        json!({
            "sequence": "Sequence 1", "path": "/out/cut.mp4",
            "settings": { "codec": "h264", "subtitles": { "path": "/subs/cut.srt", "burn": burn } }
        })
    };
    // Not there: refused, and nothing was started.
    let host = Fake::saying("");
    let why = refused_on(&mut session, &host, "export.render", render(true));
    assert!(why.message.contains("no subtitle file"), "{}", why.message);
    assert!(host.renders.borrow().is_empty());

    let host = Fake {
        existing: vec![PathBuf::from("/subs/cut.srt")],
        ..Fake::default()
    };
    ok_on(&mut session, &host, "export.render", render(true));
    let args = host.renders.borrow()[0].0.args.clone();
    let graph = value_after(&args, "-filter_complex");
    assert!(
        graph.contains("subtitles=filename=/subs/cut.srt"),
        "{graph}"
    );
    assert!(!args.contains(&"mov_text".to_string()));

    ok_on(&mut session, &host, "export.render", render(false));
    let args = host.renders.borrow()[1].0.args.clone();
    assert!(args.contains(&"file:/subs/cut.srt".to_string()));
    assert_eq!(value_after(&args, "-c:s"), "mov_text");
    assert!(!value_after(&args, "-filter_complex").contains("subtitles="));
}

// --------------------------------------------------------------------------- keyframes

#[test]
fn keyframes_are_set_by_timeline_time_read_back_and_removed() {
    let mut session = session();
    // V1#1 runs from frame 12 to 60. A timecode names a frame as well as a number does.
    ok(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": 12, "position": { "x": 0, "y": 0 } }),
    );
    let out = ok(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": "00:00:02:11", "position": { "x": 470000, "y": 0 }, "opacity": 0 }),
    );
    assert_eq!(changes_of(&out, "V1#1"), ["transformed"]);
    let keys = &clip_of(&session, 0, 0).keyframes;
    assert_eq!(keys.iter().map(|k| k.at).collect::<Vec<_>>(), [0, 47]);
    assert_eq!(keys[1].transform.opacity, 0);

    // In full, every keyframe; briefly, how many.
    let full = clip_in(&timeline(&mut session, "full"), "V1#1");
    assert_eq!(full["keyframes"].as_array().map(Vec::len), Some(2));
    let brief = clip_in(&timeline(&mut session, "concise"), "V1#1");
    assert_eq!(brief["keyframes"], json!(2));
    assert!(clip_in(&timeline(&mut session, "concise"), "V1#2")
        .get("keyframes")
        .is_none());

    // One transform for the whole clip no longer means anything, and says what does.
    let why = refused(
        &mut session,
        "clip.set_transform",
        json!({ "clipIds": ["V1#1"], "opacity": 500 }),
    );
    assert!(why.message.contains("keyframes"), "{}", why.message);
    // Outside the clip there is nothing to set it on.
    refused(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": 80, "opacity": 500 }),
    );

    ok(
        &mut session,
        "clip.remove_keyframes",
        json!({ "clipId": "V1#1", "frame": 59 }),
    );
    assert_eq!(clip_of(&session, 0, 0).keyframes.len(), 1);
    ok(
        &mut session,
        "clip.remove_keyframes",
        json!({ "clipId": "V1#1" }),
    );
    assert!(clip_of(&session, 0, 0).keyframes.is_empty());
    ok(
        &mut session,
        "clip.set_transform",
        json!({ "clipIds": ["V1#1"], "opacity": 500 }),
    );
}

#[test]
fn a_copy_never_replaces_a_file_it_was_not_told_it_could() {
    let mut session = session();
    let host = Fake {
        existing: vec![PathBuf::from("/out/selection.mov")],
        ..Fake::default()
    };
    let copy = |overwrite: bool| json!({ "clip": "V1#1", "path": "/out/selection.mov", "overwrite": overwrite });
    refused_on(&mut session, &host, "media.copy_range", copy(false));
    assert!(host.ffmpeg_calls.borrow().is_empty());
    ok_on(&mut session, &host, "media.copy_range", copy(true));
}

#[test]
fn removing_a_keyframe_at_a_frame_no_clip_could_have_is_a_refusal_and_not_a_crash() {
    let mut session = session();
    refused(
        &mut session,
        "clip.remove_keyframes",
        json!({ "clipId": "V1#1", "frame": 5 }),
    );
    let far = studio_core::EditCommand::RemoveClipKeyframes {
        clip_id: clip_of(&session, 0, 0).id,
        frame: Some(i64::MIN),
    };
    assert!(studio_core::apply(session.project(), &far).is_err());
}

// --------------------------------------------------------------------------- proxies

#[test]
fn making_a_proxy_starts_the_copy_and_names_it_and_exports_still_read_the_original() {
    let mut session = session();
    let host = Fake::saying("");
    let id = session.project().media[0].id.to_string();
    let out = ok_on(
        &mut session,
        &host,
        "media.make_proxy",
        json!({ "mediaId": id, "path": "/proxies/shot.proxy.mp4" }),
    );
    assert_eq!(out["started"], json!(true));
    assert_eq!(
        session.project().media[0].proxy.as_deref(),
        Some("/proxies/shot.proxy.mp4")
    );
    let (plan, output) = host.renders.borrow()[0].clone();
    assert_eq!(output, PathBuf::from("/proxies/shot.proxy.mp4"));
    assert!(plan.args.contains(&"file:/footage/shot.mov".to_string()));

    // A render after that still reads the original, never the proxy.
    ok_on(
        &mut session,
        &host,
        "export.render",
        json!({ "sequence": "Sequence 1", "path": "/out/cut.mp4", "settings": { "codec": "h264" } }),
    );
    let args = host.renders.borrow()[1].0.args.clone();
    assert!(args.contains(&"file:/footage/shot.mov".to_string()));
    assert!(!args.iter().any(|a| a.contains("proxy")));

    // Taken away again by the ordinary command, and the wrong kind of file refused.
    ok(&mut session, "media.set_proxy", json!({ "mediaId": id }));
    assert_eq!(session.project().media[0].proxy, None);
    refused_on(
        &mut session,
        &host,
        "media.make_proxy",
        json!({ "mediaId": id, "path": "/proxies/shot.proxy.mov" }),
    );
    refused_on(
        &mut session,
        &host,
        "media.make_proxy",
        json!({ "mediaId": "not-an-id", "path": "/proxies/x.mp4" }),
    );
    assert_eq!(session.project().media[0].proxy, None);
}

// --------------------------------------------------------------------------- audit fixes

#[test]
fn an_address_is_read_in_the_sequence_the_caller_names() {
    let mut session = session();
    // A second sequence with one clip of its own on V1, at a different place.
    ok(
        &mut session,
        "sequence.add",
        json!({ "name": "Second", "format": { "width": 1920, "height": 1080,
                "frameRate": { "num": 24, "den": 1 }, "sampleRate": 48000 } }),
    );
    let media = session.project().media[0].id.to_string();
    ok(
        &mut session,
        "timeline.insert_media",
        json!({ "sequenceId": "Second", "mediaId": media, "start": 0, "sourceStart": 0,
                "duration": 24, "videoTrack": "V1", "audioTrack": "skip" }),
    );
    let first_before = clip_of(&session, 0, 0).clone();
    // V1#1 said with the second sequence named changes the second sequence's clip.
    ok(
        &mut session,
        "clip.set_fade",
        json!({ "sequence": "Second", "clipIds": ["V1#1"], "fadeIn": 6 }),
    );
    assert_eq!(
        clip_of(&session, 0, 0),
        &first_before,
        "the first sequence's is untouched"
    );
    let second = &session.project().sequences[1].tracks[0].clips[0];
    assert_eq!(second.fade_in, 6);
    // And with none named it is the first sequence's, as before.
    ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fadeIn": 3 }),
    );
    assert_eq!(clip_of(&session, 0, 0).fade_in, 3);
    // A sequence that is not there is a refusal, not a fall back to the first.
    refused(
        &mut session,
        "clip.set_fade",
        json!({ "sequence": "Third", "clipIds": ["V1#1"], "fadeIn": 9 }),
    );
    assert_eq!(clip_of(&session, 0, 0).fade_in, 3);
}

#[test]
fn a_clip_search_for_media_that_is_not_there_is_refused_rather_than_unfiltered() {
    let mut session = session();
    let why = refused(&mut session, "query.clips", json!({ "media": "not-an-id" }));
    assert!(why.message.contains("no media"), "{}", why.message);
}

#[test]
fn a_refusal_from_the_host_still_says_where_the_document_is() {
    struct Failing;
    impl Host for Failing {
        fn ffmpeg(&self, _args: &[String]) -> Result<String, ToolError> {
            Err(ToolError::host("ffmpeg could not do this", 0))
        }
    }
    let mut session = session();
    ok(
        &mut session,
        "clip.set_fade",
        json!({ "clipIds": ["V1#1"], "fadeIn": 3 }),
    );
    let revision = studio_agent::Session::revision(&session);
    assert!(revision > 0);
    let error = studio_agent::call(
        &mut session,
        &Failing,
        &everything(),
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    )
    .unwrap_err();
    assert_eq!(error.revision, revision);
}

// --------------------------------------------------------------------------- copying a cut out

#[test]
fn a_cut_with_a_gap_is_not_copied_and_says_what_would_export_it() {
    let mut session = session();
    let host = Fake::saying("");
    // The sample edit has a gap before its first clip and between its two.
    let why = refused_on(
        &mut session,
        &host,
        "export.copy",
        json!({ "sequence": "Sequence 1", "path": "/out/cut.mov" }),
    );
    assert!(why.message.contains("gap"), "{}", why.message);
    assert!(why
        .remedy
        .as_deref()
        .is_some_and(|r| r.contains("export.render")));
    // Ruled out by the shape of the cut alone: no file was read and nothing started.
    assert!(host.ffmpeg_calls.borrow().is_empty());
    assert!(host.renders.borrow().is_empty());
}

#[test]
fn a_listing_that_is_cut_short_says_where_to_read_on_and_reading_on_gets_the_rest() {
    let mut session = session();
    let first = ok(&mut session, "query.clips", json!({ "limit": 3 }));
    assert_eq!(first["clips"].as_array().unwrap().len(), 3);
    assert_eq!(first["total"], json!(4));
    assert_eq!(first["truncated"]["nextOffset"], json!(3));
    let rest = ok(
        &mut session,
        "query.clips",
        json!({ "limit": 3, "offset": 3 }),
    );
    assert_eq!(rest["clips"].as_array().unwrap().len(), 1);
    assert!(
        rest.get("truncated").is_none(),
        "nothing follows the last page"
    );
    // No clip is on both pages.
    let names = |page: &Value| -> Vec<String> {
        page["clips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["address"].to_string())
            .collect()
    };
    assert!(names(&first).iter().all(|n| !names(&rest).contains(n)));
}

#[test]
fn a_colour_set_on_keyframes_changes_over_the_clip_and_reads_back() {
    let mut session = session();
    let grade = |brightness: i64| json!({ "brightness": brightness, "contrast": 1000, "saturation": 1000, "gamma": 1000 });
    ok(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": 12, "color": grade(0) }),
    );
    ok(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": 59, "color": grade(470) }),
    );
    let clip = clip_of(&session, 0, 0);
    assert_eq!(clip.color_at(10).map(|g| g.brightness), Some(100));
    let full = clip_in(&timeline(&mut session, "full"), "V1#1");
    assert_eq!(full["keyframes"][1]["color"]["brightness"], json!(470));
    // One colour for the whole clip is refused, and says what applies instead.
    let why = refused(
        &mut session,
        "clip.set_effect",
        json!({ "clipIds": ["V1#1"], "effect": colour() }),
    );
    assert!(why.message.contains("keyframes"), "{}", why.message);
    // A grade with a number the tool does not name is refused, not half applied.
    refused(
        &mut session,
        "clip.set_keyframe",
        json!({ "clipId": "V1#1", "frame": 30, "color": { "brightness": 0, "tint": 5 } }),
    );
}

// --------------------------------------------------------------------------- speed ramps

#[test]
fn a_ramp_reaches_the_linked_sound_keeps_the_clips_length_and_reads_back() {
    let mut session = session();
    let before = clip_of(&session, 0, 0).clone();
    let out = ok(
        &mut session,
        "clip.set_ramp",
        json!({ "clipIds": ["V1#1"], "ramp": 500 }),
    );
    assert_eq!(changes_of(&out, "V1#1"), ["retimed"]);
    let (picture, sound) = (clip_of(&session, 0, 0), clip_of(&session, 1, 0));
    assert_eq!((picture.ramp, sound.ramp), (500, 500));
    // Nothing about where the clip is or what it reads has moved.
    assert_eq!(
        (picture.start, picture.duration),
        (before.start, before.duration)
    );
    assert_eq!(picture.source_end(), before.source_end());
    assert_eq!(
        clip_in(&timeline(&mut session, "concise"), "V1#1")["ramp"],
        json!(500)
    );
    // Out of range lands on the limit, and nought takes it off again.
    ok(
        &mut session,
        "clip.set_ramp",
        json!({ "clipIds": ["V1#1"], "ramp": 5000 }),
    );
    assert_eq!(clip_of(&session, 0, 0).ramp, 900);
    ok(
        &mut session,
        "clip.set_ramp",
        json!({ "clipIds": ["V1#1"], "ramp": 0 }),
    );
    assert!(clip_in(&timeline(&mut session, "concise"), "V1#1")
        .get("ramp")
        .is_none());
}

#[test]
fn an_analysis_of_a_ramped_clip_answers_where_on_the_timeline_the_ramp_puts_it() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_ramp",
        json!({ "clipIds": ["A1#1"], "ramp": 500 }),
    );
    // A silence from one second to one and a half seconds into the stretch analysed:
    // media frames 24 to 36 of the clip's 48. At a steady speed those are frames 24
    // to 36 of the clip; with the clip starting slow they come later.
    let host = Fake::saying(
        "[silencedetect @ 0x1] silence_start: 1\n[silencedetect @ 0x1] silence_end: 1.5 | silence_duration: 0.5\n",
    );
    let out = ok_on(
        &mut session,
        &host,
        "media.find_silence",
        json!({ "clip": "A1#1" }),
    );
    let clip = clip_of(&session, 1, 0);
    let silence = &out["silences"][0];
    let (start, end) = (
        silence["start"].as_i64().unwrap(),
        silence["end"].as_i64().unwrap(),
    );
    assert!(
        start > clip.start + 24,
        "later than a steady clip would have it: {start}"
    );
    // And they are the frames at which the clip really is showing that media.
    assert_eq!(
        clip.source_frame_at(start - clip.start) - clip.source.source_start(),
        24
    );
    assert!((clip.source_frame_at(end - clip.start) - clip.source.source_start() - 36).abs() <= 1);
}

#[test]
fn a_still_that_fails_part_way_leaves_nothing_at_the_name_it_was_for() {
    // The short jobs wrote straight to their final name, so one that failed left a
    // short file there, and with overwrite the whole one it replaced was gone.
    #[derive(Default)]
    struct Breaks {
        settled: RefCell<Vec<(PathBuf, Option<PathBuf>)>>,
    }
    impl Host for Breaks {
        fn exists(&self, _path: &Path) -> bool {
            false
        }
        fn ffmpeg(&self, _args: &[String]) -> Result<String, ToolError> {
            Err(ToolError::host("ffmpeg stopped half way", 0))
        }
        fn settle(&self, partial: &Path, destination: Option<&Path>) -> Result<(), ToolError> {
            self.settled
                .borrow_mut()
                .push((partial.to_path_buf(), destination.map(Path::to_path_buf)));
            Ok(())
        }
    }
    let mut session = session();
    let host = Breaks::default();
    let error = call(
        &mut session,
        &host,
        &everything(),
        "export.still",
        still("/out/frame.png", json!(20)),
    )
    .expect_err("the host failed");
    assert!(error.message.contains("half way"), "{}", error.message);
    assert_eq!(
        host.settled.borrow().as_slice(),
        [(PathBuf::from("/out/frame.partial.png"), None)],
        "the part that was written is taken away, and nothing is moved into place"
    );
}
