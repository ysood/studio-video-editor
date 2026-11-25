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
use studio_core::ids::SequenceId;
use studio_core::model::Project;
use studio_core::scene::bake;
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

/// A sequence copied out without encoding.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyArgs {
    /// The sequence to copy out, by id or by name.
    pub sequence: Selector,
    /// Where to write it: an absolute path with the same extension as the footage.
    pub path: String,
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
            "export.copy",
            "Export a cut without re-encoding it",
            "Starts exporting one sequence by joining the stretches of footage it uses \
             as they are: no loss of quality, and many times quicker than \
             export.render. Only a plain cut qualifies: one track of picture with no \
             gaps, every clip untouched (no speed, ramp, fade, level, effect, transform, blend \
             or keyframes), footage all of one kind at the sequence's size and frame \
             rate. Anything else is refused with what stands in the way. An edit that \
             falls between keyframes has only the frames from there to the nearest \
             keyframe encoded, for H.264 footage; for other codecs it is refused with \
             the frames that would do. The answer says how many frames were encoded \
             and how many copied. Comes straight back; export.status says how it ended.",
            crate::schema_of::<CopyArgs>(),
            writes,
            false,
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

/// Baking swaps clips and leaves every sequence where it was.
const KEPT: &str = "baking keeps the sequences";

/// How many 3D layers of `sequence` have no bake in `resolved`.
fn unbaked_in(project: &Project, resolved: &bake::Resolved, sequence: SequenceId) -> usize {
    resolved
        .missing
        .iter()
        .filter(|id| {
            project
                .sequence_of_clip(**id)
                .is_some_and(|s| s.id == sequence)
        })
        .count()
}

/// The project as an export sees it: each 3D layer of the sequence swapped for its
/// baked movie, so nothing below here learns what a scene is.
///
/// A layer with no bake is baked first when the host can, once for the whole project
/// and not once per layer, and only then given up on: refused, rather than left out of
/// the file.
fn baked(ctx: &Context<'_>, sequence: SequenceId) -> Result<Project, ToolError> {
    let project = ctx.session.project();
    let find = |key: &bake::BakeKey| ctx.host.baked_scene(key);
    let mut resolved = bake::baked(project, &find);
    if unbaked_in(project, &resolved, sequence) > 0 {
        ctx.host.bake_scenes(project)?;
        resolved = bake::baked(project, &find);
    }
    let unbaked = unbaked_in(project, &resolved, sequence);
    if unbaked == 0 {
        return Ok(resolved.project);
    }
    let layers = if unbaked == 1 {
        "1 3D layer has".to_string()
    } else {
        format!("{unbaked} 3D layers have")
    };
    Err(ToolError::host(
        format!("{layers} not been baked, so this sequence cannot be exported yet"),
        ctx.session.revision(),
    )
    .with_remedy(
        "Studio bakes them while the project is open in its window; try again in a moment",
    ))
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
    // Footage is the one thing an export must never land on: everything else here
    // can be made again, and a source file cannot. Refused whatever `overwrite`
    // says, since "replace what is there" was never meant to mean the original.
    if ctx
        .session
        .project()
        .media
        .iter()
        // The name it is written under on the way counts too: that file is written
        // over without being asked about.
        .any(|media| {
            // Without regard to case, which is how the usual Mac disk reads a name:
            // refusing a path that differs only in case costs nothing where it would
            // have been another file, and saves the footage where it would not.
            let same = |a: &Path, b: &Path| {
                a.to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
            };
            let source = Path::new(&media.path);
            same(source, path) || same(source, &render::partial_path(path))
        })
    {
        return refuse(
            format!("{written} is one of this project's own media files"),
            "choose another name; a source file is never written over",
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
        // The name a file is written under while it is being made: written over without
        // being asked about, and taken away if the job fails, so nothing of the
        // caller's may already be there.
        let partial = render::partial_path(path);
        if ctx.host.exists(&partial) {
            return refuse(
                format!(
                    "this writes {} while it works, and there is already a file there",
                    partial.display()
                ),
                "move or remove that file, which is usually left from an export that was stopped",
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

/// Write one file whole or not at all: `run` is handed a name beside `output` to
/// write to, and the file is moved to `output` only if `run` succeeded. A failure
/// takes away whatever was written and leaves what was at `output` as it was.
pub(crate) fn written_whole<T>(
    ctx: &Context<'_>,
    output: &Path,
    run: impl FnOnce(&Path) -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    let partial = render::partial_path(output);
    match run(&partial) {
        Ok(value) => {
            ctx.host.settle(&partial, Some(output))?;
            Ok(value)
        }
        Err(error) => {
            // The failure that matters is the one already in hand.
            let _ = ctx.host.settle(&partial, None);
            Err(error)
        }
    }
}

pub(crate) fn idle(ctx: &Context<'_>) -> Result<(), ToolError> {
    if let JobStatus::Running { kind, .. } = ctx.host.job() {
        // A package is files being copied, with nothing to stop part way, so the way
        // out that works for a render is not offered for one.
        let remedy = if kind == "package" {
            "wait for it, watching export.status; a package cannot be stopped part way"
        } else {
            "wait for it, watching export.status, or stop it with export.cancel"
        };
        return Err(
            ToolError::busy("another export is running", ctx.session.revision())
                .with_remedy(remedy),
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
            // A lookup table that is not there fails the render a moment after it was
            // said to have started, so it is looked for now, as the subtitles are.
            for (_, clip) in sequence.clips() {
                for effect in &clip.effects {
                    if let studio_core::Effect::Lut { path } = effect {
                        if !ctx.host.exists(Path::new(path)) {
                            return Err(ToolError::new(
                                ToolErrorCode::NotFound,
                                format!("{} uses a lookup table that is not at {path}", clip.name),
                                revision,
                            )
                            .with_remedy(
                                "put the file back, or clip.remove_effect takes the lookup table off",
                            ));
                        }
                    }
                }
            }
            let project = baked(ctx, sequence.id)?;
            let sequence = project.sequence(sequence.id).expect(KEPT);
            let plan = render::plan(&project, sequence, &args.settings, &output)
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
        "export.copy" => {
            let args: CopyArgs = crate::parse(arguments, revision)?;
            idle(ctx)?;
            let session: &dyn crate::Session = ctx.session;
            let named = sequence_of(session, Some(&args.sequence))?.id;
            let project = baked(ctx, named)?;
            let sequence = project.sequence(named).expect(KEPT);
            // What the cut is made of is checked before any file is read: most cuts
            // that cannot be copied are ruled out here, at no cost.
            let (track, _) = studio_core::export::copy::track_to_copy(&project, sequence)
                .map_err(|e| copy_refusal(e, revision))?;
            let wanted = studio_core::export::copy::media_of(track);
            let extension = wanted
                .first()
                .and_then(|id| project.media(*id))
                .and_then(|m| {
                    Path::new(&m.path)
                        .extension()?
                        .to_str()
                        .map(str::to_ascii_lowercase)
                })
                .unwrap_or_else(|| "mp4".to_string());
            let output = destination(ctx, &args.path, Some(&extension), args.overwrite)?;
            let offline = ctx.host.offline();
            let mut timing = std::collections::HashMap::new();
            for id in wanted {
                let media = project
                    .media(id)
                    .expect("the track's clips name media in the bin");
                if offline.contains(&id) {
                    return Err(ToolError::host(
                        format!("{} is not where the project says it is", media.name),
                        revision,
                    )
                    .with_remedy(
                        "query.media lists what is offline; the file has to be put back first",
                    ));
                }
                if output == Path::new(&media.path) {
                    return Err(ToolError::new(
                        ToolErrorCode::InvalidArgument,
                        "that is one of the files being copied from",
                        revision,
                    )
                    .with_remedy("choose another name"));
                }
                use studio_core::export::copy::{delay_args, keyframe_args, parse_delay, Timing};
                let said = ctx.host.ffmpeg(&keyframe_args(&media.path))?;
                let keyframes = studio_core::analysis::parse_scenes(&said);
                let delay_us = parse_delay(&ctx.host.ffmpeg(&delay_args(&media.path))?)
                    .ok_or_else(|| {
                        ToolError::host(
                            format!("could not read how {} is stored", media.name),
                            revision,
                        )
                        .with_remedy("export.render exports any cut, by encoding it")
                    })?;
                timing.insert(
                    id,
                    Timing {
                        keyframes,
                        delay_us,
                    },
                );
            }
            let copy = studio_core::export::copy::plan(&project, sequence, &timing, &output)
                .map_err(|e| copy_refusal(e, revision))?;
            let frames = copy.plan.duration_frames;
            let length = timecode(frames, sequence.format.frame_rate);
            // The few frames between an edit and the nearest keyframe, made first.
            // Each is a fraction of a second of picture, so they are done by the time
            // this answers, and the joining is what is left to wait for.
            // The list and the encoded parts are written beside the output and taken
            // away afterwards. Nothing asked whether those names were free, so a file
            // of the caller's that happened to have one would be written over and
            // then deleted.
            if let Some(taken) = copy.plan.cleanup.iter().find(|p| ctx.host.exists(p)) {
                return Err(ToolError::new(
                    ToolErrorCode::InvalidArgument,
                    format!(
                        "this export writes working files beside its output, and there is \
                         already a file at {}",
                        taken.display()
                    ),
                    revision,
                )
                .with_remedy("choose another name for the output, or move that file"));
            }
            let encoded = copy.encoded_frames;
            // Once the job has started it takes its working files away itself. Until
            // then they are this call's to clear up, so a part that would not encode
            // or a job that would not start leaves nothing beside the output.
            let working = copy.plan.cleanup.clone();
            let started = copy
                .steps
                .iter()
                .try_for_each(|step| ctx.host.ffmpeg(step).map(|_| ()))
                .and_then(|()| ctx.host.write_text(&copy.list_path, &copy.list))
                .and_then(|()| ctx.host.start_render(copy.plan, &output));
            if let Err(error) = started {
                for file in &working {
                    let _ = ctx.host.settle(file, None);
                }
                return Err(error);
            }
            Ok(json!({
                "started": true,
                "output": output.display().to_string(),
                "reencoded": encoded > 0,
                "encodedFrames": encoded,
                "copiedFrames": frames - encoded,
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
            let project = baked(ctx, sequence.id)?;
            let sequence = project.sequence(sequence.id).expect(KEPT);
            let plan = render::still_render_plan(&project, sequence, frame, &output)
                .map_err(|e| render_refusal(e, revision))?;
            written_whole(ctx, &output, |partial| {
                ctx.host.render_still(&plan.retargeted(partial))
            })?;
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
            let project = baked(ctx, sequence.id)?;
            let sequence = project.sequence(sequence.id).expect(KEPT);
            let text = match args.format {
                Interchange::Otio => otio::export(&project, sequence),
                Interchange::Fcp7Xml => fcp7::export(&project, sequence),
            };
            written_whole(ctx, &output, |partial| ctx.host.write_text(partial, &text))?;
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
            let project = baked(ctx, sequence.id)?;
            let sequence = project.sequence(sequence.id).expect(KEPT);
            let plan = package::plan(&project, sequence, &root);
            let (files, folder) = (plan.copies.len(), plan.root.display().to_string());
            ctx.host.start_package(&project, plan)?;
            Ok(json!({
                "started": true,
                "folder": folder,
                "mediaFiles": files,
                "next": "export.status says how far along it is and how it ended",
            }))
        }
        "export.status" => crate::to_value(ctx.host.job()),
        "export.cancel" => {
            let cancelled = ctx.host.cancel_job();
            let job = ctx.host.job();
            // A package is files being copied with nothing to stop part way, and "not
            // cancelled" alone would read as "nothing was running".
            let note = match &job {
                JobStatus::Running { kind, .. } if kind == "package" => {
                    Some("a package cannot be stopped part way; export.status says when it is done")
                }
                JobStatus::Running { .. } if !cancelled => Some("the job is still running"),
                _ if !cancelled => Some("nothing was running"),
                _ => None,
            };
            let mut answer = json!({ "cancelled": cancelled, "job": job });
            if let Some(note) = note {
                answer["note"] = json!(note);
            }
            Ok(answer)
        }
        _ => Err(ToolError::unknown_tool(name, revision)),
    }
}

/// A cut that cannot be copied is not a mistake in the call: it is the answer, and
/// the way on from it is always the same.
fn copy_refusal(error: RenderError, revision: u64) -> ToolError {
    ToolError::new(ToolErrorCode::InvalidArgument, error.to_string(), revision)
        .with_remedy("export.render exports any cut, by encoding it")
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
