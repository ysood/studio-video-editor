//! Looking inside the media under a clip.
//!
//! Every other reading tool describes the document: what is where. These describe the
//! content: where a clip is silent, where its picture cuts, where it goes to black,
//! how loud it is. That is what lets a caller edit by what is in the footage rather
//! than only by where it sits.
//!
//! They take a clip and answer in timeline frames. The measuring is done on the media,
//! over just the stretch the clip shows, and what comes back is mapped through the
//! clip's position and speed to where it falls on the timeline. So an answer can be
//! used as it stands: a silence reported from frame 240 to 300 is cut out by
//! splitting at 240 and 300.
//!
//! The split between here and the host is the usual one. `studio_core::analysis`
//! builds the FFmpeg arguments and parses what FFmpeg prints; the host only runs it.

use crate::areas::Context;
use crate::error::{ToolError, ToolErrorCode};
use crate::queries::{sequence_of, Selector};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use studio_core::analysis::{self, Span, Window};
use studio_core::model::{Clip, MediaAsset, Sequence};
use studio_core::select;
use studio_core::time::{timecode, Frame, Micros};

/// Which clip to look inside.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SilenceArgs {
    /// The clip to listen to, such as A1#2. It has to have sound.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// How quiet counts as silent, in decibels below full scale, from -90 to 0. Left
    /// out, -35, which suits speech recorded in a room.
    #[serde(default)]
    pub threshold_db: Option<f64>,
    /// The shortest silence worth reporting, in seconds. Left out, half a second.
    #[serde(default)]
    pub min_seconds: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CutsArgs {
    /// The clip to look through, such as V1#2. It has to have a picture.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// How different two frames have to be to count as a cut, from 0.01 to 1. Left
    /// out, 0.3. Lower finds more, including some that are not cuts.
    #[serde(default)]
    pub threshold: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlackArgs {
    /// The clip to look through, such as V1#2. It has to have a picture.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// The shortest stretch of black worth reporting, in seconds. Left out, a tenth.
    #[serde(default)]
    pub min_seconds: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoudnessArgs {
    /// The clip to measure, such as A1#2. It has to have sound.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SheetArgs {
    /// The clip to look at, such as V1#2. It has to have a picture.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// Where to write the image: an absolute path ending in .jpg or .png.
    pub path: String,
    /// How many frames to show, evenly spaced through the clip, from 1 to 36. Left
    /// out, 12. One frame is a thumbnail of the clip's first frame.
    #[serde(default)]
    pub frames: Option<u32>,
    /// The width of each frame in pixels, from 64 to 1920. Left out, 320.
    #[serde(default)]
    pub width: Option<u32>,
    /// Replace a file already at the path. Left out, an existing file is a refusal.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyArgs {
    /// The clip whose stretch of media to copy out, such as V1#2.
    pub clip: Selector,
    /// Id or name of the sequence the clip is in. Left out, the project's first.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// Where to write the copy: an absolute path with the same extension as the
    /// media it is copied from.
    pub path: String,
    /// Replace a file already at the path. Left out, an existing file is a refusal.
    #[serde(default)]
    pub overwrite: bool,
}

/// What the media under a clip has to have for a tool to be of any use on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    Sound,
    Picture,
    Either,
}

/// A clip, the media under it, and how to get from a time in that media to a frame on
/// the timeline.
struct Target<'a> {
    sequence: &'a Sequence,
    clip: &'a Clip,
    media: &'a MediaAsset,
    address: String,
}

impl<'a> Target<'a> {
    fn find(
        ctx: &'a Context<'_>,
        clip: &Selector,
        sequence: Option<&Selector>,
        needs: Needs,
    ) -> Result<Self, ToolError> {
        let revision = ctx.session.revision();
        let session: &dyn crate::Session = ctx.session;
        let sequence = sequence_of(session, sequence)?;
        let id = select::clip(sequence, &clip.as_text())
            .map_err(|e| ToolError::from_select(e, revision))?;
        let (_, found) = session.project().find_clip(id).ok_or_else(|| {
            ToolError::new(ToolErrorCode::NotFound, "that clip is gone", revision)
        })?;
        let media = session
            .project()
            .media(found.source.media_id())
            .ok_or_else(|| {
                ToolError::new(
                    ToolErrorCode::NotFound,
                    "that clip's media is not in the bin",
                    revision,
                )
            })?;
        let has = match needs {
            Needs::Sound => media.has_audio(),
            Needs::Picture => media.has_video(),
            Needs::Either => true,
        };
        if !has {
            let (what, where_) = if needs == Needs::Sound {
                ("sound", "an audio track")
            } else {
                ("picture", "a video track")
            };
            return Err(ToolError::new(
                ToolErrorCode::InvalidArgument,
                format!("the media under that clip has no {what} to look at"),
                revision,
            )
            .with_remedy(format!("name a clip on {where_}")));
        }
        Ok(Self {
            sequence,
            clip: found,
            media,
            address: select::clip_address(sequence, id).unwrap_or_else(|| id.to_string()),
        })
    }

    /// The stretch of the media the clip shows.
    fn window(&self) -> Window {
        let rate = self.sequence.format.frame_rate;
        Window {
            start_us: Some(rate.frames_to_micros(self.clip.source.source_start())),
            duration_us: Some(rate.frames_to_micros(self.clip.source_duration())),
        }
    }

    /// Where on the timeline a moment of the analysed stretch falls.
    ///
    /// The moment is measured from the start of the stretch, which is how FFmpeg
    /// reports it after seeking. It goes to source frames, then through the clip's
    /// speed to timeline frames, and is kept inside the clip: a measurement a frame
    /// past the end is rounding, not a place.
    fn frame_at(&self, micros: Micros) -> Frame {
        let rate = self.sequence.format.frame_rate;
        let source = rate.micros_to_frames_floor(micros.max(0));
        let offset = self.clip.timeline_offset_for(source);
        (self.clip.start + offset).clamp(self.clip.start, self.clip.end())
    }

    fn point(&self, micros: Micros) -> Value {
        let frame = self.frame_at(micros);
        json!({ "frame": frame, "timecode": timecode(frame, self.sequence.format.frame_rate) })
    }

    fn spans(&self, spans: &[Span]) -> Vec<Value> {
        let rate = self.sequence.format.frame_rate;
        spans
            .iter()
            .filter_map(|span| {
                let (start, end) = (self.frame_at(span.start_us), self.frame_at(span.end_us));
                // One that maps to no frames at all, at speed, is not worth acting on.
                (end > start).then(|| {
                    let mut span = json!({
                        "start": start,
                        "startTimecode": timecode(start, rate),
                        "end": end,
                        "endTimecode": timecode(end, rate),
                    });
                    // Only what was looked at is known. A stretch that runs to the
                    // clip's edge may well carry on in the media past it, so it says
                    // so rather than passing for one that happens to stop there.
                    if start == self.clip.start {
                        span["fromClipStart"] = json!(true);
                    }
                    if end == self.clip.end() {
                        span["toClipEnd"] = json!(true);
                    }
                    span
                })
            })
            .collect()
    }
}

fn offline(ctx: &Context<'_>, target: &Target<'_>) -> Result<(), ToolError> {
    if ctx.host.offline().contains(&target.media.id) {
        return Err(ToolError::host(
            format!("{} is not where the project says it is", target.media.name),
            ctx.session.revision(),
        )
        .with_remedy("query.media lists what is offline; the file has to be put back first"));
    }
    Ok(())
}

pub(crate) fn silence(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let args: SilenceArgs = crate::parse(arguments, ctx.session.revision())?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Sound)?;
    offline(ctx, &target)?;
    let window = target.window();
    let output = ctx.host.ffmpeg(&analysis::silence_args(
        &target.media.path,
        window,
        args.threshold_db.unwrap_or(-35.0),
        args.min_seconds.unwrap_or(0.5),
    ))?;
    let found = target.spans(&analysis::parse_silence(&output, window.duration_us));
    Ok(json!({ "clip": target.address, "silences": found }))
}

pub(crate) fn cuts(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let args: CutsArgs = crate::parse(arguments, ctx.session.revision())?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Picture)?;
    offline(ctx, &target)?;
    let output = ctx.host.ffmpeg(&analysis::scene_args(
        &target.media.path,
        target.window(),
        args.threshold.unwrap_or(0.3),
    ))?;
    let mut frames: Vec<Frame> = analysis::parse_scenes(&output)
        .into_iter()
        .map(|at| target.frame_at(at))
        // A cut at either end of the clip is the clip's own edge, not a find.
        .filter(|frame| *frame > target.clip.start && *frame < target.clip.end())
        .collect();
    frames.dedup();
    let rate = target.sequence.format.frame_rate;
    let cuts: Vec<Value> = frames
        .into_iter()
        .map(|frame| json!({ "frame": frame, "timecode": timecode(frame, rate) }))
        .collect();
    Ok(json!({ "clip": target.address, "cuts": cuts }))
}

pub(crate) fn black(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let args: BlackArgs = crate::parse(arguments, ctx.session.revision())?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Picture)?;
    offline(ctx, &target)?;
    let output = ctx.host.ffmpeg(&analysis::black_args(
        &target.media.path,
        target.window(),
        args.min_seconds.unwrap_or(0.1),
    ))?;
    let found = target.spans(&analysis::parse_black(&output));
    Ok(json!({ "clip": target.address, "black": found }))
}

pub(crate) fn loudness(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let args: LoudnessArgs = crate::parse(arguments, ctx.session.revision())?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Sound)?;
    offline(ctx, &target)?;
    let output = ctx.host.ffmpeg(&analysis::loudness_args(
        &target.media.path,
        target.window(),
    ))?;
    let start = target.point(0);
    match analysis::parse_loudness(&output) {
        Some(measured) => Ok(json!({
            "clip": target.address,
            "silent": false,
            "integratedLufs": round(measured.integrated_lufs),
            "truePeakDbtp": round(measured.true_peak_dbtp),
            "rangeLu": round(measured.range_lu),
            "gainApplied": target.clip.gain,
            // What is heard: the recording, and the level the clip puts on top of it.
            "playedLufs": round(
                measured.integrated_lufs + studio_core::model::units(target.clip.gain),
            ),
            "from": start,
        })),
        // Not a failure: a stretch with nothing in it has no loudness to report, and
        // saying so is the answer.
        None => Ok(json!({ "clip": target.address, "silent": true, "from": start })),
    }
}

/// To a tenth, which is the precision a loudness meter shows and all that means anything.
fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub(crate) fn contact_sheet(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    let args: SheetArgs = crate::parse(arguments, revision)?;
    let lower = args.path.trim().to_ascii_lowercase();
    let extension = ["jpg", "jpeg", "png"]
        .into_iter()
        .find(|e| lower.ends_with(&format!(".{e}")))
        .ok_or_else(|| {
            ToolError::new(
                ToolErrorCode::InvalidArgument,
                format!(
                    "a contact sheet is a JPEG or a PNG, and {} is neither",
                    args.path
                ),
                revision,
            )
            .with_remedy("end the path in .jpg or .png")
        })?;
    let frames = args.frames.unwrap_or(12);
    if !(1..=analysis::MAX_SHEET_FRAMES).contains(&frames) {
        return Err(ToolError::new(
            ToolErrorCode::InvalidArgument,
            format!("frames is from 1 to {}", analysis::MAX_SHEET_FRAMES),
            revision,
        ));
    }
    let output =
        crate::areas::export::destination(ctx, &args.path, Some(extension), args.overwrite)?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Picture)?;
    offline(ctx, &target)?;
    let window = target.window();
    crate::areas::export::written_whole(ctx, &output, |partial| {
        ctx.host.ffmpeg(&analysis::contact_sheet_args(
            &target.media.path,
            window,
            frames,
            args.width.unwrap_or(320),
            &partial.display().to_string(),
        ))
    })?;
    let (columns, rows) = analysis::sheet_grid(frames);
    // Where on the timeline each frame of the sheet is, in reading order, so that
    // "the third one along" can be turned into a place to cut.
    // Counted in frames of the clip and not in the microseconds the sheet was cut at:
    // a third of five seconds is not a whole number of microseconds, and rounding it
    // down named the frame before the one shown.
    let rate = target.sequence.format.frame_rate;
    let shown: Vec<Value> = (0..frames)
        .map(|index| {
            let clip = target.clip;
            let frame = if clip.ramp == 0 {
                clip.start + clip.duration * Frame::from(index) / Frame::from(frames)
            } else {
                // The sheet is cut evenly through the media, and a ramped clip does not
                // go through its media evenly: each picture is found where the clip
                // shows it, which is not an even step along the timeline.
                let into = clip.source_duration() * Frame::from(index) / Frame::from(frames);
                clip.start + clip.timeline_offset_for(into).clamp(0, clip.duration - 1)
            };
            json!({ "frame": frame, "timecode": timecode(frame, rate) })
        })
        .collect();
    Ok(json!({
        "clip": target.address,
        "written": output.display().to_string(),
        "columns": columns,
        "rows": rows,
        "shown": shown,
    }))
}

pub(crate) fn copy_range(ctx: &Context<'_>, arguments: Value) -> Result<Value, ToolError> {
    let revision = ctx.session.revision();
    let args: CopyArgs = crate::parse(arguments, revision)?;
    let target = Target::find(ctx, &args.clip, args.sequence.as_ref(), Needs::Either)?;
    offline(ctx, &target)?;
    // The same container as the source: a copy carries the streams as they are, and
    // not every container will hold every stream.
    let extension = std::path::Path::new(&target.media.path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let output = crate::areas::export::destination(
        ctx,
        &args.path,
        (!extension.is_empty()).then_some(extension.as_str()),
        args.overwrite,
    )?;
    // `destination` asks whether a file is already there only when it has an extension
    // to hold the path to, and media need not have one. Asked here as well, so that
    // a copy never replaces a file it was not told it could.
    if !args.overwrite && ctx.host.exists(&output) {
        return Err(ToolError::new(
            ToolErrorCode::InvalidArgument,
            format!("there is already a file at {}", args.path),
            revision,
        )
        .with_remedy("choose another name, or set overwrite to true to replace it"));
    }
    if output == std::path::Path::new(&target.media.path) {
        return Err(ToolError::new(
            ToolErrorCode::InvalidArgument,
            "that is the file being copied from",
            revision,
        )
        .with_remedy("choose another name"));
    }
    crate::areas::export::written_whole(ctx, &output, |partial| {
        ctx.host.ffmpeg(&analysis::copy_args(
            &target.media.path,
            target.window(),
            &partial.display().to_string(),
        ))
    })?;
    Ok(json!({
        "clip": target.address,
        "written": output.display().to_string(),
        "reencoded": false,
        "note": "cut at the keyframe at or before the clip's first frame, so it may begin a little earlier than the clip does",
        "next": "media.import brings the new file into the bin",
    }))
}
