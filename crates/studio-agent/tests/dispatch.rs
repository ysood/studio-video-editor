//! The one way in: `call`, and what it guarantees whichever tool is called.

use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use studio_agent::host::JobStatus;
use studio_agent::{
    call, mcp, Area, Host, NoHost, Policy, Surface, ToolError, ToolErrorCode, MAX_RESULT_BYTES,
};
use studio_core::edit::{EditCommand, TrackChoice};
use studio_core::export::package::PackagePlan;
use studio_core::export::render::RenderPlan;
use studio_core::history::Editor;
use studio_core::testing::sample_edit;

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

/// Two linked video and audio pairs, at frames 12..60 and 100..124, 24 fps.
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

// --------------------------------------------------------------------------- envelope

#[test]
fn every_answer_is_an_object_that_says_where_the_document_is() {
    let mut session = session();
    for (name, arguments) in [
        ("query.overview", Value::Null),
        ("query.timeline", json!({})),
        ("query.at", json!({ "at": 20 })),
        ("query.media", json!({})),
        ("query.clips", json!({})),
        (
            "timeline.trim_clip",
            json!({ "clipId": "V1#1", "edge": "end", "frame": 50 }),
        ),
        (
            "clip.rename",
            json!({ "clipId": "V1#1", "name": "Opening" }),
        ),
        (
            "edit.batch",
            json!({ "steps": [{ "tool": "clip.rename", "arguments": { "clipId": "V1#2", "name": "Close" } }] }),
        ),
        ("history.undo", Value::Null),
        ("export.status", Value::Null),
    ] {
        let reply = call(&mut session, &NoHost, &everything(), name, arguments)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            reply.result.is_object(),
            "{name} answered with something other than an object"
        );
        assert_eq!(
            reply.result["revision"],
            json!(studio_agent::Session::revision(&session)),
            "{name} did not say where the document is"
        );
    }
}

#[test]
fn a_reply_says_whether_the_document_moved() {
    let mut session = session();
    let read = call(
        &mut session,
        &NoHost,
        &everything(),
        "query.overview",
        Value::Null,
    )
    .unwrap();
    assert!(!read.changed);
    let edit = call(
        &mut session,
        &NoHost,
        &everything(),
        "clip.rename",
        json!({ "clipId": "V1#1", "name": "Opening" }),
    )
    .unwrap();
    assert!(edit.changed);
    // The same again changes nothing, and says so.
    let again = call(
        &mut session,
        &NoHost,
        &everything(),
        "clip.rename",
        json!({ "clipId": "V1#1", "name": "Opening" }),
    )
    .unwrap();
    assert!(!again.changed);
}

// --------------------------------------------------------------------------- policy

#[test]
fn a_tool_that_is_switched_off_cannot_be_called() {
    let mut session = session();
    let policy = Policy::new(Surface::InApp);
    // Off by default, and so refused: what is not offered cannot be reached by name.
    let error = call(
        &mut session,
        &NoHost,
        &policy,
        "project.rename",
        json!({ "name": "Other" }),
    )
    .unwrap_err();
    assert_eq!(error.code, ToolErrorCode::NotAvailable);
    assert_eq!(session.project().name, "Test");
}

#[test]
fn switching_a_tool_on_and_off_is_what_the_policy_records() {
    let mut policy = Policy::new(Surface::InApp);
    let rename = studio_agent::find("project.rename").unwrap();
    let insert = studio_agent::find("timeline.insert_media").unwrap();

    policy.set("project.rename", true);
    assert!(policy.allows(&rename));
    policy.set("project.rename", false);
    assert!(!policy.allows(&rename));
    assert!(
        policy.also.is_empty() && policy.except.is_empty(),
        "back at the default, no trace left"
    );

    policy.set("timeline.insert_media", false);
    assert!(!policy.allows(&insert));
    policy.set("timeline.insert_media", true);
    assert!(policy.allows(&insert));
    assert!(policy.also.is_empty() && policy.except.is_empty());

    // A whole area at once, and one tool inside it held back.
    policy.set("sequence", true);
    policy.set("sequence.remove", false);
    assert!(policy.allows(&studio_agent::find("sequence.add").unwrap()));
    assert!(!policy.allows(&studio_agent::find("sequence.remove").unwrap()));
}

#[test]
fn a_policy_survives_being_written_down_and_read_back() {
    let mut policy = Policy::new(Surface::InApp);
    policy.set("track", true);
    policy.set("export.render", false);
    let text = serde_json::to_string(&policy).unwrap();
    assert_eq!(serde_json::from_str::<Policy>(&text).unwrap(), policy);
}

// --------------------------------------------------------------------------- arguments

#[test]
fn an_argument_the_tool_does_not_have_is_refused_rather_than_dropped() {
    let mut session = session();
    // The spelling a model reaches for first.
    let error = refused(
        &mut session,
        "timeline.move_clip",
        json!({ "clip_id": "V1#1", "start": 0 }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert_eq!(error.remedy.as_deref(), Some("it is spelled clipId"));

    // An optional argument misspelled would otherwise be dropped and the call would go
    // through meaning something else: this one would have moved the clip in place.
    let error = refused(
        &mut session,
        "timeline.move_clip",
        json!({ "clipId": "V1#1", "start": 0, "track": "V1" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert!(error.remedy.unwrap().contains("trackId"));
    assert_eq!(session.project(), &sample_edit_like(&session));
}

/// The document as the session holds it, for asserting that nothing changed.
fn sample_edit_like(session: &Editor) -> studio_core::model::Project {
    session.project().clone()
}

#[test]
fn a_tool_that_takes_nothing_refuses_being_given_something() {
    let mut session = session();
    let error = refused(&mut session, "query.overview", json!({ "sequence": "x" }));
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert_eq!(
        error.remedy.as_deref(),
        Some("this tool takes no arguments")
    );
}

#[test]
fn a_fraction_where_thousandths_are_wanted_is_refused_not_rounded() {
    // Half opacity is 500. A caller writing 0.5 has misread the unit, and rounding it
    // to zero would make the clip invisible without a word.
    let mut session = session();
    let error = refused(
        &mut session,
        "clip.set_transform",
        json!({ "clipIds": ["V1#1"], "opacity": 0.5 }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
}

// --------------------------------------------------------------------------- revision

#[test]
fn a_write_aimed_at_a_document_that_has_moved_is_refused() {
    let mut session = session();
    let seen = ok(&mut session, "query.timeline", json!({}))["revision"].clone();
    // Somebody else edits.
    studio_agent::Session::apply(
        &mut session,
        &EditCommand::RenameProject {
            name: "Moved".into(),
        },
    )
    .unwrap();

    let error = refused(
        &mut session,
        "clip.rename",
        json!({ "clipId": "V1#1", "name": "Opening", "expectedRevision": seen }),
    );
    assert_eq!(error.code, ToolErrorCode::StaleRevision);
    assert!(
        !error.retryable,
        "the same call is refused the same way until it reads again"
    );

    // Reading again and saying so goes through.
    let now = ok(&mut session, "query.overview", Value::Null)["revision"].clone();
    ok(
        &mut session,
        "clip.rename",
        json!({ "clipId": "V1#1", "name": "Opening", "expectedRevision": now }),
    );
}

#[test]
fn a_question_does_not_take_a_revision() {
    let mut session = session();
    let error = refused(
        &mut session,
        "query.timeline",
        json!({ "expectedRevision": 0 }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
}

// --------------------------------------------------------------------------- reading

#[test]
fn a_clip_is_described_briefly_unless_everything_is_asked_for() {
    let mut session = session();
    let brief = ok(&mut session, "query.timeline", json!({}));
    let clip = &brief["tracks"][0]["clips"][0];
    assert_eq!(clip["address"], "V1#1");
    assert_eq!(clip["startTimecode"], "00:00:00:12");
    assert!(
        clip.get("id").is_none(),
        "an id is not what a list is read for"
    );
    assert!(clip.get("linkGroup").is_none());
    assert_eq!(clip["linked"], true, "but that it moves with something is");
    assert!(
        clip.get("enabled").is_none(),
        "enabled is the ordinary case and goes unsaid"
    );

    let full = ok(&mut session, "query.timeline", json!({ "detail": "full" }));
    let clip = &full["tracks"][0]["clips"][0];
    assert!(clip["id"].is_string());
    assert_eq!(clip["linkGroup"].as_array().unwrap().len(), 2);
    assert_eq!(clip["enabled"], true);
}

#[test]
fn a_disabled_clip_says_so_even_when_brief() {
    let mut session = session();
    ok(
        &mut session,
        "clip.set_enabled",
        json!({ "clipIds": ["V1#1"], "enabled": false }),
    );
    let brief = ok(&mut session, "query.timeline", json!({}));
    assert_eq!(brief["tracks"][0]["clips"][0]["enabled"], false);
}

#[test]
fn what_is_read_can_be_said_straight_back() {
    // The loop an agent actually runs: read, pick, act, with no ids in hand.
    let mut session = session();
    let view = ok(&mut session, "query.timeline", json!({}));
    let address = view["tracks"][0]["clips"][1]["address"]
        .as_str()
        .unwrap()
        .to_string();
    let track = view["tracks"][0]["address"].as_str().unwrap().to_string();
    let done = ok(
        &mut session,
        "timeline.move_clip",
        json!({ "clipId": address, "start": 200, "trackId": track }),
    );
    let moved = &done["delta"]["clipsChanged"];
    assert!(moved
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["clip"]["address"] == "V1#2"));
}

/// A timeline of many short clips, to read in pieces.
fn long_timeline(clips: i64) -> Editor {
    let project =
        studio_core::testing::project_with(vec![studio_core::testing::media_with_av(3600)]);
    let (sequence_id, media_id, v1) = (
        project.first_sequence().id,
        project.media[0].id,
        project.first_sequence().tracks[0].id,
    );
    let mut editor = Editor::opened(project);
    for i in 0..clips {
        editor
            .apply(&EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start: i * 10,
                source_start: 0,
                duration: Some(10),
                video_track: TrackChoice::Track(v1),
                audio_track: TrackChoice::Skip,
            })
            .unwrap();
    }
    editor
}

#[test]
fn a_long_timeline_stops_at_the_limit_and_says_where_to_read_on() {
    let mut session = long_timeline(250);
    let first = ok(&mut session, "query.timeline", json!({}));
    assert_eq!(first["tracks"][0]["clips"].as_array().unwrap().len(), 100);
    assert_eq!(first["truncated"]["total"], 250);
    assert_eq!(first["truncated"]["continueFrom"], 1000);

    // Reading on from where it said to, until there is no more, sees every clip.
    let mut seen = std::collections::BTreeSet::new();
    let mut from = json!(0);
    for _ in 0..10 {
        let page = ok(&mut session, "query.timeline", json!({ "from": from }));
        for clip in page["tracks"][0]["clips"].as_array().unwrap() {
            seen.insert(clip["start"].as_i64().unwrap());
        }
        match page.get("truncated") {
            Some(more) => from = more["continueFrom"].clone(),
            None => break,
        }
    }
    assert_eq!(
        seen.len(),
        250,
        "reading in pieces lost or never reached some clips"
    );
}

#[test]
fn a_caller_may_ask_for_fewer_but_not_for_everything() {
    let mut session = long_timeline(700);
    let few = ok(&mut session, "query.timeline", json!({ "limit": 5 }));
    assert_eq!(few["tracks"][0]["clips"].as_array().unwrap().len(), 5);
    let many = ok(&mut session, "query.clips", json!({ "limit": 100000 }));
    assert_eq!(
        many["clips"].as_array().unwrap().len(),
        500,
        "the limit has a ceiling"
    );
    assert_eq!(many["truncated"]["total"], 700);
}

#[test]
fn no_answer_outgrows_what_a_caller_can_read() {
    // The largest thing the catalogue can be asked for: every clip, in full.
    let mut session = long_timeline(700);
    for arguments in [json!({ "detail": "full", "limit": 500 }), json!({})] {
        match call(
            &mut session,
            &NoHost,
            &everything(),
            "query.clips",
            arguments,
        ) {
            Ok(reply) => assert!(reply.result.to_string().len() <= MAX_RESULT_BYTES),
            Err(error) => {
                assert_eq!(error.code, ToolErrorCode::TooLarge);
                assert!(
                    error.remedy.is_some(),
                    "a refusal for size says how to ask for less"
                );
            }
        }
    }
}

#[test]
fn the_bin_can_be_narrowed_to_what_may_be_removed() {
    let mut session = session();
    let all = ok(&mut session, "query.media", json!({}));
    assert_eq!(all["total"], 1);
    let unused = ok(&mut session, "query.media", json!({ "unusedOnly": true }));
    assert_eq!(unused["total"], 0, "the one asset is on the timeline");
}

// --------------------------------------------------------------------------- batch

#[test]
fn a_batch_lands_whole_and_undoes_as_one() {
    let mut session = session();
    let before = session.project().clone();
    let out = ok(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "timeline.split_clips", "arguments": { "clipIds": ["V1#1"], "at": 30 } },
            // Read against the timeline as the split left it: V1#2 is the new right half.
            { "tool": "timeline.delete_clips", "arguments": { "clipIds": ["V1#2"] } },
            { "tool": "clip.rename", "arguments": { "clipId": "V1#1", "name": "Kept" } },
        ]}),
    );
    assert_eq!(out["steps"].as_array().unwrap().len(), 3);
    let v1 = &session.project().first_sequence().tracks[0];
    assert_eq!(v1.clips.len(), 2);
    assert_eq!(v1.clips[0].name, "Kept");
    assert_eq!(v1.clips[0].end(), 30);

    assert!(session.undo());
    assert_eq!(
        session.project(),
        &before,
        "one undo took the whole run back"
    );
    assert!(!session.undo());
}

#[test]
fn a_batch_with_a_step_that_is_refused_changes_nothing() {
    let mut session = session();
    let before = session.project().clone();
    let error = refused(
        &mut session,
        "edit.batch",
        json!({ "steps": [
            { "tool": "clip.rename", "arguments": { "clipId": "V1#1", "name": "Changed" } },
            { "tool": "timeline.delete_clips", "arguments": { "clipIds": ["V1#9"] } },
        ]}),
    );
    assert_eq!(error.code, ToolErrorCode::BadSelector);
    assert_eq!(error.details["step"], 2);
    assert_eq!(error.details["tool"], "timeline.delete_clips");
    assert!(error.message.starts_with("step 2 "));
    assert!(error.remedy.unwrap().contains("Nothing was changed"));
    assert_eq!(session.project(), &before);
    assert!(!session.history_state().can_undo);
}

#[test]
fn a_batch_takes_editing_tools_only() {
    let mut session = session();
    for tool in [
        "query.overview",
        "export.render",
        "history.undo",
        "edit.batch",
        "media.import",
    ] {
        let error = refused(
            &mut session,
            "edit.batch",
            json!({ "steps": [{ "tool": tool }] }),
        );
        assert_eq!(
            error.code,
            ToolErrorCode::BadArguments,
            "{tool} should not batch"
        );
    }
}

#[test]
fn a_batch_is_not_a_way_round_a_tool_being_switched_off() {
    let mut session = session();
    let policy = Policy::new(Surface::InApp);
    let error = call(
        &mut session,
        &NoHost,
        &policy,
        "edit.batch",
        json!({ "steps": [{ "tool": "project.rename", "arguments": { "name": "Other" } }] }),
    )
    .unwrap_err();
    assert_eq!(error.code, ToolErrorCode::NotAvailable);
    assert_eq!(session.project().name, "Test");
}

#[test]
fn a_batch_says_what_it_made_by_names_that_are_true_at_the_end() {
    let mut session = session();
    let media = session.project().media[0].id.to_string();
    let sequence = session.project().first_sequence().name.clone();
    let insert = |start: i64| {
        json!({ "tool": "timeline.insert_media", "arguments": {
            "sequenceId": sequence, "mediaId": media, "start": start, "sourceStart": 0,
            "duration": 10, "videoTrack": "V1", "audioTrack": "skip",
        }})
    };
    let out = ok(
        &mut session,
        "edit.batch",
        json!({ "steps": [insert(200), insert(0)] }),
    );
    // The second insert went in front of the first, so the first is no longer where it
    // was when it was made; the addresses are the ones that hold now.
    assert_eq!(out["created"], json!(["V1#4", "V1#1"]));
}

// --------------------------------------------------------------------------- history

#[test]
fn undo_says_what_it_took_back() {
    let mut session = session();
    ok(
        &mut session,
        "clip.rename",
        json!({ "clipId": "V1#1", "name": "Opening" }),
    );
    // Concise, as every answer is unless asked otherwise: what it took back, and
    // whether there is anything left to take back.
    let out = ok(&mut session, "history.undo", Value::Null);
    assert_eq!(out["did"], "Rename clip");
    assert_eq!(out["canRedo"], true);
    // And in full it is the same fact under the name the full shape uses. Redone and
    // undone again, so what follows still has nothing left to take back.
    let again = ok(&mut session, "history.redo", json!({ "detail": "full" }));
    assert_eq!(again["label"], "Rename clip");
    assert_eq!(again["canUndo"], true);
    ok(&mut session, "history.undo", Value::Null);
    let error = refused(&mut session, "history.undo", Value::Null);
    assert_eq!(error.message, "there is nothing to undo");
}

// --------------------------------------------------------------------------- export

/// A host that records what it was asked to do and does none of it.
#[derive(Default)]
struct Recorder {
    /// Files moved into place, and parts taken away (no destination).
    settled: RefCell<Vec<(PathBuf, Option<PathBuf>)>>,
    renders: RefCell<Vec<(RenderPlan, PathBuf)>>,
    texts: RefCell<Vec<(PathBuf, String)>>,
    packages: RefCell<Vec<PackagePlan>>,
    existing: Vec<PathBuf>,
    running: bool,
}

impl Host for Recorder {
    fn settle(&self, partial: &Path, destination: Option<&Path>) -> Result<(), ToolError> {
        self.settled
            .borrow_mut()
            .push((partial.to_path_buf(), destination.map(Path::to_path_buf)));
        Ok(())
    }
    fn exists(&self, path: &Path) -> bool {
        self.existing.iter().any(|p| p == path)
    }
    fn start_render(&self, plan: RenderPlan, output: &Path) -> Result<(), ToolError> {
        self.renders.borrow_mut().push((plan, output.to_path_buf()));
        Ok(())
    }
    fn write_text(&self, path: &Path, contents: &str) -> Result<(), ToolError> {
        self.texts
            .borrow_mut()
            .push((path.to_path_buf(), contents.to_string()));
        Ok(())
    }
    fn start_package(
        &self,
        _original: &studio_core::model::Project,
        plan: PackagePlan,
    ) -> Result<(), ToolError> {
        self.packages.borrow_mut().push(plan);
        Ok(())
    }
    fn job(&self) -> JobStatus {
        if self.running {
            JobStatus::Running {
                kind: "render".into(),
                fraction: 0.25,
            }
        } else {
            JobStatus::Idle
        }
    }
}

fn render_args(path: &str) -> Value {
    json!({ "sequence": "Sequence 1", "path": path, "settings": { "codec": "h264" } })
}

#[test]
fn a_render_is_planned_here_and_started_by_the_host() {
    let mut session = session();
    let host = Recorder::default();
    let out = call(
        &mut session,
        &host,
        &everything(),
        "export.render",
        render_args("/out/cut.mp4"),
    )
    .unwrap()
    .result;
    assert_eq!(out["started"], true);
    assert_eq!(out["durationFrames"], 124);
    assert_eq!(out["durationTimecode"], "00:00:05:04");
    let renders = host.renders.borrow();
    assert_eq!(renders.len(), 1);
    assert_eq!(renders[0].1, PathBuf::from("/out/cut.mp4"));
    assert_eq!(renders[0].0.args.last().unwrap(), "file:/out/cut.mp4");
}

#[test]
fn a_destination_is_checked_before_the_host_is_asked_for_anything() {
    let mut session = session();
    let host = Recorder {
        existing: vec![PathBuf::from("/out/taken.mp4")],
        ..Recorder::default()
    };
    for (path, why) in [
        ("cut.mp4", "not an absolute path"),
        ("/out/../etc/cut.mp4", "parent folder"),
        ("/out/cut.mov", "does not end in .mp4"),
        ("/out/cut", "does not end in .mp4"),
        ("/out/taken.mp4", "already a file"),
    ] {
        let error = call(
            &mut session,
            &host,
            &everything(),
            "export.render",
            render_args(path),
        )
        .unwrap_err();
        assert_eq!(error.code, ToolErrorCode::InvalidArgument, "{path}");
        assert!(error.message.contains(why), "{path}: {}", error.message);
        assert!(
            error.remedy.is_some(),
            "{path}: a refused path says what would be accepted"
        );
    }
    assert!(host.renders.borrow().is_empty(), "nothing reached the host");

    // Saying so in as many words is what it takes to replace a file.
    let mut args = render_args("/out/taken.mp4");
    args["overwrite"] = json!(true);
    call(&mut session, &host, &everything(), "export.render", args).unwrap();
    assert_eq!(host.renders.borrow().len(), 1);
}

#[test]
fn a_second_export_while_one_runs_is_the_one_refusal_worth_retrying() {
    let mut session = session();
    let host = Recorder {
        running: true,
        ..Recorder::default()
    };
    let error = call(
        &mut session,
        &host,
        &everything(),
        "export.render",
        render_args("/out/cut.mp4"),
    )
    .unwrap_err();
    assert_eq!(error.code, ToolErrorCode::Busy);
    assert!(error.retryable);
    let status = call(
        &mut session,
        &host,
        &everything(),
        "export.status",
        Value::Null,
    )
    .unwrap()
    .result;
    assert_eq!(status["state"], "running");
    assert_eq!(status["fraction"], 0.25);
}

#[test]
fn an_empty_sequence_is_refused_with_what_to_do_about_it() {
    let mut session = Editor::opened(studio_core::testing::project_with(vec![]));
    let host = Recorder::default();
    let error = call(
        &mut session,
        &host,
        &everything(),
        "export.render",
        render_args("/out/cut.mp4"),
    )
    .unwrap_err();
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(error.remedy.unwrap().contains("timeline.insert_media"));
}

#[test]
fn an_interchange_file_is_written_whole_in_the_format_asked_for() {
    let mut session = session();
    let host = Recorder::default();
    for (format, path, marker) in [
        ("otio", "/out/cut.otio", "OTIO_SCHEMA"),
        ("fcp7Xml", "/out/cut.xml", "<xmeml"),
    ] {
        call(
            &mut session,
            &host,
            &everything(),
            "export.interchange",
            json!({ "sequence": "Sequence 1", "format": format, "path": path }),
        )
        .unwrap();
        let texts = host.texts.borrow();
        let (written, contents) = texts.last().unwrap();
        // Beside the destination, then moved there once it is whole.
        let partial = studio_core::export::render::partial_path(Path::new(path));
        assert_eq!(written, &partial);
        assert_eq!(
            host.settled.borrow().last().unwrap(),
            &(partial, Some(PathBuf::from(path)))
        );
        assert!(contents.contains(marker), "{format} did not write {marker}");
    }
}

#[test]
fn a_host_that_cannot_export_says_so_by_name() {
    let mut session = session();
    // A host that can look and finds nothing there, and cannot write.
    struct Blind;
    impl Host for Blind {
        fn exists(&self, _path: &Path) -> bool {
            false
        }
    }
    let error = call(&mut session, &Blind, &everything(), "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": "/out/cut.otio", "overwrite": true })).unwrap_err();
    assert_eq!(error.code, ToolErrorCode::NotAvailable);
}

// --------------------------------------------------------------------------- protocol

fn rpc(session: &mut Editor, message: Value) -> Option<Value> {
    mcp::handle(session, &NoHost, &Policy::new(Surface::External), &message)
}

#[test]
fn a_client_is_greeted_with_a_version_it_asked_for() {
    let mut session = session();
    let out = rpc(&mut session, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } })).unwrap();
    assert_eq!(out["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(out["result"]["serverInfo"]["name"], "studio");
    assert!(out["result"]["capabilities"]["tools"].is_object());

    // One it has never heard of is answered with the newest it does know.
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize",
        "params": { "protocolVersion": "1999-01-01" } }),
    )
    .unwrap();
    assert_eq!(out["result"]["protocolVersion"], mcp::PROTOCOL_VERSIONS[0]);
}

#[test]
fn a_notification_gets_no_answer() {
    let mut session = session();
    assert!(rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .is_none());
}

#[test]
fn the_list_is_the_policy_and_nothing_more() {
    let mut session = session();
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .unwrap();
    let names: Vec<&str> = out["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"query.timeline"));
    assert!(
        !names.contains(&"history.undo"),
        "undo is not for another process"
    );
    assert!(!names.contains(&"project.rename"), "off by default");
}

#[test]
fn a_call_answers_in_text_and_in_structure() {
    let mut session = session();
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "query.overview", "arguments": {} } }),
    )
    .unwrap();
    assert_eq!(out["id"], 7);
    let result = &out["result"];
    assert_eq!(result["isError"], false);
    assert!(result["structuredContent"].is_object());
    let text = result["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        result["structuredContent"],
        "the text is the same answer"
    );
}

#[test]
fn a_refusal_is_a_result_the_model_gets_to_read() {
    let mut session = session();
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "timeline.delete_clips", "arguments": { "clipIds": ["V9#1"] } } }),
    )
    .unwrap();
    assert!(
        out.get("error").is_none(),
        "a refusal a model can act on is not a protocol error"
    );
    assert_eq!(out["result"]["isError"], true);
    assert_eq!(out["result"]["structuredContent"]["code"], "badSelector");
}

#[test]
fn only_a_name_that_is_no_tool_at_all_is_a_protocol_error() {
    let mut session = session();
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "timeline.explode", "arguments": {} } }),
    )
    .unwrap();
    assert_eq!(out["error"]["code"], -32602);
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/list" }),
    )
    .unwrap();
    assert_eq!(out["error"]["code"], -32601);
    // A tool that exists and is switched off is the tool's own refusal, with a remedy.
    let out = rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "project.rename", "arguments": { "name": "x" } } }),
    )
    .unwrap();
    assert_eq!(out["result"]["isError"], true);
    assert_eq!(out["result"]["structuredContent"]["code"], "notAvailable");
}

#[test]
fn a_tool_can_be_switched_back_on_inside_an_area_that_was_switched_off() {
    // An area is switched tool by tool, so no rule about the area is left behind to
    // overrule the one tool somebody then wants.
    let mut policy = Policy::new(Surface::InApp);
    let insert = studio_agent::find("timeline.insert_media").unwrap();
    let trim = studio_agent::find("timeline.trim_clip").unwrap();
    policy.set("timeline", false);
    assert!(!policy.allows(&insert) && !policy.allows(&trim));
    policy.set("timeline.insert_media", true);
    assert!(policy.allows(&insert));
    assert!(!policy.allows(&trim), "the rest of the area stays off");
    // And the whole area back on switches on all of it, which stores only the tool
    // that is off by default, 3D layers being something a person asks for.
    policy.set("timeline", true);
    assert!(policy.allows(&trim));
    assert!(policy.except.is_empty(), "{policy:?}");
    assert_eq!(policy.also, ["timeline.insert_scene"], "{policy:?}");
}

// --------------------------------------------------------------------------- after an edit

#[test]
fn an_edit_too_large_to_describe_is_still_reported_as_done() {
    // Removing a track of many clips changes the document and produces a long account
    // of it. The account being too long must never turn into "that did not happen":
    // the caller would do it again.
    let mut session = long_timeline(900);
    let before = studio_agent::Session::revision(&session);
    let reply = call(
        &mut session,
        &NoHost,
        &everything(),
        "track.remove",
        // In full, because the cap is on the full account of an edit; the concise one
        // is a line per clip and does not reach it.
        json!({ "trackId": "V1", "detail": "full" }),
    )
    .expect("an edit that happened is not a refusal");
    assert!(reply.changed);
    assert_ne!(reply.result["revision"], json!(before));
    assert!(reply.result.to_string().len() <= MAX_RESULT_BYTES);
    // The clips that went are counted even where they are not all named.
    let delta = &reply.result["delta"];
    assert_eq!(delta["clipsRemoved"].as_array().unwrap().len(), 40);
    assert_eq!(delta["more"]["clipsRemoved"], 860);
}

#[test]
fn a_step_of_a_batch_cannot_carry_a_revision_of_its_own() {
    let mut session = session();
    let error = refused(
        &mut session,
        "edit.batch",
        json!({ "steps": [{ "tool": "clip.rename",
            "arguments": { "clipId": "V1#1", "name": "x", "expectedRevision": 0 } }] }),
    );
    assert_eq!(error.code, ToolErrorCode::BadArguments);
    assert!(error.remedy.unwrap().contains("on the batch itself"));

    // On the batch, it is checked like any other write.
    let error = refused(
        &mut session,
        "edit.batch",
        json!({ "expectedRevision": 999, "steps": [{ "tool": "clip.rename",
            "arguments": { "clipId": "V1#1", "name": "x" } }] }),
    );
    assert_eq!(error.code, ToolErrorCode::StaleRevision);
}

#[test]
fn reading_on_always_gets_somewhere_even_when_clips_lie_across_the_join() {
    // Three clips on three tracks, all lying across frame 50, and a limit of one.
    let project =
        studio_core::testing::project_with(vec![studio_core::testing::media_with_av(3600)]);
    let (sequence_id, media_id) = (project.first_sequence().id, project.media[0].id);
    let mut editor = Editor::opened(project);
    for (start, duration) in [(0, 100), (50, 150), (60, 240)] {
        editor
            .apply(&EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start,
                source_start: 0,
                duration: Some(duration),
                video_track: TrackChoice::New,
                audio_track: TrackChoice::Skip,
            })
            .unwrap();
    }
    let mut from = json!(0);
    let mut places = Vec::new();
    for _ in 0..6 {
        let page = ok(
            &mut editor,
            "query.timeline",
            json!({ "from": from, "limit": 1 }),
        );
        match page.get("truncated") {
            Some(more) => {
                from = more["continueFrom"].clone();
                assert!(
                    !places.contains(&from),
                    "told to read on from {from} twice: {places:?}"
                );
                places.push(from.clone());
            }
            None => return,
        }
    }
    panic!("never reached the end: {places:?}");
}

#[test]
fn a_message_that_is_not_one_request_is_answered_and_not_ignored() {
    // A batch, a bare value and a message with no version used to get no answer at
    // all, which leaves a client waiting for good.
    let mut session = session();
    for message in [
        json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]),
        json!(7),
        json!({ "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": null }),
    ] {
        let out =
            rpc(&mut session, message.clone()).unwrap_or_else(|| panic!("{message} got no answer"));
        assert_eq!(out["error"]["code"], json!(-32600), "{message}");
        assert_eq!(out["id"], Value::Null, "{message}");
    }
    // A notification is still answered with nothing, and so is an answer.
    assert!(rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .is_none());
    assert!(rpc(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 9, "result": {} })
    )
    .is_none());
}

#[test]
fn an_export_is_refused_where_its_working_name_is_already_taken() {
    let mut session = session();
    let host = Recorder {
        existing: vec![PathBuf::from("/out/cut.partial.otio")],
        ..Recorder::default()
    };
    let error = call(
        &mut session,
        &host,
        &everything(),
        "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": "/out/cut.otio" }),
    )
    .unwrap_err();
    assert_eq!(error.code, ToolErrorCode::InvalidArgument);
    assert!(
        error.message.contains("cut.partial.otio"),
        "{}",
        error.message
    );
    assert!(host.texts.borrow().is_empty(), "nothing was written");
}

#[test]
fn cancelling_says_what_is_running_when_it_could_not_stop_it() {
    let mut session = session();
    let idle = call(
        &mut session,
        &Recorder::default(),
        &everything(),
        "export.cancel",
        json!({}),
    )
    .unwrap()
    .result;
    assert_eq!(idle["cancelled"], json!(false));
    assert_eq!(idle["note"], json!("nothing was running"));
    let busy = Recorder {
        running: true,
        ..Recorder::default()
    };
    let out = call(
        &mut session,
        &busy,
        &everything(),
        "export.cancel",
        json!({}),
    )
    .unwrap()
    .result;
    assert_eq!(out["job"]["state"], json!("running"));
    assert_eq!(out["note"], json!("the job is still running"));
}
