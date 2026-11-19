//! Everything that writes a file for somebody else.
//!
//! The document decides what goes in the file and a host does the writing, so these
//! tools are the pure half: they resolve the sequence, check the destination, and build
//! a plan. Nothing here opens a file or starts a process.
//!
//! The destination is checked harder than a path from the window is, because this
//! caller may be a model in another process and a model writes paths the way it writes
//! everything else, plausibly. So a path has to be absolute, has to end in the
//! extension the format actually produces, and may not land on a file that is already
//! there unless the caller says in so many words that it should.

use super::Context;
use crate::error::{ToolError, ToolErrorCode};
use crate::host::JobStatus;
use crate::queries::{sequence_of, Selector};
use crate::tool::{Annotations, Area, Surface, Tool};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use studio_core::export::render::{self, RenderError, RenderSettings};
use studio_core::export::{fcp7, otio, package};
use studio_core::time::timecode;

/// Which timeline file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Interchange {
    /// OpenTimelineIO, the canonical handoff and what DaVinci Resolve reads.
    Otio,
    /// Final Cut Pro 7 XML, which is the form Premiere Pro reads.
    Fcp7Xml,
}

impl Interchange {
    fn extension(self) -> &'static str {
        match self {
            Interchange::Otio => "otio",
            Interchange::Fcp7Xml => "xml",
        }
    }
}

/// A render of one sequence to one file.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderArgs {
    /// The sequence to render, by id or by name.
    pub sequence: Selector,
    /// Where to write it: an absolute path ending in the extension the codec produces,
    /// .mp4 for h264 and .mov for proRes422Hq.
    pub path: String,
    /// The codec and how hard to compress.
    pub settings: RenderSettings,
    /// Replace a file already at the path. Left out, an existing file is a refusal.
    #[serde(default)]
    pub overwrite: bool,
}

/// One frame of a sequence as an image.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StillArgs {
    /// The sequence to take the frame from, by id or by name.
    pub sequence: Selector,
    /// Which frame: a frame number, a timecode, or `start`.
    pub at: Selector,
    /// Where to write it: an absolute path ending in .png or .jpg.
    pub path: String,
    /// Replace a file already at the path. Left out, an existing file is a refusal.
    #[serde(default)]
    pub overwrite: bool,
}

/// A timeline file for another editor.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InterchangeArgs {
    /// The sequence to hand off, by id or by name.
    pub sequence: Selector,
    /// `otio` for DaVinci Resolve and anything that reads OpenTimelineIO, `fcp7Xml`
    /// for Premiere Pro.
    pub format: Interchange,
    /// Where to write it: an absolute path ending in .otio or .xml to match.
    pub path: String,
    /// Replace a file already at the path. Left out, an existing file is a refusal.
    #[serde(default)]
    pub overwrite: bool,
}

/// A folder another editor can open on any machine.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageArgs {
    /// The sequence to hand off, by id or by name.
    pub sequence: Selector,
    /// An absolute path to the folder the package is made inside.
    pub folder: String,
}

fn export(
    name: &str,
    title: &str,
    description: &str,
    schema: Value,
    annotations: Annotations,
    default: bool,
) -> Tool {
    Tool {
        name: name.into(),
        area: Area::Export,
        title: title.into(),
        description: description.into(),
        input_schema: schema,
        annotations,
        surfaces: vec![Surface::InApp, Surface::External],
        in_default_surface: default,
    }
}

pub(crate) fn tools() -> Vec<Tool> {
    // Writing a file reaches outside the document, and with overwrite set it replaces
    // what was there, so these say both.
    let writes = Annotations::REMOVES.not_idempotent().reaching_outside();
    vec![
        export(
            "export.render",
            "Render a sequence to a video file",
            "Starts rendering one sequence to a video file and comes straight back; \
             export.status says how far along it is and how it ended. Disabled tracks and \
             clips are left out, exactly as they are in playback. Refused while another \
             export is running, when the sequence is empty, and when a file is already at \
             the path unless overwrite is set.",
            crate::schema_of::<RenderArgs>(),
            writes,
            true,
        ),
        export(
            "export.still",
            "Save one frame as an image",
            "Writes one frame of a sequence to a PNG or JPEG, exactly as the render \
             would draw it: every layer, transform, effect and fade. The way to look at \
             what an edit did to the picture. Done by the time it answers.",
            crate::schema_of::<StillArgs>(),
            writes,
            true,
        ),
        export(
            "export.interchange",
            "Write a timeline file for another editor",
            "Writes one sequence as a timeline another editor can open: OpenTimelineIO \
             for DaVinci Resolve, Final Cut Pro 7 XML for Premiere Pro. The file refers to \
             the media where it is on this machine; use export.package to take the media \
             along. Done by the time it answers.",
            crate::schema_of::<InterchangeArgs>(),
            writes,
            false,
        ),
        export(
            "export.package",
            "Make a conform package",
            "Starts copying one sequence into a self-contained folder another editor can \
             open on any machine: both timeline files, every media file the sequence \
             uses, and a manifest of where each came from. Comes straight back; \
             export.status says how far along it is.",
            crate::schema_of::<PackageArgs>(),
            writes,
            false,
        ),
        export(
            "export.status",
            "How the export is going",
            "Whether an export is running and how far along it is, or how the last one \
             ended: whether it worked, where the file is, and what went wrong if it did \
             not.",
            crate::schema::nothing(),
            // Reads something outside the document, but changes nothing.
            Annotations::READ.reaching_outside(),
            true,
        ),
        export(
            "export.cancel",
            "Stop the export",
            "Stops the export that is running and removes the partial file. Says so when \
             there was nothing running.",
            crate::schema::nothing(),
            Annotations::REMOVES.reaching_outside(),
            true,
        ),
    ]
}

/// A destination a caller wrote, checked before anything is asked of the host.
pub(crate) fn destination(
    ctx: &Context<'_>,
    written: &str,
    extension: Option<&str>,
    overwrite: bool,
) -> Result<PathBuf, ToolError> {
    let revision = ctx.session.revision();
    let refuse = |why: String, remedy: &str| {
        Err(ToolError::new(ToolErrorCode::InvalidArgument, why, revision).with_remedy(remedy))
    };
    let path = Path::new(written.trim());
    if !path.is_absolute() {
        return refuse(
            format!("{written} is not an absolute path"),
            "give the whole path from the root, such as /Users/name/Movies/cut.mp4",
        );
    }
    // A path that climbs back out of where it says it is going is almost always a
    // mistake, and never one worth following.
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return refuse(
            format!("{written} goes back up through a parent folder"),
            "write the path without .. in it",
        );
    }
    if let Err(why) = ctx.host.writable(path) {
        return refuse(
            format!("{written} is not somewhere this may write: {why}"),
            "choose a path inside a folder that is allowed",
        );
    }
    if let Some(expected) = extension {
        let found = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if !found.eq_ignore_ascii_case(expected) {
            return refuse(
                format!(
                    "this writes a .{expected} file, and {written} does not end in .{expected}"
                ),
                "end the path with the extension the format produces",
            );
        }
        if !overwrite && ctx.host.exists(path) {
            return refuse(
                format!("there is already a file at {written}"),
                "choose another name, or set overwrite to true to replace it",
            );
        }
    }
    Ok(path.to_path_buf())
}

pub(crate) fn idle(ctx: &Context<'_>) -> Result<(), ToolError> {
    if matches!(ctx.host.job(), JobStatus::Running { .. }) {
        return Err(
            ToolError::busy("another export is running", ctx.session.revision())
                .with_remedy("wait for it, watching export.status, or stop it with export.cancel"),
        );
    }
    Ok(())
}

pub(crate) fn run(ctx: &mut Context<'_>, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    match name {
        "export.render" => {
            let args: RenderArgs = crate::parse(arguments, revision)?;
            idle(ctx)?;
            let output = destination(
                ctx,
                &args.path,
                Some(args.settings.codec.extension()),
                args.overwrite,
            )?;
            if let Some(subtitles) = &args.settings.subtitles {
                // Found out now, while there is somebody to tell, rather than by the
                // render failing a moment after it was said to have started.
                if !ctx.host.exists(Path::new(&subtitles.path)) {
                    return Err(ToolError::new(
                        ToolErrorCode::NotFound,
                        format!("there is no subtitle file at {}", subtitles.path),
                        revision,
                    )
                    .with_remedy("give the absolute path of an .srt, .vtt or .ass file"));
                }
            }
            let session: &dyn crate::Session = ctx.session;
            let sequence = sequence_of(session, Some(&args.sequence))?;
            let plan = render::plan(session.project(), sequence, &args.settings, &output)
                .map_err(|e| render_refusal(e, revision))?;
            let frames = plan.duration_frames;
            let length = timecode(frames, sequence.format.frame_rate);
            ctx.host.start_render(plan, &output)?;
            Ok(json!({
                "started": true,
                "output": output.display().to_string(),
                "durationFrames": frames,
                "durationTimecode": length,
                "next": "export.status says how far along it is and how it ended",
            }))
        }
        "export.still" => {
            let args: StillArgs = crate::parse(arguments, revision)?;
            let lower = args.path.trim().to_ascii_lowercase();
            let extension = ["png", "jpg", "jpeg"]
                .into_iter()
                .find(|e| lower.ends_with(&format!(".{e}")))
                .ok_or_else(|| {
                    ToolError::new(
                        ToolErrorCode::InvalidArgument,
                        format!("a still is a PNG or a JPEG, and {} is neither", args.path),
                        revision,
                    )
                    .with_remedy("end the path in .png or .jpg")
                })?;
            let output = destination(ctx, &args.path, Some(extension), args.overwrite)?;
            let session: &dyn crate::Session = ctx.session;
            let sequence = sequence_of(session, Some(&args.sequence))?;
            let frame = studio_core::select::time(sequence, &args.at.as_text())
                .map_err(|e| ToolError::from_select(e, revision))?;
            let plan = render::still_plan(session.project(), sequence, frame, &output)
                .map_err(|e| render_refusal(e, revision))?;
            ctx.host.ffmpeg(&plan)?;
            Ok(json!({
                "written": output.display().to_string(),
                "frame": frame,
                "timecode": timecode(frame, sequence.format.frame_rate),
            }))
        }
        "export.interchange" => {
            let args: InterchangeArgs = crate::parse(arguments, revision)?;
            let output = destination(
                ctx,
                &args.path,
                Some(args.format.extension()),
                args.overwrite,
            )?;
            let session: &dyn crate::Session = ctx.session;
            let sequence = sequence_of(session, Some(&args.sequence))?;
            let text = match args.format {
                Interchange::Otio => otio::export(session.project(), sequence),
                Interchange::Fcp7Xml => fcp7::export(session.project(), sequence),
            };
            ctx.host.write_text(&output, &text)?;
            Ok(json!({
                "written": output.display().to_string(),
                "bytes": text.len(),
            }))
        }
        "export.package" => {
            let args: PackageArgs = crate::parse(arguments, revision)?;
            idle(ctx)?;
            let root = destination(ctx, &args.folder, None, false)?;
            let session: &dyn crate::Session = ctx.session;
            let sequence = sequence_of(session, Some(&args.sequence))?;
            let plan = package::plan(session.project(), sequence, &root);
            let (files, folder) = (plan.copies.len(), plan.root.display().to_string());
            ctx.host.start_package(session.project(), plan)?;
            Ok(json!({
                "started": true,
                "folder": folder,
                "mediaFiles": files,
                "next": "export.status says how far along it is and how it ended",
            }))
        }
        "export.status" => crate::to_value(ctx.host.job()),
        "export.cancel" => Ok(json!({ "cancelled": ctx.host.cancel_job() })),
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}

fn render_refusal(error: RenderError, revision: u64) -> ToolError {
    let remedy = match &error {
        RenderError::EmptyTimeline => {
            "put a clip on the timeline first; timeline.insert_media does that"
        }
        RenderError::RelativePath(_) => "every path has to be absolute",
        RenderError::InvalidSettings(_) => "the tool's input schema says what each setting accepts",
    };
    ToolError::new(ToolErrorCode::InvalidArgument, error.to_string(), revision).with_remedy(remedy)
}
