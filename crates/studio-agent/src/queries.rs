//! Reading the document.
//!
//! Five questions, not one per thing that can be looked up. A caller choosing between
//! twenty near-identical lookups chooses badly, and each one would cost it attention on
//! every turn whether or not it was used.
//!
//! Every argument that names part of the document takes a selector, so a caller can say
//! `V1@00:00:12:00` before it holds any ids at all. And every answer says how to name
//! what it lists the same way, so what a caller reads it can say straight back.
//!
//! Answers are sized for a reader with a limited amount of attention. A clip is
//! described in a handful of fields unless the caller asks for all of them, a list
//! stops at a limit and says how to get the rest, and no answer is ever an array on its
//! own: an object can say it was cut short, and an array cannot.

use crate::error::ToolError;
use crate::response::Detail;
use crate::session::Session;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use studio_core::model::Sequence;
use studio_core::query::{self, ClipFilter};
use studio_core::select;
use studio_core::time::Frame;

/// Something named in text: an id, a name such as `V1`, a timecode, or a frame.
///
/// A frame may be written either way. A caller that has just read `start: 100` out of a
/// timeline will send `100`, not `"100"`, and refusing that would be a trap of our own
/// making: the grammar says a frame number is a way of naming a time, so both forms are
/// the same way.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Selector {
    Text(String),
    Frame(i64),
}

impl Selector {
    pub fn as_text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Selector::Text(text) => std::borrow::Cow::Borrowed(text),
            Selector::Frame(frame) => std::borrow::Cow::Owned(frame.to_string()),
        }
    }
}

/// How many clips a list returns when the caller does not say.
pub const DEFAULT_LIMIT: usize = 100;
/// The most a caller may ask for at once. Past this an answer stops being something
/// that can be read and becomes something that has to be searched.
pub const MAX_LIMIT: usize = 500;

fn limit_of(asked: Option<usize>) -> usize {
    asked.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

/// The fields a concise clip keeps.
///
/// `address` rather than the id: it is what a command takes, it reads as a place on
/// the timeline, and it is a fifth of the length. Both frames and timecodes stay,
/// because arithmetic wants the one and a person wants the other.
const CONCISE: [&str; 9] = [
    "address",
    "name",
    "start",
    "startTimecode",
    "end",
    "endTimecode",
    "mediaName",
    "scene",
    "enabled",
];

/// One clip, cut down to what was asked for.
fn shape(clip: Value, detail: Detail) -> Value {
    let Value::Object(full) = clip else {
        return clip;
    };
    if detail == Detail::Full {
        return Value::Object(full);
    }
    let mut out = Map::new();
    for key in CONCISE {
        // A clip plays a file or a scene, so one of the two names is always null.
        if let Some(value) = full.get(key).filter(|v| !v.is_null()) {
            // Nearly every clip is enabled, so saying so on each one is noise. The
            // disabled ones say it, which is when it matters.
            if key == "enabled" && value == &Value::Bool(true) {
                continue;
            }
            out.insert(key.to_string(), value.clone());
        }
    }
    // What has been done to a clip is said only where something has: most clips play
    // at their own speed and level with nothing on them, and saying so on each is
    // noise, while leaving it out where it is true would hide the one thing a caller
    // about to change a clip most needs to know.
    for (key, ordinary) in [
        ("speed", json!(1000)),
        ("ramp", json!(0)),
        ("fadeIn", json!(0)),
        ("fadeOut", json!(0)),
        ("transitionIn", serde_json::Value::Null),
        ("blend", json!("normal")),
        ("keyframes", json!([])),
        ("gain", json!(0)),
        ("effects", json!([])),
        ("graded", json!(false)),
        ("hasTransform", json!(false)),
    ] {
        let Some(value) = full.get(key).filter(|v| **v != ordinary) else {
            continue;
        };
        // Briefly, an effect is its name. What it is set to is the full form, which is
        // what to ask for before changing one.
        let value = match (key, value.as_array()) {
            ("effects", Some(effects)) => effects
                .iter()
                .filter_map(|effect| effect.get("type").cloned())
                .collect(),
            _ => value.clone(),
        };
        // And keyframes are how many there are, which is enough to say the clip moves.
        let value = match (key, &value) {
            ("keyframes", Value::Array(keys)) => json!(keys.len()),
            _ => value,
        };
        out.insert(key.to_string(), value);
    }
    // Only the clips that move with something say so, by the names of what they move
    // with rather than by ids nobody was given.
    if full
        .get("linkGroup")
        .and_then(Value::as_array)
        .is_some_and(|g| g.len() > 1)
    {
        out.insert("linked".into(), Value::Bool(true));
    }
    Value::Object(out)
}

/// Which sequence to read, and where in it.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct TimelineArgs {
    /// Id or name. Left out, the project's first sequence answers, and the reply says
    /// which one that was.
    pub sequence: Option<Selector>,
    /// A frame, a timecode, or `start` / `end`. With both ends given, only the clips
    /// with some part between them come back, which is how a long timeline is read in
    /// pieces.
    pub from: Option<Selector>,
    /// Where to stop reading: a frame, a timecode, or `end`.
    pub to: Option<Selector>,
    /// `concise` (the default) or `full`. Ask for `full` only when the ids, the link
    /// groups or the source offsets are what you need.
    pub detail: Detail,
    /// The most clips to return, 100 unless said and 500 at most. When there are more,
    /// the answer says so and says where to read on from.
    pub limit: Option<usize>,
}

/// A point in one sequence.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AtArgs {
    /// A frame, a timecode, or `start` / `end`.
    pub at: Selector,
    /// Id or name. Left out, the project's first sequence answers.
    #[serde(default)]
    pub sequence: Option<Selector>,
    /// `concise` (the default) or `full`.
    #[serde(default)]
    pub detail: Detail,
}

/// Which clips to find. Every field left out widens the search.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FindArgs {
    /// Id or name. Left out, the project's first sequence answers.
    pub sequence: Option<Selector>,
    /// Track ids, names such as `V1`, or `video:1`.
    pub tracks: Vec<Selector>,
    /// A media id, to find every clip reading it.
    pub media: Option<String>,
    /// Matched without regard to case.
    pub name_contains: Option<String>,
    /// Only clips with some part at or after this frame or timecode.
    pub from: Option<Selector>,
    /// Only clips with some part before this frame or timecode.
    pub to: Option<Selector>,
    /// True for only the clips that play, false for only the disabled ones.
    pub enabled: Option<bool>,
    /// `concise` (the default) or `full`.
    pub detail: Detail,
    /// The most clips to return, 100 unless said and 500 at most.
    pub limit: Option<usize>,
    /// How many matching clips to pass over first, for reading on from where an
    /// answer that was cut short said to. Left out, none.
    pub offset: Option<usize>,
}

/// Which scene to read.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneArgs {
    /// The scene, by name as it is in the bin, or by id.
    pub scene: String,
    /// `concise` (the default) or `full`. Full keeps the ids of the scene and its
    /// nodes, which a node sent back to scene.set_nodes keeps its identity by.
    #[serde(default)]
    pub detail: Detail,
}

/// Which of the bin to read. Every field left out widens the search.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct MediaArgs {
    /// Matched against the name without regard to case.
    pub name_contains: Option<String>,
    /// Only what nothing on any timeline uses, which is what may be removed.
    pub unused_only: bool,
    /// Only what is not where the project says it is.
    pub offline_only: bool,
    /// The most assets to return, 100 unless said and 500 at most.
    pub limit: Option<usize>,
    /// How many matching assets to pass over first, for reading on from where an
    /// answer that was cut short said to. Left out, none.
    pub offset: Option<usize>,
}

/// The sequence a caller named, or the first one when it named none.
pub(crate) fn sequence_of<'a>(
    session: &'a dyn Session,
    named: Option<&Selector>,
) -> Result<&'a Sequence, ToolError> {
    let project = session.project();
    match named.map(Selector::as_text) {
        None => Ok(project.first_sequence()),
        Some(name) => {
            let name = name.as_ref();
            let id = select::sequence(project, name)
                .map_err(|e| ToolError::from_select(e, session.revision()))?;
            project.sequence(id).ok_or_else(|| {
                ToolError::from_select(
                    studio_core::select::SelectError::NotFound {
                        what: "sequence",
                        input: name.to_string(),
                    },
                    session.revision(),
                )
            })
        }
    }
}

fn frame_of(session: &dyn Session, sequence: &Sequence, named: &str) -> Result<Frame, ToolError> {
    select::time(sequence, named).map_err(|e| ToolError::from_select(e, session.revision()))
}

fn track_of(
    session: &dyn Session,
    sequence: &Sequence,
    named: &str,
) -> Result<studio_core::ids::TrackId, ToolError> {
    select::track(sequence, named).map_err(|e| ToolError::from_select(e, session.revision()))
}

fn json<T: serde::Serialize>(value: T) -> Result<Value, ToolError> {
    serde_json::to_value(value)
        .map_err(|e| ToolError::new(crate::error::ToolErrorCode::Host, e.to_string(), 0))
}

pub fn overview(session: &dyn Session) -> Result<Value, ToolError> {
    json(query::overview(session.project()))
}

/// One scene whole: every node and the script, which is what to read before changing
/// either, since a change sends the half back complete.
pub fn scene(
    session: &dyn Session,
    host: &dyn crate::Host,
    args: SceneArgs,
) -> Result<Value, ToolError> {
    let project = session.project();
    let id = select::scene(project, &args.scene)
        .map_err(|e| ToolError::from_select(e, session.revision()))?;
    let found = project.scene(id).expect("the selector found it");
    let mut out = json(found)?;
    script_state(&mut out, found, host);
    if args.detail == Detail::Concise {
        if let Some(object) = out.as_object_mut() {
            object.remove("id");
        }
        let nodes = out.get_mut("nodes").and_then(Value::as_array_mut);
        for node in nodes.into_iter().flatten() {
            if let Some(object) = node.as_object_mut() {
                object.remove("id");
            }
        }
    }
    Ok(out)
}

/// Say whether the script runs, as far as any window has found out. An empty script has
/// nothing to run, so it is fine without asking; otherwise the answer is what a window
/// wrote down for exactly this script, or "notRun" when none has run it yet.
fn script_state(out: &mut Value, scene: &studio_core::scene::Scene, host: &dyn crate::Host) {
    let report = if scene.script.trim().is_empty() {
        Some(studio_core::scene::script::ScriptReport { error: None })
    } else {
        host.script_report(&studio_core::scene::script::script_key(scene))
    };
    out["scriptState"] = match &report {
        None => "notRun".into(),
        Some(r) if r.error.is_none() => "ok".into(),
        Some(_) => "error".into(),
    };
    if let Some(error) = report.and_then(|r| r.error) {
        out["scriptError"] = error.into();
    }
}

pub fn timeline(session: &dyn Session, args: TimelineArgs) -> Result<Value, ToolError> {
    let sequence = sequence_of(session, args.sequence.as_ref())?;
    let window = match (&args.from, &args.to) {
        (None, None) => None,
        (from, to) => {
            let from = from
                .as_ref()
                .map_or(Ok(0), |f| frame_of(session, sequence, &f.as_text()))?;
            let to = to.as_ref().map_or(Ok(sequence.duration()), |t| {
                frame_of(session, sequence, &t.as_text())
            })?;
            Some((from, to))
        }
    };
    let limit = limit_of(args.limit);
    let mut view = query::describe(session.project(), sequence, window);

    // Cut by time rather than by count per track, so what comes back is a whole slice
    // of the timeline: every track is told up to the same frame, and reading on from
    // there misses nothing.
    let total: usize = view.tracks.iter().map(|t| t.clips.len()).sum();
    let mut cut = None;
    if total > limit {
        let mut starts: Vec<Frame> = view
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.start))
            .collect();
        starts.sort_unstable();
        // The first frame not to be included. Clips that start together, a picture
        // and its sound, are kept together, and at least one clip always comes back
        // so that reading on makes progress.
        // It also has to be past where this read began. When enough clips lie across
        // the start of the window to fill the limit on their own, the cut would land
        // on the start itself, and reading on from there would return the same clips
        // and the same place to read on from, for ever.
        let floor = window.map_or(starts[0], |(from, _)| from.max(starts[0]));
        let boundary = starts[limit];
        let boundary = if boundary <= floor {
            starts.iter().copied().find(|s| *s > floor)
        } else {
            Some(boundary)
        };
        if let Some(boundary) = boundary {
            for track in &mut view.tracks {
                track.clips.retain(|c| c.start < boundary);
            }
            cut = Some(boundary);
        }
    }
    let shown: usize = view.tracks.iter().map(|t| t.clips.len()).sum();

    let mut out = json(view)?;
    reshape_clips(&mut out, args.detail);
    if let (Some(boundary), Some(object)) = (cut, out.as_object_mut()) {
        let timecode = studio_core::time::timecode(boundary, sequence.format.frame_rate);
        object.insert(
            "truncated".into(),
            json!({
                "shown": shown,
                "total": total,
                "continueFrom": boundary,
                "continueFromTimecode": timecode,
                "hint": format!(
                    "there is more: call again with from set to {timecode}. A clip lying \
                     across that point is listed again"
                ),
            }),
        );
    }
    Ok(out)
}

/// Apply the detail asked for to every clip of a timeline view.
fn reshape_clips(view: &mut Value, detail: Detail) {
    let tracks = view
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten();
    for track in tracks {
        if detail == Detail::Concise {
            // The track's own id goes the way of the clips': its address names it.
            if let Some(object) = track.as_object_mut() {
                object.remove("id");
            }
        }
        if let Some(clips) = track.get_mut("clips").and_then(Value::as_array_mut) {
            for clip in clips.iter_mut() {
                *clip = shape(clip.take(), detail);
            }
        }
    }
}

pub fn at(session: &dyn Session, args: AtArgs) -> Result<Value, ToolError> {
    let sequence = sequence_of(session, args.sequence.as_ref())?;
    let frame = frame_of(session, sequence, &args.at.as_text())?;
    let mut out = json(query::clips_at(session.project(), sequence, frame))?;
    for kind in ["video", "audio"] {
        let playing = out
            .get_mut(kind)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        for active in playing {
            if let Some(clip) = active.get_mut("clip") {
                *clip = shape(clip.take(), args.detail);
            }
        }
    }
    Ok(out)
}

/// The bin. `offline` is whatever the caller found missing on disk; a caller that
/// cannot look says nothing is.
pub fn media(
    session: &dyn Session,
    args: MediaArgs,
    offline: &[studio_core::ids::MediaId],
) -> Result<Value, ToolError> {
    let needle = args.name_contains.as_ref().map(|n| n.to_lowercase());
    let all = query::media(session.project(), offline);
    let matching: Vec<_> = all
        .into_iter()
        .filter(|m| {
            needle
                .as_ref()
                .is_none_or(|n| m.name.to_lowercase().contains(n.as_str()))
        })
        .filter(|m| !args.unused_only || m.used_by_clips == 0)
        .filter(|m| !args.offline_only || m.offline)
        .collect();
    let total = matching.len();
    let limit = limit_of(args.limit);
    let offset = args.offset.unwrap_or(0);
    let shown: Vec<_> = matching.into_iter().skip(offset).take(limit).collect();
    Ok(listed(
        "media",
        json(&shown)?,
        (offset, shown.len()),
        total,
        "nameContains",
    ))
}

pub fn clips(session: &dyn Session, args: FindArgs) -> Result<Value, ToolError> {
    let sequence = sequence_of(session, args.sequence.as_ref())?;
    let mut tracks = Vec::new();
    for name in &args.tracks {
        tracks.push(track_of(session, sequence, &name.as_text())?);
    }
    // A filter that names nothing is refused. Dropped instead, it became no filter at
    // all, and a caller asking for the clips of one file was handed every clip there is.
    let media = match args.media.as_deref() {
        None => None,
        Some(text) => Some(
            studio_core::ids::MediaId::parse(text.trim())
                .filter(|id| session.project().media(*id).is_some())
                .ok_or_else(|| {
                    ToolError::new(
                        crate::error::ToolErrorCode::BadSelector,
                        format!("no media called {text}"),
                        session.revision(),
                    )
                    .with_remedy("query.media lists the bin with each asset's id")
                })?,
        ),
    };
    let filter = ClipFilter {
        sequence: Some(sequence.id),
        tracks,
        media,
        name_contains: args.name_contains.clone(),
        from: args
            .from
            .as_ref()
            .map(|f| frame_of(session, sequence, &f.as_text()))
            .transpose()?,
        to: args
            .to
            .as_ref()
            .map(|t| frame_of(session, sequence, &t.as_text()))
            .transpose()?,
        enabled: args.enabled,
    };
    let found = query::find(session.project(), &filter);
    let total = found.len();
    let limit = limit_of(args.limit);
    let offset = args.offset.unwrap_or(0);
    let shown: Vec<Value> = found
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|clip| json(clip).map(|value| shape(value, args.detail)))
        .collect::<Result<_, _>>()?;
    let count = shown.len();
    Ok(listed(
        "clips",
        Value::Array(shown),
        (offset, count),
        total,
        "tracks, from and to, or nameContains",
    ))
}

/// A list as an object: the items under their own name, how many there are, and what
/// to do about it when not all of them are here.
///
/// `shown` is how many were passed over and how many are here. When more follow, the
/// answer carries the `offset` that reads on from the last one, so a caller can walk
/// the whole list a page at a time and does not have to guess a narrower search.
fn listed(
    name: &str,
    items: Value,
    (offset, shown): (usize, usize),
    total: usize,
    narrow_with: &str,
) -> Value {
    let mut out = Map::new();
    out.insert(name.to_string(), items);
    out.insert("total".into(), json!(total));
    let read = offset + shown;
    if read < total && shown > 0 {
        out.insert(
            "truncated".into(),
            json!({
                "shown": shown,
                "total": total,
                "nextOffset": read,
                "hint": format!(
                    "there are more: call again with offset {read}, or narrow the search with {narrow_with}"
                ),
            }),
        );
    }
    Value::Object(out)
}
