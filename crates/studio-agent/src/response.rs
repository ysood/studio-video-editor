//! How much of an answer a caller wants.
//!
//! Every answer is paid for in the caller's context, and most of what an edit could
//! say about itself is not read. The convention is one word, the same word everywhere:
//! `detail`, which is `concise` unless a caller asks for `full`.
//!
//! Concise is the default because it is what a caller nearly always needs, and because
//! the cost of guessing wrong is one more call rather than a wrong edit. Full is where
//! the ids live, for the cases that need to chain: a caller that must hold onto a clip
//! across an edit that renames it, or one that wants the whole shape of what moved.
//!
//! The reading tools already took this argument. What is new is that the editing tools
//! take it too, so a caller learns one word rather than one per area.

use serde::Deserialize;
use serde_json::{json, Value};

/// How much to say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Detail {
    /// What it is called, how to name it and where it sits. Enough to decide what to
    /// do next, which is nearly always what an answer is read for.
    #[default]
    Concise,
    /// Everything, ids included.
    Full,
}

/// The name of the argument, so that nothing spells it twice.
pub const DETAIL: &str = "detail";

/// The argument as it is published on an editing tool.
///
/// Short on purpose. It is on every editing tool, so a sentence here is a sentence in
/// forty schemas; what it means is said once, in the server's instructions.
pub fn schema() -> Value {
    json!({
        "type": "string",
        "enum": ["concise", "full"],
        "description": "Answer detail. `full` adds ids.",
    })
}

/// Read it out of a call's arguments, leaving the rest for the tool.
pub fn take(arguments: &mut Value) -> Result<Detail, String> {
    let Some(value) = arguments
        .as_object_mut()
        .and_then(|object| object.remove(DETAIL))
    else {
        return Ok(Detail::default());
    };
    match value {
        Value::Null => Ok(Detail::default()),
        Value::String(word) if word == "concise" => Ok(Detail::Concise),
        Value::String(word) if word == "full" => Ok(Detail::Full),
        other => Err(format!("{DETAIL} is `concise` or `full`, not {other}")),
    }
}
