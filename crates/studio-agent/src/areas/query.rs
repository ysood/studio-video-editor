//! Reading the document. Everything here is read only.

use super::Context;
use crate::error::ToolError;
use crate::queries;
use crate::schema;
use crate::tool::{Annotations, Area, Surface, Tool};
use serde_json::Value;

fn query(name: &str, title: &str, description: &str, input_schema: Value, default: bool) -> Tool {
    Tool {
        name: name.into(),
        area: Area::Query,
        title: title.into(),
        description: description.into(),
        input_schema,
        annotations: Annotations::READ,
        surfaces: vec![Surface::InApp, Surface::External],
        in_default_surface: default,
    }
}

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        query(
            "query.overview",
            "Project overview",
            "The project and its sequences, with each sequence's length and how many \
             tracks and clips it has, and no clips listed. The place to start: it names \
             the sequences every other tool can then be pointed at.",
            schema::nothing(),
            true,
        ),
        query(
            "query.timeline",
            "Read the timeline",
            "The tracks of one sequence and the clips on them. Each clip comes with its \
             address (such as V1#3, which is what the editing tools take), its name, and \
             where it starts and ends in frames and in timecode. Give from and to to read \
             a long timeline in pieces. At most 100 clips come back unless limit says \
             otherwise; when there are more the answer says where to read on from.",
            crate::schema_of::<queries::TimelineArgs>(),
            true,
        ),
        query(
            "query.at",
            "What is playing",
            "Every clip playing at one point, picture and sound, in the order they are \
             drawn: lowest track first, so the last one listed is in front. Disabled clips \
             and disabled tracks are left out, as they are in the render.",
            crate::schema_of::<queries::AtArgs>(),
            true,
        ),
        query(
            "query.media",
            "Read the bin",
            "What is in the bin, with each asset's id, length and format, whether its \
             file is still where it was, and how many clips read it. That last is what to \
             check before removing one. Narrow it by name, or to what is unused or offline.",
            crate::schema_of::<queries::MediaArgs>(),
            false,
        ),
        query(
            "query.scene",
            "Read a 3D scene",
            "One 3D scene in full: its nodes, each with a kind, transform, colour and \
             keyframes, and its script, and whether the script ran. Read it before changing \
             either, since scene.set_nodes and scene.set_script replace theirs whole.",
            crate::schema_of::<queries::SceneArgs>(),
            false,
        ),
        query(
            "query.clips",
            "Find clips",
            "The clips matching every condition given, and all of them when none is. One \
             search rather than one tool per question: which clips use this media, what is \
             on V2 between these timecodes, which are disabled.",
            crate::schema_of::<queries::FindArgs>(),
            false,
        ),
    ]
}

pub(crate) fn run(ctx: &mut Context<'_>, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    let session: &dyn crate::Session = ctx.session;
    match name {
        "query.overview" => queries::overview(session),
        "query.timeline" => queries::timeline(session, crate::parse(arguments, revision)?),
        "query.at" => queries::at(session, crate::parse(arguments, revision)?),
        "query.media" => queries::media(
            session,
            crate::parse(arguments, revision)?,
            &ctx.host.offline(),
        ),
        "query.scene" => queries::scene(session, ctx.host, crate::parse(arguments, revision)?),
        "query.clips" => queries::clips(session, crate::parse(arguments, revision)?),
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}
