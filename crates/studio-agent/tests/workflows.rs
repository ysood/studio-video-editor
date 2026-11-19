//! The tasks an assistant is actually asked to do, each with a way of telling whether
//! it was done.
//!
//! This is the task set an evaluation of the tools would run a model against: realistic
//! requests, several calls long, each paired with a verifier that looks at the document
//! rather than at the calls. Here the part of the model is played by a script, the
//! reference solution, which proves three things a model run could not prove cheaply:
//! that every task can be done at all, that it can be done with only the tools offered
//! by default, and that it fits inside the number of steps the assistant is given.
//!
//! When a task stops being solvable that way, a tool was removed, renamed or switched
//! off by default, and this says so before a model has to discover it.
//!
//! To run the same tasks against a model, give it `prompt` and the default surface,
//! let it call `studio_agent::call`, and apply `verify` to what is left. That costs
//! money, so nothing here does it.

use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::Path;
use studio_agent::{call, Host, JobStatus, Policy, Surface, ToolError};
use studio_core::edit::{EditCommand, TrackChoice};
use studio_core::export::render::RenderPlan;
use studio_core::history::Editor;
use studio_core::model::Project;
use studio_core::testing::{media_with_av, project_with};

/// How many times the assistant may go round before it is stopped (`MAX_STEPS` in the
/// shell's chat loop). A reference solution has to fit inside it.
const STEP_BUDGET: usize = 8;

/// A host that answers the way the real one would for the fixtures below.
#[derive(Default)]
struct Studio {
    renders: RefCell<Vec<RenderPlan>>,
}

impl Host for Studio {
    fn exists(&self, _path: &Path) -> bool {
        false
    }
    fn start_render(&self, plan: RenderPlan, _output: &Path) -> Result<(), ToolError> {
        self.renders.borrow_mut().push(plan);
        Ok(())
    }
    fn job(&self) -> JobStatus {
        JobStatus::Idle
    }
    /// Two silences in whatever was asked about: one to two seconds, and three to
    /// three and a half.
    fn ffmpeg(&self, _args: &[String]) -> Result<String, ToolError> {
        Ok("[silencedetect @ 0x1] silence_start: 1\n\
            [silencedetect @ 0x1] silence_end: 2 | silence_duration: 1\n\
            [silencedetect @ 0x1] silence_start: 3\n\
            [silencedetect @ 0x1] silence_end: 3.5 | silence_duration: 0.5\n"
            .into())
    }
}

/// One linked interview clip, 24 fps, on V1 and A1 from frame 0 for five seconds.
fn interview() -> Editor {
    let project = project_with(vec![media_with_av(60)]);
    let (sequence_id, media_id, v1, a1) = (
        project.first_sequence().id,
        project.media[0].id,
        project.first_sequence().tracks[0].id,
        project.first_sequence().tracks[1].id,
    );
    let mut editor = Editor::opened(project);
    editor
        .apply(&EditCommand::InsertMedia {
            sequence_id,
            media_id,
            start: 0,
            source_start: 0,
            duration: Some(120),
            video_track: TrackChoice::Track(v1),
            audio_track: TrackChoice::Track(a1),
        })
        .unwrap();
    editor
}

/// An assistant, as far as the tools can tell: it calls them, and it is counted.
struct Assistant<'a> {
    editor: &'a mut Editor,
    host: &'a Studio,
    policy: Policy,
    steps: usize,
}

impl Assistant<'_> {
    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.steps += 1;
        call(self.editor, self.host, &self.policy, name, arguments)
            .unwrap_or_else(|e| panic!("{name} was refused: {} ({:?})", e.message, e.remedy))
            .result
    }
}

struct Task {
    /// What a person would type.
    prompt: &'static str,
    /// One way of doing it, with only what is offered.
    solve: fn(&mut Assistant<'_>),
    /// Whether it was done, judged from the document and the host, never the calls.
    verify: fn(&Project, &Studio) -> Result<(), String>,
}

fn check(holds: bool, why: &str) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(why.to_string())
    }
}

const TASKS: &[Task] = &[
    Task {
        prompt: "Cut the dead air out of the interview.",
        solve: |a| {
            let found = a.call("media.find_silence", json!({ "clip": "A1#1" }));
            let silences = found["silences"].as_array().unwrap().clone();
            // Back to front, so cutting one does not move the frames of the next.
            let mut steps = Vec::new();
            for silence in silences.iter().rev() {
                let (start, end) = (silence["start"].clone(), silence["end"].clone());
                steps.push(json!({ "tool": "timeline.split_clips", "arguments": { "clipIds": [format!("A1@{end}")], "at": end } }));
                steps.push(json!({ "tool": "timeline.split_clips", "arguments": { "clipIds": [format!("A1@{start}")], "at": start } }));
                steps.push(json!({ "tool": "timeline.delete_clips", "arguments": { "clipIds": [format!("A1@{start}")] } }));
            }
            a.call("edit.batch", json!({ "steps": steps }));
        },
        verify: |project, _| {
            let sequence = project.first_sequence();
            let covered = |track: usize, frame: i64| {
                sequence.tracks[track]
                    .clips
                    .iter()
                    .any(|c| c.contains(frame))
            };
            // The silences were at 24..48 and 72..84, and the picture goes with the sound.
            check(
                !covered(1, 30) && !covered(1, 78),
                "a silence is still on A1",
            )?;
            check(
                !covered(0, 30) && !covered(0, 78),
                "the picture over a silence is still on V1",
            )?;
            check(
                covered(1, 10) && covered(1, 60) && covered(1, 100),
                "something that was not silent was cut",
            )
        },
    },
    Task {
        prompt: "Put the same shot on the end twice more, back to back.",
        solve: |a| {
            let overview = a.call("query.overview", json!({}));
            let sequence = overview["sequences"][0]["name"].clone();
            let media = a.call("query.timeline", json!({ "detail": "full" }))["tracks"][0]["clips"]
                [0]["mediaId"]
                .clone();
            let insert = json!({ "tool": "timeline.insert_media", "arguments": {
                "sequenceId": sequence, "mediaId": media, "start": "end", "sourceStart": 0,
                "duration": 48, "videoTrack": "V1", "audioTrack": "A1",
            }});
            a.call("edit.batch", json!({ "steps": [insert, insert] }));
        },
        verify: |project, _| {
            let v1 = &project.first_sequence().tracks[0].clips;
            check(v1.len() == 3, "V1 should hold three clips")?;
            check(
                v1[1].start == 120 && v1[2].start == 168,
                "the new clips are not back to back on the end",
            )
        },
    },
    Task {
        prompt: "Slow the interview to half speed and fade it out over the last second.",
        solve: |a| {
            a.call("edit.batch", json!({ "steps": [
                { "tool": "clip.set_speed", "arguments": { "clipIds": ["V1#1"], "speed": 500 } },
                { "tool": "clip.set_fade", "arguments": { "clipIds": ["V1#1"], "fadeOut": 24 } },
            ]}));
        },
        verify: |project, _| {
            let sequence = project.first_sequence();
            let (picture, sound) = (&sequence.tracks[0].clips[0], &sequence.tracks[1].clips[0]);
            check(
                picture.speed == 500 && sound.speed == 500,
                "picture and sound are not both at half speed",
            )?;
            check(
                picture.duration == 240,
                "half speed should have doubled the length",
            )?;
            check(
                picture.fade_out == 24 && sound.fade_out == 24,
                "the fade is not a second long on both",
            )
        },
    },
    Task {
        prompt: "The interview is too quiet. Bring it up 6 dB and give it a warmer, punchier look.",
        solve: |a| {
            a.call("edit.batch", json!({ "steps": [
                { "tool": "clip.set_gain", "arguments": { "clipIds": ["A1#1"], "gain": 6000 } },
                { "tool": "clip.set_effect", "arguments": { "clipIds": ["V1#1"], "effect":
                    { "type": "color", "brightness": 0, "contrast": 1150, "saturation": 1200, "gamma": 1000 } } },
            ]}));
        },
        verify: |project, _| {
            let sequence = project.first_sequence();
            check(
                sequence.tracks[1].clips[0].gain == 6000,
                "the sound is not 6 dB up",
            )?;
            check(
                sequence.tracks[0].clips[0].effects.len() == 1,
                "the picture has no grade",
            )
        },
    },
    Task {
        prompt: "Send me a quick draft of just the first two seconds.",
        solve: |a| {
            let overview = a.call("query.overview", json!({}));
            let sequence = overview["sequences"][0]["name"].clone();
            a.call("export.render", json!({
                "sequence": sequence, "path": "/out/draft.mp4",
                "settings": { "codec": "h264", "quality": "draft", "range": { "start": 0, "end": 48 } },
            }));
            a.call("export.status", json!({}));
        },
        verify: |_, host| {
            let renders = host.renders.borrow();
            check(
                renders.len() == 1,
                "exactly one render should have been started",
            )?;
            check(
                renders[0].duration_frames == 48,
                "the render is not two seconds long",
            )
        },
    },
];

#[test]
fn every_task_can_be_done_with_the_tools_offered_by_default_inside_the_step_budget() {
    for task in TASKS {
        // Both callers: the pane in the app, and a client in another process.
        for surface in [Surface::InApp, Surface::External] {
            let mut editor = interview();
            let host = Studio::default();
            let mut assistant = Assistant {
                editor: &mut editor,
                host: &host,
                policy: Policy::new(surface),
                steps: 0,
            };
            (task.solve)(&mut assistant);
            let steps = assistant.steps;
            assert!(
                steps <= STEP_BUDGET,
                "\"{}\" took {steps} calls, more than the {STEP_BUDGET} the assistant is given",
                task.prompt
            );
            if let Err(why) = (task.verify)(editor.project(), &host) {
                panic!("\"{}\" was not done: {why}", task.prompt);
            }
        }
    }
}

#[test]
fn a_verifier_tells_done_from_not_done() {
    // A verifier that passes on an untouched document would pass a model that did
    // nothing, which is the one result an evaluation must never report as success.
    for task in TASKS {
        let editor = interview();
        assert!(
            (task.verify)(editor.project(), &Studio::default()).is_err(),
            "\"{}\" reads as done before anything was done",
            task.prompt
        );
    }
}

#[test]
fn an_edit_made_of_several_changes_is_one_step_to_undo() {
    // Every reference solution that edits does so through one batch, so that "undo
    // that" after any of these requests takes the whole request back.
    for task in TASKS {
        let mut editor = interview();
        let host = Studio::default();
        let before = editor.project().clone();
        let mut assistant = Assistant {
            editor: &mut editor,
            host: &host,
            policy: Policy::new(Surface::InApp),
            steps: 0,
        };
        (task.solve)(&mut assistant);
        if editor.project() == &before {
            continue; // an export changes nothing
        }
        assert!(editor.undo());
        assert_eq!(
            editor.project(),
            &before,
            "\"{}\" needed more than one undo",
            task.prompt
        );
    }
}
