//! The catalogue in the shapes the Model Context Protocol asks for.
//!
//! Pure functions from the catalogue's own types to JSON, and one that answers a
//! JSON-RPC message. Nothing here opens a socket or reads a pipe: a server is whatever
//! reads lines from somewhere and passes them to [`handle`], which is why the whole
//! protocol surface can be tested without one.
//!
//! Three rules from the specification shape this file, and each is held by a test.
//!
//! A tool's result is an object under `structuredContent`, with the same JSON as text
//! beside it for a client that only reads text.
//!
//! A refusal is a result, not a protocol error. The specification keeps protocol
//! errors for a request that is malformed or names a tool that does not exist, and
//! says a refusal a model could act on goes back as a result marked `isError`, so that
//! the model sees it. Every refusal this catalogue issues is written to be acted on,
//! so every one goes back that way.
//!
//! Hints are said, not left to their defaults, because the defaults are pessimistic:
//! unsaid, a tool is taken to be destructive and to reach an open world.

use crate::error::ToolError;
use crate::host::Host;
use crate::session::Session;
use crate::tool::Tool;
use crate::{Policy, Reply};
use serde_json::{json, Value};

/// Protocol revisions this speaks, newest first. All of them describe tools the same
/// way as far as anything here goes, so the answer to a client is the one it asked for
/// when that is in this list and the newest otherwise.
///
/// 2025-03-26 is left out on purpose: it is the one revision that lets a client send
/// several messages as one array, which this answers a message at a time and so
/// would have dropped.
pub const PROTOCOL_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];

pub const SERVER_NAME: &str = "studio";

/// What a client is told about how to use the tools, once, when it connects.
pub const INSTRUCTIONS: &str = "Studio is a video editor. Start with query.overview, \
    which names the sequences. Read a timeline with query.timeline before changing it. \
    Name things the way they are written on screen: a track as V1, a clip as V1#3 (the \
    third clip on V1) or V1@00:00:12:00 (the clip under that timecode), a time as a \
    timecode, a frame number, start or end. Every answer carries a revision; pass it \
    back as expectedRevision when you change something so an edit is never applied to a \
    timeline you have not seen. Make several changes at once with edit.batch. Answers \
    are concise: an edit says what changed, a clip at a time, named the way you would \
    name it in the next call. Ask for `detail: \"full\"` when you need the ids as \
    well, which is rare.";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// One tool as `tools/list` describes it.
pub fn descriptor(tool: &Tool) -> Value {
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": tool.description,
        "inputSchema": tool.input_schema,
        // What every answer has, and all that is promised of every answer: an object
        // carrying where the project is. What else is in it is the tool's own, said
        // in its description. Stated so that a client which checks an answer against
        // a schema has one to check against, and it is one every answer meets, the
        // refusals included.
        //
        // Said in as few bytes as say it. This schema is identical on all sixty-three
        // tools, so a word added here is a word paid for sixty-three times, and what
        // `revision` is for is in the server's instructions already.
        "outputSchema": {
            "type": "object",
            "properties": { "revision": { "type": "integer" } },
            "required": ["revision"]
        },
        "annotations": {
            "title": tool.title,
            "readOnlyHint": tool.annotations.read_only,
            "destructiveHint": tool.annotations.destructive,
            "idempotentHint": tool.annotations.idempotent,
            "openWorldHint": tool.annotations.open_world,
        },
    })
}

/// The result of `tools/list` under this policy.
pub fn list(policy: &Policy) -> Value {
    let tools: Vec<Value> = crate::surface(policy).iter().map(descriptor).collect();
    json!({ "tools": tools })
}

/// Whether an answer is sent twice.
///
/// The specification says a tool returning `structuredContent` SHOULD also put the
/// serialized JSON in a text block, for a client that reads only text. That costs
/// every structure-reading client a second copy of every answer, and the copy is the
/// escaped one: measured on a 24-clip timeline, `query.timeline` went from 5,921 bytes
/// to 13,006 over the wire, because escaping inflates faster than the payload.
///
/// So it is a choice the person running the server makes, knowing their client, rather
/// than one made for them. Both by default, because that is what the specification
/// asks for and a client that reads only text is the one that would break.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Envelope {
    /// The structure, and the same JSON as text beside it.
    #[default]
    Both,
    /// The structure alone, for a client known to read it.
    StructuredOnly,
}

/// The result of `tools/call`, whichever way the call went.
pub fn result(outcome: Result<Reply, ToolError>) -> Value {
    enveloped_result(outcome, Envelope::default())
}

/// The result of `tools/call`, said once or twice.
pub fn enveloped_result(outcome: Result<Reply, ToolError>, envelope: Envelope) -> Value {
    match outcome {
        Ok(reply) => json!({
            "content": match envelope {
                Envelope::Both => json!([{ "type": "text", "text": reply.result.to_string() }]),
                Envelope::StructuredOnly => json!([]),
            },
            "structuredContent": reply.result,
            "isError": false,
        }),
        Err(error) => {
            let structured = serde_json::to_value(&error).unwrap_or(Value::Null);
            // The text leads with what went wrong and what to do, in words, because
            // that is the part a model reads first and the part it can act on.
            let mut text = error.message.clone();
            if let Some(remedy) = &error.remedy {
                text.push_str(". ");
                text.push_str(remedy);
            }
            json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": structured,
                "isError": true,
            })
        }
    }
}

fn response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// Mark a tool's answer as failed because the change it made could not be written to
/// disk, keeping what it said so the caller knows what was attempted.
pub fn unsaved(result: &mut Value, why: &str) {
    result["isError"] = json!(true);
    let note = format!(
        "the change was made but could not be saved, so it is not in the project file: {why}. \
         Free some space or fix the folder's permissions; the next change that saves will \
         write this one too"
    );
    if let Some(content) = result.get_mut("content").and_then(Value::as_array_mut) {
        content.insert(0, json!({ "type": "text", "text": note }));
    }
}

/// Answer for a line that was not JSON at all.
pub fn parse_failure() -> Value {
    failure(&Value::Null, PARSE_ERROR, "the message was not valid JSON")
}

/// What a server does when a client calls a tool.
///
/// [`answer`] knows the protocol and nothing else. Who owns the document, whether a
/// call is written to disk, and what else has to happen when one changes something are
/// the server's own business, and the two servers answer differently: the one with no
/// window owns an editor and saves the file itself, while the app runs the very call
/// its own pane runs, so the window follows along and the undo stack is shared.
///
/// It is the same narrow waist [`crate::call`] is, one step further out: a server
/// supplies these two things and gets the protocol for nothing.
pub trait Runner {
    /// Which tools are in play. Asked each time rather than held, because in the app
    /// it is a setting the person can change while a client is connected.
    fn policy(&self) -> Policy;

    /// Run one tool, by the name this catalogue knows it by.
    fn call(&mut self, name: &str, arguments: Value) -> Result<Reply, ToolError>;
}

/// A server that owns its document and does nothing else when a call changes it.
struct Direct<'a> {
    session: &'a mut dyn Session,
    host: &'a dyn Host,
    policy: &'a Policy,
}

impl Runner for Direct<'_> {
    fn policy(&self) -> Policy {
        self.policy.clone()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Result<Reply, ToolError> {
        crate::call(self.session, self.host, self.policy, name, arguments)
    }
}

/// Answer one JSON-RPC message. `None` for a notification, which gets no answer.
pub fn handle(
    session: &mut dyn Session,
    host: &dyn Host,
    policy: &Policy,
    message: &Value,
) -> Option<Value> {
    handle_with(session, host, policy, Envelope::default(), message)
}

/// As [`handle`], for a server told how its client reads an answer.
pub fn handle_with(
    session: &mut dyn Session,
    host: &dyn Host,
    policy: &Policy,
    envelope: Envelope,
    message: &Value,
) -> Option<Value> {
    let mut runner = Direct {
        session,
        host,
        policy,
    };
    answer(&mut runner, envelope, message)
}

/// Answer one JSON-RPC message, with a server that says how a call is run.
pub fn answer<R: Runner + ?Sized>(
    runner: &mut R,
    envelope: Envelope,
    message: &Value,
) -> Option<Value> {
    let method = message.get("method").and_then(Value::as_str);
    // A null id is no id: the specification does not allow one on a request.
    let id = message.get("id").filter(|id| !id.is_null());
    let (Some(method), true) = (method, message.get("jsonrpc") == Some(&json!("2.0"))) else {
        // An answer to something this never asked is not a request to refuse: a
        // server that replied to replies could be made to talk to itself.
        if message.get("result").is_some() || message.get("error").is_some() {
            return None;
        }
        // Answered even without an id, as JSON-RPC asks (with a null one): a batch, a
        // bare value or a message missing its version would otherwise be met with
        // silence, and a client waiting on it would wait for good.
        let id = id.cloned().unwrap_or(Value::Null);
        return Some(failure(
            &id,
            INVALID_REQUEST,
            "not a JSON-RPC 2.0 request; send one object per line",
        ));
    };
    // No id means a notification: act on it if it means something, and say nothing.
    let id = id?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            response(
                id,
                json!({
                    "protocolVersion": version,
                    // The list does not change while a server runs, so it does not
                    // claim to notify when it does.
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "title": "Studio",
                        "version": crate::CATALOGUE_VERSION,
                    },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => response(id, json!({})),
        "tools/list" => response(id, list(&runner.policy())),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(failure(id, INVALID_PARAMS, "tools/call needs a tool name"));
            };
            // The one refusal the specification wants as a protocol error: a name
            // that is no tool at all. Everything else is the tool's own answer.
            // Either spelling of a name is the same tool: the one this lists, and the
            // one with no dot in it that a client which cannot carry a dot will have
            // rewritten it to.
            let Some(name) = crate::find(name)
                .or_else(|| crate::find_by_wire(name))
                .map(|tool| tool.name)
            else {
                return Some(failure(id, INVALID_PARAMS, format!("unknown tool: {name}")));
            };
            let name = name.as_str();
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            response(id, enveloped_result(runner.call(name, arguments), envelope))
        }
        other => failure(id, METHOD_NOT_FOUND, format!("no method called {other}")),
    })
}
