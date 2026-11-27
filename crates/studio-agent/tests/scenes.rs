//! 3D layers through the catalogue: building a scene, reading it back, and what an
//! export does with a layer that has or has not been baked.

use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::Path;
use studio_agent::{call, Area, Host, NoHost, Policy, Surface, ToolError, ToolErrorCode};
use studio_core::export::render::RenderPlan;
use studio_core::history::Editor;
use studio_core::model::Project;
use studio_core::scene::bake::{BakeKey, Baked};
use studio_core::scene::script::{ScriptKey, ScriptReport};
use studio_core::testing::sample_edit;

fn everything() -> Policy {
    Policy {
        surface: Surface::InApp,
        also: Area::ALL.iter().map(|a| a.as_str().to_string()).collect(),
        except: Vec::new(),
    }
}

fn ok_on(session: &mut Editor, host: &dyn Host, name: &str, arguments: Value) -> Value {
    call(session, host, &everything(), name, arguments)
        .unwrap_or_else(|e| panic!("{name} was refused: {e:?}"))
        .result
}

fn ok(session: &mut Editor, name: &str, arguments: Value) -> Value {
    ok_on(session, &NoHost, name, arguments)
}

fn refused_on(session: &mut Editor, host: &dyn Host, name: &str, arguments: Value) -> ToolError {
    call(session, host, &everything(), name, arguments).expect_err("should have been refused")
}

/// The sample edit with a scene called Logo on a new track above it.
fn with_logo() -> Editor {
    let mut session = Editor::opened(sample_edit());
    ok(&mut session, "scene.add", json!({ "name": "Logo" }));
    ok(
        &mut session,
        "timeline.insert_scene",
        json!({ "sequenceId": "Sequence 1", "sceneId": "Logo", "start": 30, "duration": 48, "track": "new" }),
    );
    session
}

/// A host that has every bake, or none, and records what it was asked to write.
#[derive(Default)]
struct Bakes {
    has: bool,
    renders: RefCell<Vec<RenderPlan>>,
    texts: RefCell<Vec<String>>,
}

impl Host for Bakes {
    fn baked_scene(&self, _: &BakeKey) -> Option<Baked> {
        self.has.then(|| Baked {
            path: "/bakes/logo.mov".into(),
        })
    }
    fn exists(&self, _: &Path) -> bool {
        false
    }
    fn settle(&self, _: &Path, _: Option<&Path>) -> Result<(), ToolError> {
        Ok(())
    }
    fn start_render(&self, plan: RenderPlan, _: &Path) -> Result<(), ToolError> {
        self.renders.borrow_mut().push(plan);
        Ok(())
    }
    fn write_text(&self, _: &Path, contents: &str) -> Result<(), ToolError> {
        self.texts.borrow_mut().push(contents.to_string());
        Ok(())
    }
}

/// A host that knows what a window made of one script, and of nothing else.
struct Ran(Option<ScriptReport>);

impl Host for Ran {
    fn script_report(&self, _: &ScriptKey) -> Option<ScriptReport> {
        self.0.clone()
    }
}

fn script_state(session: &mut Editor, host: &dyn Host) -> Value {
    ok_on(session, host, "query.scene", json!({ "scene": "Logo" }))
}

// --------------------------------------------------------------------------- the tools

#[test]
fn a_scene_is_added_named_read_and_placed() {
    let mut session = Editor::opened(sample_edit());
    let added = ok(&mut session, "scene.add", json!({ "name": "Logo" }));
    assert_eq!(added["changed"], json!(["scene Logo added"]));

    let overview = ok(&mut session, "query.overview", json!(null));
    assert_eq!(
        overview["scenes"],
        json!([{ "name": "Logo", "nodes": 3, "clips": 0 }])
    );

    let read = ok(&mut session, "query.scene", json!({ "scene": "logo" }));
    assert_eq!(read["name"], "Logo");
    assert_eq!(read["nodes"].as_array().unwrap().len(), 3);
    assert!(
        read["nodes"][0].get("id").is_none(),
        "concise leaves ids out"
    );
    assert_eq!(read["script"], "");
    let full = ok(
        &mut session,
        "query.scene",
        json!({ "scene": "Logo", "detail": "full" }),
    );
    assert!(full["nodes"][0]["id"].is_string() && full["id"].is_string());
}

#[test]
fn a_scene_clip_reads_by_the_scene_name_and_the_scene_by_its_clips() {
    let mut session = with_logo();
    let timeline = ok(&mut session, "query.timeline", json!({}));
    let clip = &timeline["tracks"][1]["clips"][0];
    assert_eq!(clip["scene"], "Logo");
    assert!(clip.get("mediaName").is_none(), "a scene clip has no file");
    assert_eq!(
        (clip["start"].as_i64(), clip["end"].as_i64()),
        (Some(30), Some(78))
    );
    let first = &timeline["tracks"][0]["clips"][0];
    assert!(
        first.get("scene").is_none(),
        "a file clip says nothing of scenes"
    );

    let overview = ok(&mut session, "query.overview", json!(null));
    assert_eq!(overview["scenes"][0]["clips"], 1);
}

#[test]
fn nodes_and_script_replace_whole_and_a_new_node_needs_no_id() {
    let mut session = Editor::opened(sample_edit());
    ok(&mut session, "scene.add", json!({ "name": "Logo" }));
    let ball = json!({
        "name": "Ball", "kind": { "type": "sphere" }, "visible": true,
        "transform": {
            "position": { "x": 0, "y": 1000, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0 },
            "scale": { "x": 1000, "y": 1000, "z": 1000 }
        },
        "color": { "r": 255, "g": 0, "b": 0 },
        "keyframes": []
    });
    let done = ok(
        &mut session,
        "scene.set_nodes",
        json!({ "sceneId": "Logo", "nodes": [ball] }),
    );
    assert_eq!(done["changed"], json!(["scene Logo nodes"]));
    let script = "ctx.nodes.Ball.rotation.y = 1; return (frame) => {};";
    let done = ok(
        &mut session,
        "scene.set_script",
        json!({ "sceneId": "Logo", "script": script }),
    );
    assert_eq!(done["changed"], json!(["scene Logo script"]));
    let read = ok(&mut session, "query.scene", json!({ "scene": "Logo" }));
    assert_eq!(read["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(read["nodes"][0]["name"], "Ball");
    assert_eq!(read["script"], script);
}

#[test]
fn a_background_is_set_read_and_cleared() {
    let mut session = with_logo();
    let read = ok(&mut session, "query.scene", json!({ "scene": "Logo" }));
    assert_eq!(read["background"], Value::Null);

    let grey = json!({ "r": 64, "g": 64, "b": 64 });
    let done = ok(
        &mut session,
        "scene.set_background",
        json!({ "sceneId": "Logo", "color": grey }),
    );
    assert_eq!(done["changed"], json!(["scene Logo background"]));
    let read = ok(&mut session, "query.scene", json!({ "scene": "Logo" }));
    assert_eq!(read["background"], grey);

    ok(
        &mut session,
        "scene.set_background",
        json!({ "sceneId": "Logo", "color": null }),
    );
    let read = ok(&mut session, "query.scene", json!({ "scene": "Logo" }));
    assert_eq!(read["background"], Value::Null);
}

#[test]
fn a_scene_in_use_cannot_be_removed_and_a_renamed_one_still_answers() {
    let mut session = with_logo();
    let error = refused_on(
        &mut session,
        &NoHost,
        "scene.remove",
        json!({ "sceneId": "Logo" }),
    );
    assert_eq!(error.code, ToolErrorCode::SceneInUse);
    assert!(error.remedy.is_some());

    let renamed = ok(
        &mut session,
        "scene.rename",
        json!({ "sceneId": "Logo", "name": "Title" }),
    );
    assert_eq!(renamed["changed"], json!(["scene Title renamed"]));
    let timeline = ok(&mut session, "query.timeline", json!({}));
    assert_eq!(timeline["tracks"][1]["clips"][0]["scene"], "Title");

    ok(&mut session, "scene.add", json!({ "name": "Spare" }));
    let gone = ok(&mut session, "scene.remove", json!({ "sceneId": "Spare" }));
    assert_eq!(gone["changed"], json!(["scene Spare removed"]));
}

#[test]
fn an_unknown_scene_is_a_selector_error_that_names_it() {
    let mut session = with_logo();
    let error = refused_on(
        &mut session,
        &NoHost,
        "query.scene",
        json!({ "scene": "Nope" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadSelector);
    assert!(error.message.contains("Nope"), "{}", error.message);
    let error = refused_on(
        &mut session,
        &NoHost,
        "scene.rename",
        json!({ "sceneId": "Nope", "name": "x" }),
    );
    assert_eq!(error.code, ToolErrorCode::BadSelector);
}

// --------------------------------------------------------------------------- exports

fn render_args() -> Value {
    json!({ "sequence": "Sequence 1", "path": "/out/cut.mp4", "settings": { "codec": "h264" } })
}

#[test]
fn an_export_of_an_unbaked_layer_says_so_and_starts_nothing() {
    let mut session = with_logo();
    let host = Bakes::default();
    for (name, arguments) in [
        ("export.render", render_args()),
        (
            "export.still",
            json!({ "sequence": "Sequence 1", "at": 40, "path": "/out/a.png" }),
        ),
        (
            "export.interchange",
            json!({ "sequence": "Sequence 1", "format": "otio", "path": "/out/a.otio" }),
        ),
        (
            "export.package",
            json!({ "sequence": "Sequence 1", "folder": "/out/pkg" }),
        ),
    ] {
        let error = refused_on(&mut session, &host, name, arguments);
        assert_eq!(error.code, ToolErrorCode::Host, "{name}");
        assert!(
            error.message.contains("1 3D layer has not been baked"),
            "{name}: {}",
            error.message
        );
        assert!(error.remedy.unwrap().contains("Studio"), "{name}");
    }
    assert!(host.renders.borrow().is_empty() && host.texts.borrow().is_empty());
}

/// A host that can bake: it has no bakes until it is asked, and then makes them, or
/// does not, or cannot.
struct CanBake {
    baked: Cell<bool>,
    asked: Cell<u32>,
    /// What asking does: make the bakes, make none, or fail.
    outcome: Result<bool, ToolError>,
    renders: Cell<u32>,
}

impl CanBake {
    fn new(outcome: Result<bool, ToolError>) -> Self {
        Self {
            baked: Cell::new(false),
            asked: Cell::new(0),
            outcome,
            renders: Cell::new(0),
        }
    }
}

impl Host for CanBake {
    fn baked_scene(&self, _: &BakeKey) -> Option<Baked> {
        self.baked.get().then(|| Baked {
            path: "/bakes/logo.mov".into(),
        })
    }
    fn bake_scenes(&self, project: &Project) -> Result<(), ToolError> {
        assert!(!project.scenes.is_empty(), "it is handed the project");
        self.asked.set(self.asked.get() + 1);
        self.outcome.clone().map(|made| self.baked.set(made))
    }
    fn exists(&self, _: &Path) -> bool {
        false
    }
    fn start_render(&self, _: RenderPlan, _: &Path) -> Result<(), ToolError> {
        self.renders.set(self.renders.get() + 1);
        Ok(())
    }
}

#[test]
fn an_export_with_unbaked_layers_asks_the_host_to_bake_once_and_goes_on() {
    let mut session = with_logo();
    let host = CanBake::new(Ok(true));
    ok_on(&mut session, &host, "export.render", render_args());
    assert_eq!((host.asked.get(), host.renders.get()), (1, 1));
}

#[test]
fn an_export_still_refuses_when_baking_did_not_make_the_movies() {
    let mut session = with_logo();
    let host = CanBake::new(Ok(false));
    let error = refused_on(&mut session, &host, "export.render", render_args());
    assert_eq!(host.asked.get(), 1, "asked once, not again and again");
    assert!(error.message.contains("1 3D layer has not been baked"));
    assert_eq!(host.renders.get(), 0);
}

#[test]
fn an_export_says_what_the_host_said_when_it_could_not_bake() {
    let mut session = with_logo();
    let why = ToolError::host("the app is needed to bake 3D layers", 0)
        .with_remedy("set STUDIO_APP to where it is");
    let host = CanBake::new(Err(why.clone()));
    let error = refused_on(&mut session, &host, "export.render", render_args());
    assert_eq!(error.message, why.message);
    assert_eq!(error.remedy, why.remedy);
    assert_eq!(host.renders.get(), 0);
}

#[test]
fn an_export_with_nothing_to_bake_never_asks() {
    let mut session = Editor::opened(sample_edit());
    let host = CanBake::new(Ok(true));
    ok_on(&mut session, &host, "export.render", render_args());
    assert_eq!(host.asked.get(), 0);
    // Nor when every layer has its movie already.
    let mut session = with_logo();
    let host = CanBake::new(Ok(true));
    host.baked.set(true);
    ok_on(&mut session, &host, "export.render", render_args());
    assert_eq!(host.asked.get(), 0);
}

#[test]
fn a_baked_layer_is_exported_as_the_movie_it_was_baked_to() {
    let mut session = with_logo();
    let host = Bakes {
        has: true,
        ..Bakes::default()
    };
    ok_on(&mut session, &host, "export.render", render_args());
    let plan = host.renders.borrow_mut().remove(0);
    assert!(
        plan.args.iter().any(|a| a == "file:/bakes/logo.mov"),
        "the render reads the baked file: {:?}",
        plan.args
    );
    ok_on(
        &mut session,
        &host,
        "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": "/out/a.otio" }),
    );
    assert!(host.texts.borrow()[0].contains("/bakes/logo.mov"));
    // The document itself still holds a scene clip: baking is for the export only.
    let timeline = ok(&mut session, "query.timeline", json!({}));
    assert_eq!(timeline["tracks"][1]["clips"][0]["scene"], "Logo");
}

#[test]
fn a_layer_in_another_sequence_does_not_hold_up_this_one() {
    let mut session = Editor::opened(sample_edit());
    ok(
        &mut session,
        "sequence.add",
        json!({ "name": "Other", "format": {
            "width": 1920, "height": 1080, "frameRate": { "num": 24, "den": 1 }, "sampleRate": 48000
        }}),
    );
    ok(&mut session, "scene.add", json!({ "name": "Logo" }));
    ok(
        &mut session,
        "timeline.insert_scene",
        json!({ "sequenceId": "Other", "sceneId": "Logo", "start": 0, "track": "new" }),
    );
    let host = Bakes::default();
    ok_on(&mut session, &host, "export.render", render_args());
    assert_eq!(host.renders.borrow().len(), 1);
    let error = refused_on(
        &mut session,
        &host,
        "export.render",
        json!({ "sequence": "Other", "path": "/out/o.mp4", "settings": { "codec": "h264" } }),
    );
    assert!(error.message.contains("not been baked"));
}

// --------------------------------------------------------------------------- script state

#[test]
fn a_script_no_window_has_run_is_not_run() {
    let mut session = with_logo();
    let set = ok(
        &mut session,
        "scene.set_script",
        json!({ "sceneId": "Logo", "script": "return () => {};" }),
    );
    assert_eq!(set["next"], "query.scene says whether it ran");

    let read = script_state(&mut session, &Ran(None));
    assert_eq!(read["scriptState"], "notRun");
    assert!(read.get("scriptError").is_none());
}

#[test]
fn a_script_that_ran_clean_is_ok() {
    let mut session = with_logo();
    ok(
        &mut session,
        "scene.set_script",
        json!({ "sceneId": "Logo", "script": "return () => {};" }),
    );
    let read = script_state(&mut session, &Ran(Some(ScriptReport { error: None })));
    assert_eq!(read["scriptState"], "ok");
    assert!(read.get("scriptError").is_none());
}

#[test]
fn a_script_that_failed_says_how() {
    let mut session = with_logo();
    ok(
        &mut session,
        "scene.set_script",
        json!({ "sceneId": "Logo", "script": "nope();" }),
    );
    let failed = ScriptReport {
        error: Some("nope is not defined (line 1)".into()),
    };
    let read = script_state(&mut session, &Ran(Some(failed)));
    assert_eq!(read["scriptState"], "error");
    assert_eq!(read["scriptError"], "nope is not defined (line 1)");
}

#[test]
fn an_empty_script_is_ok_without_asking_anyone() {
    let mut session = with_logo();
    let read = script_state(&mut session, &NoHost);
    assert_eq!(read["script"], "");
    assert_eq!(read["scriptState"], "ok");
}

#[test]
fn the_report_is_read_from_the_folder_by_the_key_of_the_script_now() {
    struct Folder(std::path::PathBuf);
    impl Host for Folder {
        fn script_report(&self, key: &ScriptKey) -> Option<ScriptReport> {
            studio_agent::host::read_script_report(&self.0, key)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let host = Folder(dir.path().to_path_buf());
    let mut session = with_logo();
    let script = |session: &mut Editor, text: &str| {
        ok(
            session,
            "scene.set_script",
            json!({ "sceneId": "Logo", "script": text }),
        );
        let scene = session.project().scenes[0].clone();
        studio_core::scene::script::script_key(&scene)
    };

    let key = script(&mut session, "nope();");
    assert_eq!(script_state(&mut session, &host)["scriptState"], "notRun");
    let report = ScriptReport {
        error: Some("boom".into()),
    };
    studio_agent::host::write_script_report(dir.path(), &key, &report).unwrap();
    assert_eq!(script_state(&mut session, &host)["scriptState"], "error");

    script(&mut session, "other();");
    assert_eq!(script_state(&mut session, &host)["scriptState"], "notRun");
}
