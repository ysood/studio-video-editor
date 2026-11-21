//! Undo and redo.
//!
//! Offered only inside the app. A pane in the window is driving the document its own
//! window is showing, with somebody watching, so it may step back. A caller in another
//! process is not: an undo there rewinds whatever that person was doing, and nothing
//! in the protocol says whose edit is being undone.

use super::Context;
use crate::delta;
use crate::error::{ToolError, ToolErrorCode};
use crate::schema;
use crate::tool::{Annotations, Area, Surface, Tool};
use serde_json::{json, Value};

fn step(name: &str, title: &str, description: &str) -> Tool {
    Tool {
        name: name.into(),
        area: Area::History,
        title: title.into(),
        description: description.into(),
        input_schema: schema::nothing(),
        // Not idempotent: each call is another step. Destructive, because a step back
        // followed by a new edit discards what was stepped over.
        annotations: Annotations::REMOVES.not_idempotent(),
        surfaces: vec![Surface::InApp],
        in_default_surface: false,
    }
}

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        step(
            "history.undo",
            "Undo",
            "Takes back the last change to the project, whoever made it, and says what \
             it was. A run of edits made with edit.batch goes back as one. Refused when \
             there is nothing to undo.",
        ),
        step(
            "history.redo",
            "Redo",
            "Puts back the change that was last undone, and says what it was. Refused \
             when nothing has been undone, or when an edit has been made since.",
        ),
    ]
}

pub(crate) fn run(ctx: &mut Context<'_>, name: &str) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    let before = ctx.session.project().clone();
    let state = ctx.session.history();
    let (label, moved) = match name {
        "history.undo" => (state.undo_label, ctx.session.undo()),
        "history.redo" => (state.redo_label, ctx.session.redo()),
        _ => return Err(ToolError::unknown_tool(name, revision)),
    };
    if !moved {
        let what = if name == "history.undo" {
            "undo"
        } else {
            "redo"
        };
        return Err(ToolError::new(
            ToolErrorCode::InvalidArgument,
            format!("there is nothing to {what}"),
            revision,
        ));
    }
    let after = ctx.session.history();
    let delta = delta::delta(&before, ctx.session.project()).capped();
    let mut out = match ctx.detail {
        crate::Detail::Concise => json!({ "did": label, "changed": delta.lines() }),
        crate::Detail::Full => json!({ "label": label, "delta": delta }),
    };
    out["canUndo"] = json!(after.can_undo);
    out["canRedo"] = json!(after.can_redo);
    Ok(out)
}
