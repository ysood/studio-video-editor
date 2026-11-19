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

fn looks(name: &str, title: &str, description: &str, schema: Value, default: bool) -> Tool {
    Tool {
        name: name.into(),
        area: Area::Media,
        title: title.into(),
        description: description.into(),
        input_schema: schema,
        // Reads a file, which is outside the document, and changes nothing.
        annotations: Annotations::READ.reaching_outside(),
        surfaces: vec![Surface::InApp, Surface::External],
        in_default_surface: default,
    }
}

/// The tools here that are not commands, because they have to read a file first.
pub(crate) fn tools() -> Vec<Tool> {
    vec![
        Tool {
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
        },
        looks(
            "media.find_silence",
            "Find the silences in a clip",
            "Listens to the sound under one clip and says where it is silent, in \
             timeline frames and timecodes, so each silence can be cut out by splitting \
             at its two ends. Listens to the media as recorded: the clip's own level and \
             fades are not counted.",
            crate::schema_of::<crate::analyse::SilenceArgs>(),
            true,
        ),
        looks(
            "media.find_cuts",
            "Find the cuts in a clip",
            "Looks through the picture under one clip and says where it cuts from one \
             shot to another, in timeline frames and timecodes. For breaking a clip that \
             is already an edit, such as a screen recording or an exported cut, back \
             into its shots.",
            crate::schema_of::<crate::analyse::CutsArgs>(),
            false,
        ),
        looks(
            "media.find_black",
            "Find the black in a clip",
            "Looks through the picture under one clip and says where it is black, in \
             timeline frames and timecodes: leader, slates that were faded out, a lens \
             cap left on.",
            crate::schema_of::<crate::analyse::BlackArgs>(),
            false,
        ),
        looks(
            "media.measure_loudness",
            "Measure how loud a clip is",
            "Measures the sound under one clip to the broadcast standard: integrated \
             loudness in LUFS, true peak, and loudness range. Measures the media as \
             recorded (integratedLufs) and with the clip's own level added \
             (playedLufs). Streaming \
             platforms ask for about -14 LUFS and broadcast for -23.",
            crate::schema_of::<crate::analyse::LoudnessArgs>(),
            false,
        ),
        Tool {
            // A file is written, and with overwrite set one is replaced.
            annotations: Annotations::REMOVES.not_idempotent().reaching_outside(),
            ..looks(
                "media.contact_sheet",
                "Save frames of a clip as one image",
                "Writes frames taken evenly through one clip to a single image, laid out \
                 as a grid in reading order: a contact sheet, or with frames set to 1 a \
                 thumbnail. The answer says where on the timeline each frame is. Shows \
                 the media as recorded, without the clip's effects; export.still shows \
                 a frame as the render draws it.",
                crate::schema_of::<crate::analyse::SheetArgs>(),
                false,
            )
        },
        Tool {
            annotations: Annotations::REMOVES.not_idempotent().reaching_outside(),
            ..looks(
                "media.copy_range",
                "Copy a clip's media to a new file without re-encoding",
                "Writes the stretch of media one clip shows to a new file by copying its \
                 streams as they are: no loss, and far quicker than a render. For \
                 pulling a selection out of a long recording. A copy can only begin at \
                 a keyframe, so the file may start a little before the clip does. The \
                 clip's speed, effects and fades are not in it; export.render is what \
                 applies those.",
                crate::schema_of::<crate::analyse::CopyArgs>(),
                false,
            )
        },
    ]
}

pub(crate) fn is_host_tool(name: &str) -> bool {
    tools().iter().any(|tool| tool.name == name)
}

pub(crate) fn run(ctx: &mut Context<'_>, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    match name {
        "media.import" => {
            let args: ImportArgs = crate::parse(arguments, revision)?;
            crate::import(ctx.session, ctx.host, &args.paths, None).and_then(crate::to_value)
        }
        "media.find_silence" => crate::analyse::silence(ctx, arguments),
        "media.find_cuts" => crate::analyse::cuts(ctx, arguments),
        "media.find_black" => crate::analyse::black(ctx, arguments),
        "media.measure_loudness" => crate::analyse::loudness(ctx, arguments),
        "media.contact_sheet" => crate::analyse::contact_sheet(ctx, arguments),
        "media.copy_range" => crate::analyse::copy_range(ctx, arguments),
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}
