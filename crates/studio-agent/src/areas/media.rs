//! The bin.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[Spec {
    variant: "RemoveMedia",
    name: "media.remove",
    area: Area::Media,
    title: "Remove media from the bin",
    annotations: Annotations::REMOVES,
    default: false,
    names: &[("mediaId", Names::Media)],
}];

use super::Context;
use crate::error::ToolError;
use crate::tool::{Surface, Tool};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// Files to bring in.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportArgs {
    /// Absolute paths to media files.
    pub paths: Vec<String>,
}

/// The tools here that are not commands, because they have to read a file first.
pub(crate) fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "media.import".into(),
        area: Area::Media,
        title: "Bring media into the bin".into(),
        description: "Read these files and add what is usable to the bin. A file that \
            cannot be read is reported and the rest are still added. A path already in \
            the bin is skipped rather than added twice, so running this again after a \
            failure is safe. The answer gives each new asset's id, which is what \
            timeline.insert_media takes."
            .into(),
        input_schema: crate::schema_of::<ImportArgs>(),
        // Idempotent by path, which is worth advertising: a caller retrying after a
        // partial failure does not end up with the bin twice over.
        annotations: Annotations::SETS.reaching_outside(),
        surfaces: vec![Surface::InApp, Surface::External],
        in_default_surface: true,
    }]
}

pub(crate) fn is_host_tool(name: &str) -> bool {
    name == "media.import"
}

pub(crate) fn run(ctx: &mut Context<'_>, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    match name {
        "media.import" => {
            let args: ImportArgs = crate::parse(arguments, revision)?;
            crate::import(ctx.session, ctx.host, &args.paths, None).and_then(crate::to_value)
        }
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}
