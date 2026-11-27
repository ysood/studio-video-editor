//! Studio's document capability, as a catalogue of tools, independent of how they are
//! carried.
//!
//! The commands that change the document already exist and are already the only way it
//! changes, so this crate adds no capability. What it adds is a list: the names, the
//! argument shapes, what each one refuses, and whether it may be offered to a caller in
//! another process. Everything here is plain data and pure functions, so the same
//! catalogue serves a pane inside the app, a server in front of it, and a process with
//! no window at all.
//!
//! Four ideas carry the design.
//!
//! The catalogue is derived, not written. Tool names, argument schemas and descriptions
//! come from the command enum itself, so a command added later arrives with a tool
//! already attached rather than needing one remembered.
//!
//! Everything is in the catalogue; only what is switched on is offered, and only what is
//! offered can be called. A long list of tools is the usual way a caller gets worse
//! rather than better, because every entry costs it attention on every turn.
//! [`catalogue`] holds all of them and a [`Policy`] decides which are in play.
//!
//! A refusal is an answer. The document turning an edit down is how a caller learns what
//! it may do, so errors carry what to do instead and whether trying again could help.
//!
//! There is one way in. [`call`] is the only function a carrier needs: it checks the
//! policy, the arguments and the revision, runs the tool, and hands back an object that
//! says where the document now is. A pane, a model's function call and a protocol
//! server all go through it, so none of them can skip a check the others make.

pub mod analyse;
pub mod areas;
pub mod commands;
pub mod delta;
pub mod error;
pub mod host;
pub mod mcp;
pub mod notes;
pub mod queries;
pub mod response;
pub mod schema;
pub mod serve;
pub mod session;
pub mod tool;

use schemars::schema_for;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use ts_rs::TS;

pub use delta::{delta, Delta};
pub use error::{ToolError, ToolErrorCode};
pub use host::{Host, JobStatus, NoHost};
pub use response::Detail;
pub use session::Session;
pub use tool::{Annotations, Area, Surface, Tool};

/// The shape of the catalogue, as a version a caller can pin.
///
/// Changed whenever a tool is added, removed or renamed, or an argument or a result
/// changes shape. `tests/contract.rs` holds a snapshot of the whole surface and fails
/// when it moves without this moving with it, so the surface cannot change by accident.
pub const CATALOGUE_VERSION: &str = "5.4.0";

/// The argument every tool that changes something accepts, on top of its own.
pub const EXPECTED_REVISION: &str = "expectedRevision";

/// The largest answer a tool may give, in bytes of JSON.
///
/// At most about twenty five thousand tokens, which is where an answer stops being
/// something a model reads and becomes something that crowds out everything else it
/// was holding. Counted in bytes because that is what can be counted here, at three
/// bytes to a token and not the four that prose averages: an answer is JSON full of
/// ids and numbers, which a tokenizer cuts far finer than words. The reading tools
/// stay far below it by default; this is the backstop for when a caller asks for
/// everything at once.
pub const MAX_RESULT_BYTES: usize = 72 * 1024;

/// Which tools are in play for a caller.
///
/// The default is deliberately short. Everything not in it is still in the catalogue
/// and can be switched on, by name or a whole area at a time, which is what a settings
/// page drives. A tool that is not in play is not offered and cannot be called.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Policy {
    pub surface: Surface,
    /// Names switched on beyond the default set. An area's name on its own means all
    /// of it.
    pub also: Vec<String>,
    /// Names switched off, which wins over everything else.
    pub except: Vec<String>,
}

impl Policy {
    /// Every tool this surface can offer, switched on. What a caller that holds the
    /// project itself is given: there is no settings page in front of it, and a tool
    /// it cannot see is a capability it has to be told about in prose instead.
    pub fn everything(surface: Surface) -> Self {
        Self {
            surface,
            also: Area::ALL.iter().map(|a| a.as_str().to_string()).collect(),
            except: Vec::new(),
        }
    }

    pub fn new(surface: Surface) -> Self {
        Self {
            surface,
            also: Vec::new(),
            except: Vec::new(),
        }
    }

    /// Whether this tool is in play. The one question both the list and the call ask.
    pub fn allows(&self, tool: &Tool) -> bool {
        tool.available_on(self.surface) && self.switched_on(tool)
    }

    /// Whether the switches say this tool is on, leaving aside where it may be offered.
    fn switched_on(&self, tool: &Tool) -> bool {
        let named_in = |list: &[String]| {
            list.iter()
                .any(|n| n == &tool.name || n == tool.area.as_str())
        };
        if named_in(&self.except) {
            return false;
        }
        tool.in_default_surface || named_in(&self.also)
    }

    /// Switch one tool, or one whole area, on or off.
    ///
    /// An area is switched by switching each tool in it, so what is stored is always a
    /// list of tools and never a rule about a kind of tool. That keeps the two levels
    /// from disagreeing: after an area is switched off, one tool in it can be switched
    /// back on and is simply on, with no rule left over to overrule it.
    ///
    /// The lists stay as short as they can be. A tool's own entry is dropped first and
    /// one is added back only if its default is not what was asked for, so a setting
    /// that is back at its default leaves no trace of having been changed.
    pub fn set(&mut self, name: &str, enabled: bool) {
        let in_area: Vec<Tool> = catalogue()
            .into_iter()
            .filter(|tool| tool.area.as_str() == name)
            .collect();
        if !in_area.is_empty() {
            // An entry for the area itself, from a policy built by hand, would outlive
            // this and keep overruling the tools.
            self.also.retain(|n| n != name);
            self.except.retain(|n| n != name);
            for tool in in_area {
                self.set_tool(&tool, enabled);
            }
            return;
        }
        match find(name) {
            Some(tool) => self.set_tool(&tool, enabled),
            // A name the catalogue does not know is kept as asked, so a setting made
            // for a tool that a later version adds is not lost on the way.
            None => {
                self.also.retain(|n| n != name);
                self.except.retain(|n| n != name);
                if enabled {
                    self.also.push(name.to_string());
                } else {
                    self.except.push(name.to_string());
                }
            }
        }
    }

    fn set_tool(&mut self, tool: &Tool, enabled: bool) {
        self.also.retain(|n| n != &tool.name);
        self.except.retain(|n| n != &tool.name);
        if self.switched_on(tool) == enabled {
            return;
        }
        if enabled {
            self.also.push(tool.name.clone());
        } else {
            self.except.push(tool.name.clone());
        }
    }
}

/// Every tool there is, in name order.
pub fn catalogue() -> Vec<Tool> {
    let mut tools: Vec<Tool> = areas::tools().into_iter().map(sealed).collect();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

/// The tools a caller is offered under this policy.
pub fn surface(policy: &Policy) -> Vec<Tool> {
    catalogue()
        .into_iter()
        .filter(|tool| policy.allows(tool))
        .collect()
}

/// A tool by name, whether or not it is offered. Dispatch looks here and the policy is
/// checked separately, so "that tool is not offered to you" and "there is no such tool"
/// stay different answers.
pub fn find(name: &str) -> Option<Tool> {
    catalogue().into_iter().find(|t| t.name == name)
}

/// A tool by the name a model provider knows it by. See [`Tool::wire_name`].
pub fn find_by_wire(wire: &str) -> Option<Tool> {
    catalogue().into_iter().find(|t| t.wire_name() == wire)
}

pub(crate) fn schema_of<T: schemars::JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or_else(|_| schema::nothing())
}

/// A tool as it is published: its schema closed, and the revision argument added where
/// the tool changes something.
///
/// Done in one place and to every tool, rather than remembered tool by tool, so that
/// the two properties a caller leans on hold across the whole catalogue: an argument
/// that is not in the schema is refused rather than quietly dropped, and anything that
/// writes can be told which state it was aimed at.
fn sealed(mut tool: Tool) -> Tool {
    let mut input = match std::mem::take(&mut tool.input_schema) {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    // Generated by the schema library and of no use to a reader: the name of a Rust
    // type, and a dialect every consumer already assumes.
    input.remove("$schema");
    input.remove("title");
    input.insert("type".into(), json!("object"));
    if !input.contains_key("properties") {
        input.insert("properties".into(), json!({}));
    }
    if !tool.annotations.read_only {
        if let Some(properties) = input.get_mut("properties").and_then(Value::as_object_mut) {
            // Said at length once, in the server's instructions, rather than in every
            // tool: a sentence repeated across a catalogue is paid for every time the
            // catalogue is read, and this one was the longest in it.
            properties.insert(
                EXPECTED_REVISION.into(),
                json!({
                    "type": "integer",
                    "minimum": 0,
                    "description": "The revision you last read. The edit is refused if \
                        the project has moved since.",
                }),
            );
            properties.insert(response::DETAIL.into(), response::schema());
        }
    }
    input.insert("additionalProperties".into(), json!(false));
    let mut input = Value::Object(input);
    schema::prune_defs(&mut input);
    tool.input_schema = input;
    tool
}

/// What a call did.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// Always an object, and always carrying `revision`: where the document is now.
    pub result: Value,
    /// Whether the document is different from before the call.
    pub changed: bool,
}

/// Call a tool. The one way in.
///
/// In order: the tool has to exist, it has to be in play under the policy, its
/// arguments have to be an object naming only what its schema names, and if it changes
/// something and the caller said which revision it was looking at, that has to be the
/// revision the document is at. Only then does anything run.
pub fn call(
    session: &mut dyn Session,
    host: &dyn Host,
    policy: &Policy,
    name: &str,
    arguments: Value,
) -> Result<Reply, ToolError> {
    let revision = session.revision();
    let tool = find(name).ok_or_else(|| ToolError::unknown_tool(name, revision))?;
    if !policy.allows(&tool) {
        return Err(ToolError::not_available(&tool, policy, revision));
    }
    let mut arguments = checked_arguments(&tool, arguments, revision)?;

    if !tool.annotations.read_only {
        let expected = arguments
            .as_object_mut()
            .and_then(|object| object.remove(EXPECTED_REVISION));
        match expected {
            None | Some(Value::Null) => {}
            Some(value) => {
                let expected = value.as_u64().ok_or_else(|| {
                    ToolError::bad_arguments(
                        format!("{EXPECTED_REVISION} must be a whole number, not {value}"),
                        revision,
                    )
                })?;
                if expected != revision {
                    return Err(ToolError::stale(expected, revision));
                }
            }
        }
    }

    // Only an editing tool's `detail` is the envelope's to read. A reading tool
    // declares the same argument in its own schema and shapes its own answer with it,
    // so taking it out here would leave the query asking for a detail nobody sent.
    let detail = if tool.annotations.read_only {
        Detail::default()
    } else {
        response::take(&mut arguments).map_err(|why| ToolError::bad_arguments(why, revision))?
    };
    let mut ctx = areas::Context {
        session,
        host,
        policy,
        detail,
    };
    let result = areas::run(&mut ctx, &tool, arguments).map_err(|mut error| {
        // A host does not know the document's revision and reports none. Said here,
        // so that every refusal carries where the document is, as promised, and a
        // caller never reads a host's nought as the project having gone back to it.
        if error.revision == 0 {
            error.revision = ctx.session.revision();
        }
        error
    })?;
    let after = ctx.session.revision();
    let changed = after != revision;
    let result = match enveloped(result, after) {
        Ok(result) => result,
        // Too large to send, and the edit has already happened. Refusing now would tell
        // the caller that nothing was done when something was, and it would do it
        // again. So the edit is reported as done, without the detail there was no room
        // for, and with where to read what it did.
        Err(_) if changed => json!({
            "revision": after,
            "done": true,
            "truncated": {
                "hint": "the edit was made, but what it changed is too much to list here; \
                         query.timeline shows the result",
            },
        }),
        Err(error) => return Err(error),
    };
    Ok(Reply { result, changed })
}

/// The arguments as an object, with nothing in it the tool's schema does not name.
///
/// A name the schema does not have is refused rather than ignored. Ignoring it is the
/// quiet kind of wrong: a caller that wrote `clip_id` for `clipId` would otherwise be
/// told the argument was missing, or worse, have an optional one dropped and the call
/// go through meaning something else.
pub(crate) fn checked_arguments(
    tool: &Tool,
    arguments: Value,
    revision: u64,
) -> Result<Value, ToolError> {
    let object = match arguments {
        // An absent argument object means "no arguments", which is what a tool taking
        // none is always called with.
        Value::Null => Map::new(),
        Value::Object(map) => map,
        other => {
            return Err(ToolError::bad_arguments(
                format!("arguments must be an object, not {other}"),
                revision,
            ))
        }
    };
    let known: Vec<&str> = tool
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.keys().map(String::as_str).collect())
        .unwrap_or_default();
    for key in object.keys() {
        if known.contains(&key.as_str()) {
            continue;
        }
        let folded = |s: &str| s.replace(['_', '-'], "").to_lowercase();
        let meant = known.iter().find(|k| folded(k) == folded(key));
        let error = ToolError::bad_arguments(
            format!("{} has no argument called {key}", tool.name),
            revision,
        );
        return Err(match meant {
            Some(meant) => error.with_remedy(format!("it is spelled {meant}")),
            None if known.is_empty() => error.with_remedy("this tool takes no arguments"),
            None => error.with_remedy(format!("its arguments are: {}", known.join(", "))),
        });
    }
    Ok(Value::Object(object))
}

/// The answer as every caller gets it: an object, saying where the document is, and
/// not so large that reading it costs more than it tells.
fn enveloped(result: Value, revision: u64) -> Result<Value, ToolError> {
    let mut object = match result {
        Value::Object(object) => object,
        // Unreachable for the tools in the catalogue, which a contract test checks.
        // Wrapped rather than panicked on, so a tool added carelessly still answers.
        other => {
            let mut object = Map::new();
            object.insert("result".into(), other);
            object
        }
    };
    object.insert("revision".into(), json!(revision));
    let result = Value::Object(object);
    let size = serde_json::to_string(&result).map_or(0, |text| text.len());
    if size > MAX_RESULT_BYTES {
        return Err(ToolError::new(
            ToolErrorCode::TooLarge,
            format!(
                "the answer was {size} bytes, more than the {MAX_RESULT_BYTES} a call may return"
            ),
            revision,
        )
        .with_remedy(
            "ask for less: a smaller limit, a from and to around the part you need, or \
             detail left at concise",
        ));
    }
    Ok(result)
}

pub(crate) fn to_value<T: Serialize>(value: T) -> Result<Value, ToolError> {
    serde_json::to_value(value).map_err(|e| ToolError::new(ToolErrorCode::Host, e.to_string(), 0))
}

/// Run a read-only tool against a document nobody is changing.
///
/// For a caller that holds only a shared reference. Everything else goes through
/// [`call`], which this agrees with: the same arguments give the same answer, less the
/// revision that `call` adds.
pub fn ask(session: &dyn Session, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let revision = session.revision();
    let tool = find(name).ok_or_else(|| ToolError::unknown_tool(name, revision))?;
    let arguments = checked_arguments(&tool, arguments, revision)?;
    match name {
        "query.overview" => queries::overview(session),
        "query.timeline" => queries::timeline(session, parse(arguments, revision)?),
        "query.at" => queries::at(session, parse(arguments, revision)?),
        "query.media" => queries::media(session, parse(arguments, revision)?, &[]),
        "query.clips" => queries::clips(session, parse(arguments, revision)?),
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}

/// Arguments into the shape a tool wants, with a refusal the caller can read rather
/// than serde's own wording alone.
pub(crate) fn parse<T: serde::de::DeserializeOwned>(
    value: Value,
    revision: u64,
) -> Result<T, ToolError> {
    serde_json::from_value(value).map_err(|e| {
        let message = e.to_string();
        let error = ToolError::bad_arguments(message.clone(), revision);
        if let Some(remedy) = remedy_for(&message) {
            return error.with_remedy(remedy);
        }
        error
    })
}

/// What to do about an argument that would not parse, for the two ways it usually goes
/// wrong.
pub(crate) fn remedy_for(message: &str) -> Option<&'static str> {
    if message.contains("missing field") {
        return Some("the tool's input schema lists what is required");
    }
    // The document keeps no fractions: every amount is a whole count of thousandths.
    // A caller that writes 1.5 has the right idea in the wrong unit, and serde's own
    // words for it, "invalid type: floating point", do not say which unit is right.
    if message.contains("floating point") {
        return Some(
            "amounts are whole thousandths, never fractions: 1.5 is written 1500, \
             half is 500, and -6.5 dB is -6500",
        );
    }
    if message.contains("unknown field") || message.contains("unknown variant") {
        return Some("the tool's input schema lists the names it accepts, and they are camelCase");
    }
    None
}

/// Bring media into the bin.
///
/// The one command that cannot be a tool as it stands: `ImportMedia` takes assets
/// already inspected, down to their size and modification time, and a caller cannot
/// know those. So the host reads the files and this applies the ordinary command with
/// what it found, which keeps adding to the bin on the same validated, undoable path as
/// every other edit.
pub fn import(
    session: &mut dyn Session,
    host: &dyn Host,
    paths: &[String],
    expected_revision: Option<u64>,
) -> Result<Import, ToolError> {
    let revision = session.revision();
    if let Some(expected) = expected_revision {
        if expected != revision {
            return Err(ToolError::stale(expected, revision));
        }
    }
    if paths.is_empty() {
        return Err(ToolError::bad_arguments("no paths given", revision));
    }
    let (assets, failed) = host.probe(paths)?;
    let failed: Vec<ImportFailed> = failed
        .into_iter()
        .map(|f| ImportFailed {
            path: f.path,
            reason: f.reason,
        })
        .collect();
    if assets.is_empty() {
        return Ok(Import {
            outcome: None,
            imported: Vec::new(),
            failed,
        });
    }
    let before = session.project().clone();
    let command = studio_core::edit::EditCommand::ImportMedia { assets };
    let report = session
        .apply(&command)
        .map_err(|e| ToolError::from_edit(e, revision))?;
    let project = session.project();
    let imported = report
        .created_media
        .iter()
        .filter_map(|id| project.media(*id))
        .map(|m| Imported {
            media_id: m.id.to_string(),
            name: m.name.clone(),
        })
        .collect();
    Ok(Import {
        outcome: Some(Outcome {
            label: command.label().to_string(),
            revision: session.revision(),
            delta: delta::delta(&before, project).capped(),
            notes: Vec::new(),
            report,
        }),
        imported,
        failed,
    })
}

/// What an import did, and what it could not read.
///
/// A file that could not be read is not an error for the whole call: importing six
/// files of which one is a text document should add five and say so.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    /// Absent when nothing could be read, so nothing was applied.
    pub outcome: Option<Outcome>,
    /// What is now in the bin for each file that could be read, by the id the
    /// timeline tools take. A file that was already there is listed too.
    pub imported: Vec<Imported>,
    pub failed: Vec<ImportFailed>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub media_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportFailed {
    pub path: String,
    pub reason: String,
}

/// Do something that changes the document.
///
/// `expected_revision` is how a caller says what it was looking at. The document
/// refuses rather than applying an edit aimed at a state it has moved on from, which is
/// the difference between a caller that is wrong and a document that is.
pub fn act(
    session: &mut dyn Session,
    name: &str,
    arguments: Value,
    expected_revision: Option<u64>,
) -> Result<Outcome, ToolError> {
    let revision = session.revision();
    if let Some(expected) = expected_revision {
        if expected != revision {
            return Err(ToolError::stale(expected, revision));
        }
    }
    let command = commands::to_command(session, name, arguments)?;
    let label = command.label();
    // Kept so the edit can be compared against it afterwards. A command reports what it
    // created; only the two states together say what it removed and changed.
    let before = session.project().clone();
    let report = session
        .apply(&command)
        .map_err(|e| ToolError::from_edit(e, revision))?;
    Ok(Outcome {
        label: label.to_string(),
        revision: session.revision(),
        delta: delta::delta(&before, session.project()).capped(),
        notes: notes::notes(&before, session.project(), &command),
        report,
    })
}

/// What an edit did.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// How the edit reads in the undo history.
    pub label: String,
    /// Where the document is now, to be handed back on the next call.
    pub revision: u64,
    /// What the edit did, including what it did that nobody asked for.
    pub delta: Delta,
    /// Where what happened is not quite what was asked: a value brought inside its
    /// range, a clip that had no room to grow. Absent when the edit landed as written.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// What the command itself reports having created.
    ///
    /// Left out when it created nothing, which is most edits. What it adds over the
    /// delta is the id of a new sequence or asset, which the delta only counts; new
    /// clips and tracks are in both, and the delta names them in a way a caller can
    /// use in the next call.
    #[serde(skip_serializing_if = "created_nothing")]
    pub report: studio_core::edit::EditReport,
}

impl Outcome {
    /// The edit as much as a caller nearly always needs: where the document is, what
    /// the edit is called, and a line for each thing that changed.
    ///
    /// What `full` adds is the ids and the shape: the same facts, addressed the way a
    /// program would rather than the way the next call will.
    pub fn concise(&self) -> Value {
        let mut out = json!({
            "revision": self.revision,
            "did": self.label,
            "changed": self.delta.lines(),
        });
        if !self.notes.is_empty() {
            out["notes"] = json!(self.notes);
        }
        // The one thing the lines cannot say, because it is an id and nothing else
        // names it: what a new sequence or asset is called from now on.
        if let Some(sequence) = self.report.created_sequence {
            out["createdSequence"] = json!(sequence);
        }
        if !self.report.created_media.is_empty() {
            out["createdMedia"] = json!(self.report.created_media);
        }
        out
    }
}

fn created_nothing(report: &studio_core::edit::EditReport) -> bool {
    report == &studio_core::edit::EditReport::default()
}

/// Every command the document has, and the schema for its arguments.
///
/// The raw material the edit tools are built from, kept public so the test that every
/// command reaches a tool can read it.
pub fn command_schemas() -> BTreeMap<String, Value> {
    schema::per_variant(&schema_of::<studio_core::edit::EditCommand>())
}
