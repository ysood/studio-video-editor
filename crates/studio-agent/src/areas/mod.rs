//! The catalogue, filed by what each tool is about.
//!
//! One module per [`Area`]. A tool lives with the others of its kind, its name begins
//! with its area, and a whole area can be read, offered or switched off in one place.
//! A test holds all three to be the same thing, so the filing cannot drift from the
//! naming.
//!
//! Adding a tool means adding it to its area's module and nowhere else: [`tools`] and
//! [`run`] both go through the table below, and the contract tests read whatever comes
//! out.

use crate::commands::{self, Spec};
use crate::error::ToolError;
use crate::host::Host;
use crate::session::Session;
use crate::tool::{Area, Tool};
use crate::Policy;
use serde_json::Value;

pub mod clip;
pub mod edit;
pub mod export;
pub mod history;
pub mod media;
pub mod project;
pub mod query;
pub mod scene;
pub mod sequence;
pub mod timeline;
pub mod track;

/// The command tables, one per area that has commands.
pub(crate) const COMMAND_SPECS: &[&[Spec]] = &[
    project::SPECS,
    sequence::SPECS,
    track::SPECS,
    timeline::SPECS,
    clip::SPECS,
    media::SPECS,
    scene::SPECS,
];

/// Everything a tool may need to do its work.
pub struct Context<'a> {
    pub session: &'a mut dyn Session,
    pub host: &'a dyn Host,
    /// Carried so that a tool which runs other tools, the batch, cannot be used to
    /// reach one that is switched off.
    pub policy: &'a Policy,
    /// How much the caller asked the answer to say.
    pub detail: crate::Detail,
}

/// Every tool there is.
pub(crate) fn tools() -> Vec<Tool> {
    let mut out = commands::tools();
    out.extend(query::tools());
    out.extend(media::tools());
    out.extend(edit::tools());
    out.extend(history::tools());
    out.extend(export::tools());
    out
}

/// Run one tool. The arguments have already been checked against the tool's schema for
/// unknown names, and the revision has already been checked.
pub(crate) fn run(
    ctx: &mut Context<'_>,
    tool: &Tool,
    arguments: Value,
) -> Result<Value, ToolError> {
    match tool.area {
        Area::Query => query::run(ctx, &tool.name, arguments),
        Area::History => history::run(ctx, &tool.name),
        Area::Export => export::run(ctx, &tool.name, arguments),
        Area::Edit => edit::run(ctx, arguments),
        Area::Media if media::is_host_tool(&tool.name) => media::run(ctx, &tool.name, arguments),
        // Everything else is a command: resolve what was named, apply, report.
        _ => {
            let outcome = crate::act(ctx.session, &tool.name, arguments, None)?;
            let mut answer = match ctx.detail {
                crate::Detail::Concise => outcome.concise(),
                crate::Detail::Full => crate::to_value(outcome)?,
            };
            // Only a window can run a script, so the edit cannot say whether it works.
            if tool.name == "scene.set_script" {
                answer["next"] = "query.scene says whether it ran".into();
            }
            Ok(answer)
        }
    }
}
