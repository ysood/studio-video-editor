//! Several edits as one step.
//!
//! Every other editing tool is one change to the document. Laying five clips end to
//! end is then six calls, each a round trip through whoever is deciding, each a chance
//! for the document to have moved, and each its own entry to undo. This is the one
//! tool that takes a run of them.
//!
//! All or nothing. The steps are applied to a copy, in order, each against the
//! document as the steps before it left it, and the copy replaces the document only if
//! every one of them worked. A step that is refused leaves the document exactly as it
//! was and says which step it was and why, so there is never a half-finished run to
//! reason about. The run is then one entry to undo.

use super::Context;
use crate::commands;
use crate::delta;
use crate::error::{ToolError, ToolErrorCode};
use crate::tool::{Annotations, Area, Surface, Tool};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use studio_core::history::Editor;
use studio_core::select;

/// The most steps one batch may carry. Enough for any edit somebody would describe in
/// a sentence; past this a run stops being one thought and should be several.
pub const MAX_STEPS: usize = 50;

/// How the run reads in the undo history.
const LABEL: &str = "Batch edit";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchArgs {
    /// The edits, in the order to make them. Each is read against the timeline as the
    /// ones before it left it, so V1#3 in the fourth step means the third clip on V1
    /// after the first three steps. Up to 50.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    /// The name of an editing tool, such as timeline.insert_media. Tools that read,
    /// export, undo or reach the filesystem cannot be batched.
    pub tool: String,
    /// That tool's own arguments, exactly as it would take them alone.
    #[serde(default)]
    pub arguments: Value,
}

pub(crate) fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "edit.batch".into(),
        area: Area::Edit,
        title: "Make several edits as one".into(),
        description: "Makes a run of edits together: all of them, or none. Each step \
            names an editing tool and gives its arguments, and is applied to the \
            timeline as the steps before it left it. If any step is refused nothing \
            changes, and the refusal says which step and why. The whole run is one \
            entry to undo. Use it whenever an edit takes more than one change, such as \
            laying several clips end to end or splitting and then deleting. A step may \
            be any tool that changes the project: the ones whose names begin clip., \
            timeline., track., sequence. or project., and media.remove and \
            media.set_proxy. Its arguments are that tool's own, as tools/list gives them."
            .into(),
        input_schema: crate::schema_of::<BatchArgs>(),
        // It can carry any edit, so it is whatever the most destructive of them is.
        annotations: Annotations::REMOVES.not_idempotent(),
        surfaces: vec![Surface::InApp, Surface::External],
        in_default_surface: true,
    }]
}

pub(crate) fn run(ctx: &mut Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    let args: BatchArgs = crate::parse(arguments, revision)?;
    if args.steps.is_empty() {
        return Err(ToolError::bad_arguments(
            "a batch needs at least one step",
            revision,
        ));
    }
    if args.steps.len() > MAX_STEPS {
        return Err(ToolError::bad_arguments(
            format!(
                "a batch takes at most {MAX_STEPS} steps, and this has {}",
                args.steps.len()
            ),
            revision,
        )
        .with_remedy("split it into several batches"));
    }

    let before = ctx.session.project().clone();
    let mut scratch = Editor::opened(before.clone());
    let mut done = Vec::with_capacity(args.steps.len());
    let mut created = Vec::new();
    for (index, step) in args.steps.into_iter().enumerate() {
        let outcome =
            one(ctx, &mut scratch, &step).map_err(|e| at_step(e, index, &step.tool, revision))?;
        created.extend(outcome.report.created_clips.iter().copied());
        let mut did = json!({ "tool": step.tool, "did": outcome.label });
        if !outcome.notes.is_empty() {
            did["notes"] = json!(outcome.notes);
        }
        done.push(did);
    }

    let after = scratch.project().clone();
    ctx.session
        .commit(after, LABEL)
        .map_err(|e| ToolError::from_edit(e, revision))?;

    // Named as they stand now, at the end of the run: an address given part way
    // through could have been renumbered by a later step.
    let project = ctx.session.project();
    let created: Vec<String> = created
        .into_iter()
        .filter_map(|id| {
            let sequence = project.sequence_of_clip(id)?;
            select::clip_address(sequence, id)
        })
        .collect();
    let delta = delta::delta(&before, project).capped();
    Ok(match ctx.detail {
        crate::Detail::Concise => json!({
            "did": LABEL,
            "steps": done,
            "created": created,
            "changed": delta.lines(),
        }),
        crate::Detail::Full => json!({
            "label": LABEL,
            "steps": done,
            "created": created,
            "delta": delta,
        }),
    })
}

/// One step, against the copy.
fn one(ctx: &Context<'_>, scratch: &mut Editor, step: &Step) -> Result<crate::Outcome, ToolError> {
    let revision = ctx.session.revision();
    let tool =
        crate::find(&step.tool).ok_or_else(|| ToolError::unknown_tool(&step.tool, revision))?;
    // Only the commands. They are the tools that are a pure change to the document,
    // which is what makes it possible to try them on a copy and throw the copy away.
    if commands::variant_of(&tool.name).is_none() {
        return Err(ToolError::new(
            ToolErrorCode::BadArguments,
            format!("{} cannot be part of a batch", tool.name),
            revision,
        )
        .with_remedy("a batch takes editing tools only; call this one on its own"));
    }
    // A batch is not a way round the switch: what is off alone is off in a run.
    if !ctx.policy.allows(&tool) {
        return Err(ToolError::not_available(&tool, ctx.policy, revision));
    }
    let arguments = crate::checked_arguments(&tool, step.arguments.clone(), revision)?;
    // Each tool's schema allows a revision, and inside a batch it would be dropped
    // without being checked: the steps run against a copy whose revisions mean nothing
    // outside it. Refused rather than ignored, with where it does go.
    if arguments.get(crate::EXPECTED_REVISION).is_some() {
        return Err(ToolError::bad_arguments(
            format!("a step cannot carry {}", crate::EXPECTED_REVISION),
            revision,
        )
        .with_remedy("put it on the batch itself, beside steps: it covers every step"));
    }
    crate::act(scratch, &tool.name, arguments, None)
}

/// A step's refusal, saying which step it was and that nothing happened.
fn at_step(inner: ToolError, index: usize, tool: &str, revision: u64) -> ToolError {
    let details = json!({
        "step": index + 1,
        "tool": tool,
        "error": serde_json::to_value(&inner).unwrap_or(Value::Null),
    });
    let fix = format!(
        "Nothing was changed: fix step {} and send the whole batch again",
        index + 1
    );
    let remedy = match &inner.remedy {
        Some(remedy) => format!("{remedy}. {fix}"),
        None => fix,
    };
    ToolError {
        code: inner.code,
        message: format!("step {} ({tool}) was refused: {}", index + 1, inner.message),
        remedy: Some(remedy),
        retryable: false,
        // The copy's revision means nothing to the caller; the document's does.
        revision,
        details,
    }
}
