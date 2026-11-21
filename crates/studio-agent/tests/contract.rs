//! The rules every tool has to keep, checked against the whole catalogue.
//!
//! These are the guardrails. Each one is a property a caller leans on without being
//! told, so each one is asserted here for every tool there is, including the ones that
//! have not been written yet: a tool added tomorrow is held to all of this the moment
//! it is added to its area.

use serde_json::{json, Value};
use std::collections::BTreeSet;
use studio_agent::{
    call, catalogue, find_by_wire, mcp, Area, NoHost, Policy, Surface, CATALOGUE_VERSION,
};
use studio_core::history::Editor;

#[test]
fn a_tool_is_named_for_the_area_it_is_filed_under() {
    for tool in catalogue() {
        let (area, verb) = tool
            .name
            .split_once('.')
            .unwrap_or_else(|| panic!("{} is not area.verb", tool.name));
        assert_eq!(
            area,
            tool.area.as_str(),
            "{} is filed under another area",
            tool.name
        );
        assert!(
            !verb.is_empty() && verb.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{}: the part after the dot is lower case words joined by underscores",
            tool.name
        );
    }
}

#[test]
fn every_area_is_listed_once_and_every_tool_is_in_a_listed_area() {
    let listed: BTreeSet<&str> = Area::ALL.iter().map(|a| a.as_str()).collect();
    assert_eq!(listed.len(), Area::ALL.len(), "an area is listed twice");
    for tool in catalogue() {
        assert!(listed.contains(tool.area.as_str()), "{}", tool.name);
    }
}

#[test]
fn names_are_unique_and_fit_every_carrier() {
    let tools = catalogue();
    let names: BTreeSet<_> = tools.iter().map(|t| t.name.clone()).collect();
    assert_eq!(names.len(), tools.len(), "two tools share a name");

    let wires: BTreeSet<_> = tools.iter().map(|t| t.wire_name()).collect();
    assert_eq!(wires.len(), tools.len(), "two tools share a wire name");

    for tool in &tools {
        // The Model Context Protocol: 1 to 128 of letters, digits, underscore, hyphen
        // and dot.
        assert!(
            (1..=128).contains(&tool.name.len())
                && tool
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)),
            "{} is not a name the protocol allows",
            tool.name
        );
        // The model providers' function calling: 1 to 64 of letters, digits,
        // underscore and hyphen.
        let wire = tool.wire_name();
        assert!(
            (1..=64).contains(&wire.len())
                && wire
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)),
            "{wire} is not a name a model provider allows"
        );
        assert_eq!(
            find_by_wire(&wire).map(|t| t.name),
            Some(tool.name.clone()),
            "{wire} does not lead back to its tool"
        );
    }
}

#[test]
fn every_tool_says_enough_to_be_chosen() {
    for tool in catalogue() {
        let words = tool.description.split_whitespace().count();
        assert!(
            words >= 8,
            "{}: a description of {words} words does not say what it does",
            tool.name
        );
        assert!(
            tool.description.len() <= 1024,
            "{}: a description this long costs every caller on every turn",
            tool.name
        );
        assert!(
            !tool.title.is_empty() && tool.title.len() <= 60,
            "{}",
            tool.name
        );
    }
}

#[test]
fn an_input_schema_is_closed_and_every_argument_is_described() {
    for tool in catalogue() {
        let schema = &tool.input_schema;
        assert_eq!(schema["type"], "object", "{}", tool.name);
        assert_eq!(
            schema["additionalProperties"], false,
            "{}: an argument the schema does not name has to be refused",
            tool.name
        );
        assert!(
            schema.get("$schema").is_none(),
            "{}: carries a dialect nobody reads",
            tool.name
        );
        let properties = schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{} has no properties", tool.name));
        for (name, property) in properties {
            let described = property.get("description").and_then(Value::as_str);
            assert!(
                described.is_some_and(|d| d.len() >= 8),
                "{}.{name} is not described",
                tool.name
            );
            assert!(
                name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                    && name.chars().all(|c| c.is_ascii_alphanumeric()),
                "{}.{name} is not camelCase",
                tool.name
            );
        }
        for required in schema["required"].as_array().into_iter().flatten() {
            let name = required.as_str().unwrap();
            assert!(
                properties.contains_key(name),
                "{} requires {name}, which it does not have",
                tool.name
            );
        }
    }
}

#[test]
fn every_reference_in_a_schema_resolves_inside_it() {
    fn refs(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(r)) = map.get("$ref") {
                    out.push(r.clone());
                }
                map.values().for_each(|v| refs(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
            _ => {}
        }
    }
    for tool in catalogue() {
        let mut found = Vec::new();
        refs(&tool.input_schema, &mut found);
        for reference in found {
            let pointer = reference
                .strip_prefix('#')
                .unwrap_or_else(|| panic!("{}: {reference} points outside the schema", tool.name));
            assert!(
                tool.input_schema.pointer(pointer).is_some(),
                "{}: {reference} resolves to nothing",
                tool.name
            );
        }
    }
}

#[test]
fn the_hints_agree_with_each_other_and_with_the_area() {
    for tool in catalogue() {
        let a = tool.annotations;
        if a.read_only {
            assert!(!a.destructive, "{}: reads and destroys", tool.name);
            assert!(
                a.idempotent,
                "{}: a question asked twice is the same question",
                tool.name
            );
        }
        if tool.area == Area::Query {
            assert!(
                a.read_only,
                "{}: everything under query only reads",
                tool.name
            );
            assert!(
                !a.open_world,
                "{}: a query reads the document, nothing else",
                tool.name
            );
        }
        if a.open_world {
            assert!(
                matches!(tool.area, Area::Media | Area::Export),
                "{}: only the bin and exports reach outside the document",
                tool.name
            );
        }
        assert!(
            !tool.surfaces.is_empty(),
            "{} is offered nowhere",
            tool.name
        );
    }
}

#[test]
fn only_a_tool_that_changes_something_takes_a_revision() {
    for tool in catalogue() {
        let takes = tool.input_schema["properties"]
            .get("expectedRevision")
            .is_some();
        assert_eq!(
            takes, !tool.annotations.read_only,
            "{}: expectedRevision is for the tools that write, and for all of them",
            tool.name
        );
    }
}

#[test]
fn undo_is_never_offered_to_another_process() {
    let outside = Policy {
        surface: Surface::External,
        also: Area::ALL.iter().map(|a| a.as_str().to_string()).collect(),
        except: Vec::new(),
    };
    for tool in studio_agent::surface(&outside) {
        assert_ne!(tool.area, Area::History, "{}", tool.name);
    }
}

#[test]
fn the_default_surface_stays_short_enough_to_read() {
    for surface in [Surface::InApp, Surface::External] {
        let offered = studio_agent::surface(&Policy::new(surface));
        assert!(
            offered.len() <= 22,
            "{} tools are offered by default; every one costs a caller on every turn",
            offered.len()
        );
    }
}

#[test]
fn a_descriptor_is_what_the_protocol_asks_for() {
    for tool in catalogue() {
        let d = mcp::descriptor(&tool);
        assert_eq!(d["name"], json!(tool.name));
        assert!(d["description"].is_string());
        assert_eq!(d["inputSchema"]["type"], "object");
        // And says what every answer has, for a client that checks answers.
        assert_eq!(d["outputSchema"]["type"], "object", "{}", tool.name);
        assert_eq!(
            d["outputSchema"]["required"],
            serde_json::json!(["revision"])
        );
        for hint in [
            "readOnlyHint",
            "destructiveHint",
            "idempotentHint",
            "openWorldHint",
        ] {
            assert!(
                d["annotations"][hint].is_boolean(),
                "{}: {hint} is left to a default that assumes the worst",
                tool.name
            );
        }
    }
}

/// The whole published surface, as one value that can be compared.
fn surface_snapshot() -> Value {
    let tools: Vec<Value> = catalogue()
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "title": tool.title,
                "description": tool.description,
                "annotations": tool.annotations,
                "surfaces": tool.surfaces,
                "default": tool.in_default_surface,
                "inputSchema": tool.input_schema,
            })
        })
        .collect();
    json!({ "version": CATALOGUE_VERSION, "tools": tools })
}

/// The catalogue is an interface other programs are written against, so it does not
/// change by accident. This compares it with a copy kept beside the tests.
///
/// When it fails because you meant to change a tool: bump `CATALOGUE_VERSION` in
/// `src/lib.rs`, then run the tests once with `STUDIO_UPDATE_SNAPSHOT=1` to write the
/// new copy, and commit both.
#[test]
fn the_published_surface_only_changes_on_purpose() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/catalogue.json");
    let now = surface_snapshot();
    if std::env::var_os("STUDIO_UPDATE_SNAPSHOT").is_some() {
        let text = serde_json::to_string_pretty(&now).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
        return;
    }
    let kept: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| {
            panic!(
                "no snapshot at {}; run once with STUDIO_UPDATE_SNAPSHOT=1",
                path.display()
            )
        });
    if kept == now {
        return;
    }
    let names = |v: &Value| -> BTreeSet<String> {
        v["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect()
    };
    let (was, is) = (names(&kept), names(&now));
    let added: Vec<_> = is.difference(&was).collect();
    let removed: Vec<_> = was.difference(&is).collect();
    let changed: Vec<String> = now["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| {
            let name = &t["name"];
            kept["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| &k["name"] == name && k != *t)
        })
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    let bumped = kept["version"] != now["version"];
    panic!(
        "the catalogue changed. added: {added:?} removed: {removed:?} changed: {changed:?}. \
         {} Then run with STUDIO_UPDATE_SNAPSHOT=1 and commit the snapshot.",
        if bumped {
            "CATALOGUE_VERSION was bumped."
        } else {
            "Bump CATALOGUE_VERSION in src/lib.rs first."
        }
    );
}

#[test]
fn every_object_a_caller_can_write_is_closed_however_deep_it_is() {
    // The top level being closed is not enough. `settings` on a render and `effect` on
    // a clip are objects too, and a misspelled field inside one of them was once
    // dropped without a word while the call went through meaning something else.
    fn open_objects(value: &Value, path: &str, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let is_object_with_fields = map.get("properties").is_some_and(Value::is_object);
                if is_object_with_fields && map.get("additionalProperties") != Some(&json!(false)) {
                    out.push(path.to_string());
                }
                for (key, child) in map {
                    open_objects(child, &format!("{path}/{key}"), out);
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    open_objects(child, &format!("{path}/{index}"), out);
                }
            }
            _ => {}
        }
    }
    for tool in catalogue() {
        let mut open = Vec::new();
        open_objects(&tool.input_schema, "", &mut open);
        assert!(
            open.is_empty(),
            "{}: these objects accept fields they do not name: {open:?}",
            tool.name
        );
    }
}

#[test]
fn a_description_is_written_for_a_caller_and_not_for_a_rust_programmer() {
    // Descriptions come from doc comments on Rust types, and it shows when one is not
    // reread as a caller would read it: a field "left `None`", an argument called by
    // its snake_case name when the schema spells it in camelCase.
    fn texts(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(text) = map.get("description").and_then(|d| d.as_str()) {
                    out.push(text.to_string());
                }
                map.values().for_each(|v| texts(v, out));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| texts(v, out)),
            _ => {}
        }
    }
    for tool in catalogue() {
        let mut said = vec![tool.description.clone()];
        texts(&tool.input_schema, &mut said);
        for text in said {
            assert!(
                !text.contains("`None`") && !text.contains("Some("),
                "{}: {text:?} speaks of Rust's Option",
                tool.name
            );
            for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '`')) {
                let named = word.trim_matches('`');
                let quoted = word.starts_with('`') && word.ends_with('`');
                let snake = named.contains('_')
                    && named.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                    && !named.starts_with('_')
                    && !named.ends_with('_');
                assert!(
                    !(quoted && snake),
                    "{}: {text:?} names `{named}` in snake_case, which no argument is spelled in",
                    tool.name
                );
            }
        }
    }
}

#[test]
fn a_tool_that_writes_a_file_says_it_reaches_outside_and_one_that_removes_says_so() {
    for tool in catalogue() {
        let writes_a_file = tool
            .input_schema
            .pointer("/properties/path")
            .or_else(|| tool.input_schema.pointer("/properties/folder"))
            .is_some();
        // media.set_proxy names a file that is already there; it writes none.
        if writes_a_file && tool.area != Area::Query && tool.name != "media.set_proxy" {
            assert!(
                tool.annotations.open_world && !tool.annotations.read_only,
                "{} takes somewhere to write and does not say it reaches outside the document",
                tool.name
            );
        }
        let removes = ["remove", "delete"].iter().any(|verb| {
            tool.name
                .split('.')
                .nth(1)
                .is_some_and(|v| v.starts_with(verb))
        });
        if removes {
            assert!(
                tool.annotations.destructive,
                "{} takes something away and is not marked as doing so",
                tool.name
            );
        }
    }
}

#[test]
fn a_tool_that_takes_addresses_can_be_told_which_sequence_they_are_in() {
    // V1#3 is a different clip in each sequence. A tool that reads one and cannot be
    // told which sequence it is in edits the first sequence's, whatever was meant.
    for tool in catalogue() {
        let properties = tool.input_schema["properties"].as_object().unwrap();
        let takes_an_address = properties.iter().any(|(_, schema)| {
            schema["description"]
                .as_str()
                .is_some_and(|d| d.contains("V1#3") || d.contains("such as V1"))
        });
        let names_a_sequence = ["sequence", "sequenceId"]
            .iter()
            .any(|name| properties.contains_key(*name));
        // A batch's steps each say their own.
        assert!(
            !takes_an_address || names_a_sequence || tool.name == "edit.batch",
            "{} takes an address and has no way to say which sequence it is in",
            tool.name
        );
    }
}

// --------------------------------------------------------------------------- budget

/// What a caller pays to be told the catalogue exists, before it has called anything.
///
/// This is the largest single thing the tools cost: every client reads the whole list
/// on every conversation, and on most it is in the context for every turn after that.
/// It is also the cost that grows by itself, a sentence at a time, as tools are
/// described more carefully.
///
/// So it has a ceiling, in bytes of JSON as the client is sent it. The numbers are
/// what it measured when the budget went in, rounded up to the next whole kilobyte:
/// not a target to grow into, a line that says "this got bigger, was that meant".
/// Raising one is a decision, not a fix; the usual cheaper answers are to say it once
/// in the server's instructions rather than in every tool, or to leave a tool out of
/// the default set.
const DEFAULT_LIST_BUDGET: usize = 54 * 1024;
const WHOLE_LIST_BUDGET: usize = 127 * 1024;

fn everything() -> Policy {
    Policy {
        surface: Surface::External,
        also: Area::ALL.iter().map(|a| a.as_str().to_string()).collect(),
        except: Vec::new(),
    }
}

fn session() -> Editor {
    Editor::opened(studio_core::testing::sample_edit())
}

fn ok(session: &mut Editor, name: &str, arguments: Value) -> Value {
    call(session, &NoHost, &everything(), name, arguments)
        .unwrap_or_else(|e| panic!("{name} was refused: {e:?}"))
        .result
}

fn measured(list: &Value) -> usize {
    serde_json::to_string(list).unwrap().len()
}

#[test]
fn the_tool_list_stays_within_its_budget() {
    let default = measured(&mcp::list(&Policy::new(Surface::External)));
    assert!(
        default <= DEFAULT_LIST_BUDGET,
        "the default tools now cost {default} bytes, over the {DEFAULT_LIST_BUDGET} budget. \
         Say it once in mcp::INSTRUCTIONS rather than in every tool, or leave a tool out \
         of the default set. Raising the budget is a decision, not a fix."
    );
    let everything = measured(&mcp::list(&everything()));
    assert!(
        everything <= WHOLE_LIST_BUDGET,
        "the whole catalogue now costs {everything} bytes, over the {WHOLE_LIST_BUDGET} budget."
    );
}

/// An ordinary answer, held to a size for the same reason.
///
/// A timeline of two dozen clips is what a caller reads before nearly every edit, and
/// what an edit says back is read after every one. Both are measured concise, which is
/// what a caller gets unless it asks for more.
#[test]
fn an_ordinary_answer_stays_small() {
    let mut session = session();
    let view = ok(&mut session, "query.timeline", json!({}));
    let read = serde_json::to_string(&view).unwrap().len();
    assert!(read <= 2 * 1024, "query.timeline now costs {read} bytes");

    let done = ok(
        &mut session,
        "timeline.move_clip",
        json!({ "clipId": "V1#1", "start": 200 }),
    );
    let edit = serde_json::to_string(&done).unwrap().len();
    assert!(edit <= 256, "an edit now says {edit} bytes back: {done}");
}
