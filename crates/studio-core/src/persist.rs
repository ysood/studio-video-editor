//! Reading and writing `.studio` project files.
//!
//! A project file is the `Project` serialized as JSON. Loading parses to a JSON value
//! first, migrates it forward one schema version at a time, then deserializes and
//! validates, so an old or hand-edited file can never enter the editor in a bad state.

use crate::model::{Project, Transform, MILLI, SCHEMA_VERSION};
use crate::validate::ValidationError;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const PROJECT_EXTENSION: &str = "studio";

/// Larger files are rejected before parsing; a real project is far smaller.
pub const MAX_PROJECT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum PersistError {
    #[error("could not read or write the project file: {0}")]
    Io(#[from] std::io::Error),
    #[error("project file is larger than 64 MB")]
    TooLarge,
    #[error("project file is not valid: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("project file has no schema version")]
    MissingVersion,
    #[error("project was saved by a newer version of Studio (schema {0})")]
    FromTheFuture(u32),
    #[error("project file is not valid: {0}")]
    Invalid(#[from] ValidationError),
    #[error("this project is open in {holder} (process {pid}); close it there first, so neither saves over the other")]
    Locked {
        holder: String,
        pid: u32,
        /// Where the holder will answer the tool catalogue, when it does. A refusal
        /// that carries this is not only a refusal: it is the address of whoever has
        /// the project, which is how a client reaches the open window instead of
        /// giving up or waiting for it to close.
        socket: Option<String>,
    },
}

/// A claim on a project file for as long as one program has it open.
///
/// The app and the MCP server each keep their own copy of a document in memory and save
/// it whole, so two of them on one file each overwrite the other's work without either
/// knowing. The claim is an operating system lock on a hidden file beside the project:
/// the system arbitrates two programs that ask at once, and lets go when a program
/// ends however it ends, so there is no stale claim to guess about. The file also
/// names the holder, for the refusal to say who has it.
///
/// One process may open the same project more than once (opening it again from the
/// recent list): its claims are counted, and the lock is let go with the last.
#[derive(Debug)]
pub struct ProjectLock {
    path: std::path::PathBuf,
}

/// Claims this process holds: the lock file, its open handle (the lock lives as long
/// as it does), and how many `ProjectLock`s share it.
static HELD: std::sync::Mutex<Vec<(std::path::PathBuf, std::fs::File, usize)>> =
    std::sync::Mutex::new(Vec::new());

#[derive(serde::Serialize, serde::Deserialize)]
struct LockRecord {
    pid: u32,
    holder: String,
    /// Set by a holder that serves the catalogue, so whoever is refused knows where to
    /// ask. Absent on a holder that only has the file open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    socket: Option<String>,
}

impl ProjectLock {
    /// Where the claim on `project` is kept: beside it, hidden.
    pub fn path_for(project: &Path) -> std::path::PathBuf {
        let name = project
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        project.with_file_name(format!(".{name}.lock"))
    }

    /// Claim `project` for this process, which calls itself `holder`.
    pub fn acquire(project: &Path, holder: &str) -> Result<Self, PersistError> {
        Self::acquire_serving(project, holder, None)
    }

    /// Claim `project`, saying where this process answers the tool catalogue.
    ///
    /// The address goes in the claim rather than being worked out again by whoever
    /// reads it: a client refused this project learns from the refusal itself where
    /// the holder is listening, and never has to guess at a path for the running
    /// program's platform.
    pub fn acquire_serving(
        project: &Path,
        holder: &str,
        socket: Option<&Path>,
    ) -> Result<Self, PersistError> {
        use std::io::{Read, Seek, Write};
        let path = Self::path_for(project);
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = held.iter_mut().find(|(p, _, _)| *p == path) {
            entry.2 += 1;
            return Ok(Self { path });
        }
        // Not truncated on opening: the holder's record is what a refusal reads.
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => {
                let record = serde_json::to_vec(&LockRecord {
                    pid: std::process::id(),
                    holder: holder.to_string(),
                    socket: socket.map(|s| s.display().to_string()),
                })?;
                file.set_len(0)?;
                file.rewind()?;
                file.write_all(&record)?;
                held.push((path.clone(), file, 1));
                Ok(Self { path })
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                let mut text = String::new();
                let _ = file.read_to_string(&mut text);
                let record: Option<LockRecord> = serde_json::from_str(&text).ok();
                Err(match record {
                    Some(record) => PersistError::Locked {
                        holder: record.holder,
                        pid: record.pid,
                        socket: record.socket,
                    },
                    // Caught between the other program locking and writing its name.
                    None => PersistError::Locked {
                        holder: "another program".into(),
                        pid: 0,
                        socket: None,
                    },
                })
            }
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = held.iter().position(|(p, _, _)| *p == self.path) {
            held[index].2 -= 1;
            // The last claim closes the file, which lets the lock go. The file itself
            // stays: taking it away while another program has it open would let that
            // one lock a file nobody else can see.
            if held[index].2 == 0 {
                held.remove(index);
            }
        }
    }
}

/// Parse, migrate and validate project JSON.
pub fn from_json(text: &str) -> Result<Project, PersistError> {
    let mut value: Value = serde_json::from_str(text)?;
    let version = value
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(PersistError::MissingVersion)?;
    if version > SCHEMA_VERSION {
        return Err(PersistError::FromTheFuture(version));
    }
    migrate(&mut value, version);
    let project: Project = serde_json::from_value(value)?;
    project.validate()?;
    Ok(project)
}

pub fn to_json(project: &Project) -> Result<String, PersistError> {
    Ok(serde_json::to_string_pretty(project)?)
}

/// Upgrade `value` from `from` to `SCHEMA_VERSION`. Each step is one `match` arm that
/// rewrites the JSON in place, so old files never need old Rust types.
fn migrate(value: &mut Value, from: u32) {
    let mut version = from;
    while version < SCHEMA_VERSION {
        if version == 27 {
            // v28 lets a scene have a background colour. Every scene before it was
            // drawn over nothing, which is what having none still means.
            for scene in value["scenes"].as_array_mut().into_iter().flatten() {
                if let Some(scene) = scene.as_object_mut() {
                    scene.insert("background".into(), Value::Null);
                }
            }
        }
        if version == 26 {
            // v27 adds the project's 3D scenes (ADR-0011). Every project before it
            // had none, and a clip of one is a new `source` that nothing old holds.
            value["scenes"] = Value::Array(Vec::new());
        }
        if version == 24 {
            for_each_clip(value, |clip| {
                // v25 lets the fade in be any transition from the clip before, not
                // only a dissolve. Every one made before that was a cross dissolve
                // that began on its cut.
                let dissolved = clip.remove("dissolveIn") == Some(Value::Bool(true));
                clip.insert(
                    "transitionIn".into(),
                    if dissolved {
                        serde_json::json!({ "kind": "crossDissolve", "cut": 0 })
                    } else {
                        Value::Null
                    },
                );
            });
        }
        if version == 1 {
            migrate_v1_to_v2(value);
        }
        if version == 2 {
            migrate_v2_to_v3(value);
        }
        if version == 3 {
            migrate_v3_to_v4(value);
        }
        if version == 4 {
            for_each_clip(value, |clip| {
                // v5 lets a fade in be a dissolve from the clip before. Every fade
                // made before that was a fade up from nothing.
                clip.entry("dissolveIn").or_insert(Value::Bool(false));
            });
        }
        if version == 6 {
            for_each_clip(value, |clip| {
                // v7 lets a clip be blended with what is under it. Every clip before
                // that simply covered it.
                clip.entry("blend")
                    .or_insert_with(|| Value::String("normal".into()));
            });
        }
        if version == 7 {
            for_each_clip(value, |clip| {
                // v8 lets a transform change over a clip. Every clip before that had
                // the one transform for all of it.
                clip.entry("keyframes")
                    .or_insert_with(|| Value::Array(Vec::new()));
            });
        }
        if version == 8 {
            // v9 lets a keyframe ease into the next, and lets media name a smaller
            // copy of itself for the viewer. Every keyframe before that was linear
            // and no media had a proxy.
            for_each_clip(value, |clip| {
                let keys = clip.get_mut("keyframes").and_then(Value::as_array_mut);
                for key in keys.into_iter().flatten() {
                    if let Some(key) = key.as_object_mut() {
                        key.entry("ease")
                            .or_insert_with(|| Value::String("linear".into()));
                    }
                }
            });
            let media = value.get_mut("media").and_then(Value::as_array_mut);
            for asset in media.into_iter().flatten() {
                if let Some(asset) = asset.as_object_mut() {
                    asset.entry("proxy").or_insert(Value::Null);
                }
            }
        }
        if version == 9 {
            // v10 gave a tone curve a curve for each channel and a mask a list of
            // points. A curve from before had none of the first, and a mask none of
            // the second.
            let flat = || serde_json::json!({ "shadows": 0, "midtones": 0, "highlights": 0 });
            for_each_clip(value, |clip| {
                let effects = clip.get_mut("effects").and_then(Value::as_array_mut);
                for effect in effects.into_iter().flatten() {
                    let Some(effect) = effect.as_object_mut() else {
                        continue;
                    };
                    match effect.get("type").and_then(Value::as_str) {
                        Some("curves") => {
                            for channel in ["red", "green", "blue"] {
                                effect.entry(channel).or_insert_with(flat);
                            }
                        }
                        Some("mask") => {
                            effect
                                .entry("points")
                                .or_insert_with(|| Value::Array(Vec::new()));
                        }
                        _ => {}
                    }
                }
            });
        }
        if version == 10 {
            // v11 lets a clip's colour change over its keyframes. No keyframe before
            // that carried one.
            for_each_clip(value, |clip| {
                let keys = clip.get_mut("keyframes").and_then(Value::as_array_mut);
                for key in keys.into_iter().flatten() {
                    if let Some(key) = key.as_object_mut() {
                        key.entry("color").or_insert(Value::Null);
                    }
                }
            });
        }
        if version == 23 {
            // v24 replaces the "simple" tone mapping with the one measured from
            // DaVinci Resolve's. A transform that rolled its highlights off still does.
            for_each_clip(value, |clip| {
                let nodes = clip
                    .get_mut("colorNodes")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for node in nodes {
                    if let Some(op) = node.get_mut("operation").and_then(Value::as_object_mut) {
                        if op.get("toneMapping").and_then(Value::as_str) == Some("simple") {
                            op.insert("toneMapping".into(), "daVinci".into());
                        }
                    }
                }
            });
        }
        if version == 22 {
            migrate_v22_to_v23(value);
        }
        // v22 lets a LUT node exist before its file is chosen (`file` may be null).
        // Every LUT node already written has one, so nothing changes.
        if version == 20 {
            // v21 makes a creative LUT a node of its own and folds the Creative section
            // into the rest of the corrector: its saturation into Basic's (both are the
            // CDL's, so they multiply), faded film into tone, and the shadow and highlight
            // tints, which were the same tone ranges as the shadows and highlights wheels,
            // into those wheels. Vibrance is dropped.
            for_each_clip(value, |clip| {
                let Some(nodes) = clip.get_mut("colorNodes").and_then(Value::as_array_mut) else {
                    return;
                };
                let mut next = Vec::with_capacity(nodes.len());
                for mut node in std::mem::take(nodes) {
                    let enabled = node.get("enabled").cloned().unwrap_or(Value::Bool(true));
                    let lut = node
                        .get_mut("operation")
                        .and_then(Value::as_object_mut)
                        .filter(|op| op.get("type").and_then(Value::as_str) == Some("serial"))
                        .and_then(fold_creative);
                    next.push(node);
                    if let Some(lut) = lut {
                        next.push(serde_json::json!({
                            "id": crate::ids::ColorNodeId::new(),
                            "name": "LUT",
                            "enabled": enabled,
                            "operation": lut,
                        }));
                    }
                }
                *nodes = next;
            });
        }
        if version == 19 {
            // v20 gives the serial corrector Lumetri's Creative section. A look already
            // chosen keeps its full strength, and nothing else is moved.
            for_each_clip(value, |clip| {
                let nodes = clip
                    .get_mut("colorNodes")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for node in nodes {
                    let Some(op) = node.get_mut("operation").and_then(Value::as_object_mut) else {
                        continue;
                    };
                    if op.get("type").and_then(Value::as_str) == Some("serial") {
                        op.entry("creative").or_insert_with(|| {
                            serde_json::json!({
                                "intensity": 1000, "fadedFilm": 0, "vibrance": 0,
                                "saturation": 1000,
                                "shadowTint": { "hue": 0, "strength": 0 },
                                "highlightTint": { "hue": 0, "strength": 0 },
                                "tintBalance": 0,
                            })
                        });
                    }
                }
            });
        }
        if version == 18 {
            // v19 gives the serial corrector Lumetri's tone ranges, hue and saturation
            // curves and range wheels. A corrector without them changes nothing there.
            for_each_clip(value, |clip| {
                let nodes = clip
                    .get_mut("colorNodes")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for node in nodes {
                    let Some(op) = node.get_mut("operation").and_then(Value::as_object_mut) else {
                        continue;
                    };
                    if op.get("type").and_then(Value::as_str) != Some("serial") {
                        continue;
                    }
                    op.entry("tone").or_insert_with(|| {
                        serde_json::json!({ "highlights": 0, "shadows": 0, "whites": 0, "blacks": 0 })
                    });
                    op.entry("hueCurves").or_insert_with(|| {
                        serde_json::json!({ "hueSat": [], "hueHue": [], "hueLum": [], "lumSat": [], "satSat": [] })
                    });
                    let still = serde_json::json!({ "hue": 0, "strength": 0, "level": 0 });
                    op.entry("rangeWheels").or_insert_with(|| {
                        serde_json::json!([still.clone(), still.clone(), still])
                    });
                }
            });
        }
        if version == 17 {
            // v18 replaces the serial corrector's channel gains (`warmth`, `tint`, in
            // thousandths of a stop) with a white balance in kelvin and Adobe tint. The
            // colour the old gains made neutral is made neutral again, and the exposure
            // keeps its grey where it was.
            for_each_clip(value, |clip| {
                let nodes = clip
                    .get_mut("colorNodes")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for node in nodes {
                    let Some(op) = node.get_mut("operation").and_then(Value::as_object_mut) else {
                        continue;
                    };
                    if op.get("type").and_then(Value::as_str) != Some("serial") {
                        continue;
                    }
                    let read = |key: &str| {
                        op.get(key)
                            .and_then(Value::as_i64)
                            .and_then(|n| i32::try_from(n).ok())
                            .unwrap_or(0)
                    };
                    let (warmth, tint, exposure) = (read("warmth"), read("tint"), read("exposure"));
                    let (kelvin, tint, more) =
                        crate::white_balance::from_channel_gains(warmth, tint);
                    op.remove("warmth");
                    op.insert("temperature".into(), Value::from(kelvin));
                    op.insert("tint".into(), Value::from(tint));
                    op.insert(
                        "exposure".into(),
                        Value::from((exposure + more).clamp(-16000, 16000)),
                    );
                }
            });
        }
        if version == 13 {
            // A sequence created before colour management must use the original renderer.
            if let Some(sequences) = value["sequences"].as_array_mut() {
                for sequence in sequences {
                    if let Some(sequence) = sequence.as_object_mut() {
                        sequence.remove("managedColor");
                    }
                }
            }
        }
        if version == 12 {
            for_each_clip(value, |clip| {
                clip.entry("colorNodes")
                    .or_insert_with(|| Value::Array(Vec::new()));
            });
        }
        if version == 11 {
            for_each_clip(value, |clip| {
                // v12 lets a clip's speed change across it. Every clip before that
                // played at one speed.
                clip.entry("ramp").or_insert_with(|| Value::from(0));
            });
        }
        // v26 records on each file what its camera said it was shot in, and lays a
        // clip in with a transform in and a transform out. Nothing already written
        // changes: a file in the bin says nothing about its camera until it is probed
        // again, and a clip already in a timeline keeps the chain it has, which on an
        // ungraded clip is none and passes the picture through either way.
        // v17 adds Rec.709-A as a space a conversion or a LUT can name. Nothing
        // already written names it.
        // v16 adds a managed delivery encoded for macOS (Rec.709-A). Nothing already
        // written changes: every managed sequence keeps the delivery it had.
        // v15 lets a title name its font. Nothing already written changes: a title
        // without one is drawn in the default font, as every title was.
        // v6 added the text effect and changed nothing that was already written. It
        // is a version of its own so that a build from before it says a project with
        // a title in it is too new, rather than that it is damaged.
        version += 1;
    }
    value["schemaVersion"] = Value::from(SCHEMA_VERSION);
}

/// v4 gave every clip a speed, two fades, a level and a list of effects. Written out
/// with the values a clip had before any of them existed (its own speed, no fades,
/// unchanged level, nothing applied), so an old project plays exactly as it did.
fn migrate_v3_to_v4(value: &mut Value) {
    for_each_clip(value, |clip| {
        clip.entry("speed").or_insert_with(|| Value::from(MILLI));
        clip.entry("fadeIn").or_insert_with(|| Value::from(0));
        clip.entry("fadeOut").or_insert_with(|| Value::from(0));
        clip.entry("gain").or_insert_with(|| Value::from(0));
        clip.entry("effects")
            .or_insert_with(|| Value::Array(Vec::new()));
    });
}

/// Every clip object in a project document, whatever version it is.
/// v23 is DaVinci Resolve's unmanaged model: a sequence has a timeline colour space
/// and nothing is converted that a node does not convert. A managed sequence becomes
/// one graded in DaVinci Wide Gamut / Intermediate. A conversion names a colour space
/// and a gamma on each side, where it named one combined space and could leave its
/// input to follow what arrived; a LUT forgets what it expected and produced. The
/// spaces that are no longer offered become DaVinci Wide Gamut / Intermediate. Grades
/// are not kept looking the same across this: the picture path itself changed.
fn migrate_v22_to_v23(value: &mut Value) {
    // (colour space, gamma) for each of the old combined spaces.
    fn pair(old: Option<&str>) -> Option<(String, String)> {
        let (space, gamma) = match old? {
            "sonySLog3SGamut3Cine" => ("sGamut3Cine", "sLog3"),
            "sonySLog3SGamut3" => ("sGamut3", "sLog3"),
            "finishedRec709" => ("rec709", "gamma24"),
            "srgbGraphic" => ("rec709", "srgb"),
            "rec709A" => ("rec709", "rec709A"),
            _ => ("daVinciWideGamut", "daVinciIntermediate"),
        };
        Some((space.to_string(), gamma.to_string()))
    }
    if let Some(sequences) = value["sequences"].as_array_mut() {
        for sequence in sequences.iter_mut().filter_map(Value::as_object_mut) {
            let managed = sequence.remove("managedColor").filter(|v| !v.is_null());
            if managed.is_some() {
                sequence.insert(
                    "timelineColor".into(),
                    serde_json::json!({ "space": "daVinciWideGamut", "gamma": "daVinciIntermediate" }),
                );
            }
        }
    }
    for_each_clip(value, |clip| {
        let nodes = clip
            .get_mut("colorNodes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        // What the chain is in as it goes: a camera's S-Log3 until a conversion says.
        let mut arriving = ("sGamut3Cine".to_string(), "sLog3".to_string());
        for node in nodes {
            let Some(op) = node.get_mut("operation").and_then(Value::as_object_mut) else {
                continue;
            };
            match op.get("type").and_then(Value::as_str) {
                Some("conversion") => {
                    // A node already written with a space and a gamma on each side is
                    // not an old node: a document saved by a later build and labelled
                    // with an old version reaches this, and rewriting it would throw
                    // away what it says. What it leaves behind is still followed.
                    let named = |key: &str| op.get(key).and_then(Value::as_str).map(str::to_string);
                    if let (Some(space), Some(gamma)) = (named("outputSpace"), named("outputGamma"))
                    {
                        arriving = (space, gamma);
                        continue;
                    }
                    let input =
                        pair(op.get("input").and_then(Value::as_str)).unwrap_or(arriving.clone());
                    let output = pair(op.get("output").and_then(Value::as_str)).unwrap_or((
                        "daVinciWideGamut".to_string(),
                        "daVinciIntermediate".to_string(),
                    ));
                    // Into Rec.709 from anything wider is where highlights need room.
                    let mapped = output.0 == "rec709" && input.0 != "rec709";
                    op.remove("input");
                    op.remove("output");
                    op.insert("inputSpace".into(), input.0.into());
                    op.insert("inputGamma".into(), input.1.into());
                    op.insert("outputSpace".into(), output.0.clone().into());
                    op.insert("outputGamma".into(), output.1.clone().into());
                    op.insert(
                        "toneMapping".into(),
                        if mapped { "simple" } else { "none" }.into(),
                    );
                    arriving = output;
                }
                Some("look") => {
                    if let Some(file) = op.get_mut("file").and_then(Value::as_object_mut) {
                        file.remove("input");
                        file.remove("output");
                    }
                }
                _ => {}
            }
        }
    });
}

/// The v21 fold of a v20 serial corrector's Creative section, in place. Returns the
/// LUT node operation its look becomes, if it had one.
fn fold_creative(op: &mut serde_json::Map<String, Value>) -> Option<Value> {
    let creative = op.remove("creative").unwrap_or(Value::Null);
    let number =
        |v: &Value, key: &str, default: i64| v.get(key).and_then(Value::as_i64).unwrap_or(default);
    let saturation = number(&creative, "saturation", 1000);
    if let Some(grade) = op.get_mut("grade").and_then(Value::as_object_mut) {
        let basic = grade
            .get("saturation")
            .and_then(Value::as_i64)
            .unwrap_or(1000);
        grade.insert(
            "saturation".into(),
            Value::from((basic * saturation / 1000).clamp(0, 3000)),
        );
    }
    let tone = op.entry("tone").or_insert_with(
        || serde_json::json!({ "highlights": 0, "shadows": 0, "whites": 0, "blacks": 0 }),
    );
    if let Some(tone) = tone.as_object_mut() {
        tone.insert(
            "fadedFilm".into(),
            Value::from(number(&creative, "fadedFilm", 0).clamp(0, 1000)),
        );
    }
    // A tint and a wheel on the same range are gains about 1 along their hues; to first
    // order they add as vectors, so the wheel takes their sum.
    let balance = number(&creative, "tintBalance", 0) as f64 / 1000.0;
    let tints = [
        ("shadowTint", 0usize, (1.0 - balance).min(1.0)),
        ("highlightTint", 2usize, (1.0 + balance).min(1.0)),
    ];
    if let Some(wheels) = op.get_mut("rangeWheels").and_then(Value::as_array_mut) {
        for (key, index, weight) in tints {
            let tint = creative.get(key).cloned().unwrap_or(Value::Null);
            let strength = number(&tint, "strength", 0) as f64 * weight;
            let Some(wheel) = wheels.get_mut(index).and_then(Value::as_object_mut) else {
                continue;
            };
            if strength <= 0.0 {
                continue;
            }
            let vector = |hue: f64, strength: f64| {
                let r = hue.to_radians();
                (strength * r.cos(), strength * r.sin())
            };
            let own = vector(
                wheel.get("hue").and_then(Value::as_f64).unwrap_or(0.0),
                wheel.get("strength").and_then(Value::as_f64).unwrap_or(0.0),
            );
            let added = vector(number(&tint, "hue", 0) as f64, strength);
            let (x, y) = (own.0 + added.0, own.1 + added.1);
            let hue = (y.atan2(x).to_degrees().round() as i64).rem_euclid(360);
            wheel.insert("hue".into(), Value::from(hue));
            wheel.insert(
                "strength".into(),
                Value::from((x.hypot(y).round() as i64).min(1000)),
            );
        }
    }
    let look = op.remove("look")?;
    Some(serde_json::json!({
        "type": "look",
        "file": look,
        "intensity": number(&creative, "intensity", 1000).clamp(0, 1000),
    }))
}

fn for_each_clip(value: &mut Value, mut f: impl FnMut(&mut serde_json::Map<String, Value>)) {
    let sequences = value
        .get_mut("sequences")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten();
    for sequence in sequences {
        let tracks = sequence
            .get_mut("tracks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        for track in tracks {
            let clips = track
                .get_mut("clips")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten();
            for clip in clips {
                if let Some(clip) = clip.as_object_mut() {
                    f(clip);
                }
            }
        }
    }
}

/// v3 gave every clip a transform. Written out rather than left to a serde default, so a
/// document in the editor is always in the current shape and a v3 file missing the field
/// is a real error rather than a silent identity.
fn migrate_v2_to_v3(value: &mut Value) {
    let identity = serde_json::to_value(Transform::IDENTITY).expect("a transform serializes");
    for_each_clip(value, |clip| {
        // A v1 file arrives here having already been through v2, where the test
        // fixture may have supplied a transform; do not overwrite it.
        clip.entry("transform").or_insert_with(|| identity.clone());
    });
}

/// v1 held one `sequence`; v2 holds a list of them (ADR-0004). The single sequence
/// becomes the first, so an existing project opens on the timeline it was saved with.
fn migrate_v1_to_v2(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if let Some(sequence) = object.remove("sequence") {
        object.insert("sequences".into(), Value::Array(vec![sequence]));
    }
}

pub fn load(path: &Path) -> Result<Project, PersistError> {
    if fs::metadata(path)?.len() > MAX_PROJECT_BYTES {
        return Err(PersistError::TooLarge);
    }
    from_json(&fs::read_to_string(path)?)
}

/// Write atomically: a crash mid-save leaves the previous file intact.
///
/// Write the whole document to a temporary file beside the target, flush it to the
/// disk, then rename it over the target and flush the rename itself. Every step has to
/// be there: without the first flush the rename can land before the bytes do, and
/// without the second the directory entry can still be pointing at neither file after a
/// power cut. A failed write takes its temporary file with it.
pub fn save(project: &Project, path: &Path) -> Result<(), PersistError> {
    project.validate()?;
    let json = to_json(project)?;
    let temp = temp_path(path);
    if let Err(error) = write_all_synced(&temp, json.as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    fs::rename(&temp, path)?;
    sync_parent(path);
    Ok(())
}

fn write_all_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Best effort: a platform that will not open a directory for syncing (Windows) has
/// still done the rename, and the save is no worse off than before.
fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    /// The claim another program would hold: the same file, opened and locked apart
    /// from this process's own claims.
    fn foreign_claim(project: &Path, holder: &str) -> std::fs::File {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(ProjectLock::path_for(project))
            .unwrap();
        file.try_lock().expect("nobody holds it yet");
        write!(file, r#"{{"pid":4242,"holder":"{holder}"}}"#).unwrap();
        file
    }

    #[test]
    fn a_project_another_program_has_open_is_refused_and_freed_when_it_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Cut.studio");
        let other = foreign_claim(&project, "studio-mcp");
        match ProjectLock::acquire(&project, "Studio") {
            Err(PersistError::Locked {
                holder,
                pid,
                socket,
            }) => {
                assert_eq!(holder, "studio-mcp");
                assert_eq!(pid, 4242);
                // A holder that only has the file open says nothing about a socket.
                assert_eq!(socket, None);
            }
            other => panic!("should be refused, got {other:?}"),
        }
        // Closing it is letting go, as a program that ends does, however it ends.
        drop(other);
        let lock = ProjectLock::acquire(&project, "Studio").expect("free once let go");
        drop(lock);
    }

    #[test]
    fn a_holder_that_serves_the_catalogue_says_where_in_its_claim() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Cut.studio");
        let socket = dir.path().join("studio.sock");
        // Written by hand, as another process's claim: this one answers on a socket.
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(ProjectLock::path_for(&project))
            .unwrap();
        file.try_lock().expect("nobody holds it yet");
        {
            use std::io::Write;
            let record = serde_json::json!({
                "pid": 7, "holder": "Studio", "socket": socket.display().to_string(),
            });
            write!(file, "{record}").unwrap();
        }
        match ProjectLock::acquire(&project, "studio-mcp") {
            Err(PersistError::Locked { socket: said, .. }) => {
                assert_eq!(said.as_deref(), Some(socket.display().to_string().as_str()));
            }
            other => panic!("should be refused, got {other:?}"),
        }
    }

    #[test]
    fn opening_the_same_project_again_in_one_program_keeps_it_claimed() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Cut.studio");
        let first = ProjectLock::acquire(&project, "Studio").unwrap();
        let again = ProjectLock::acquire(&project, "Studio").unwrap();
        // The first session going, as it does when a project is opened again, must not
        // let the claim go while the second still has it.
        drop(first);
        let probe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(ProjectLock::path_for(&project))
            .unwrap();
        assert!(
            matches!(probe.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
            "still held by the second claim"
        );
        drop(again);
        assert!(probe.try_lock().is_ok(), "let go with the last claim");
    }

    use super::*;
    use crate::edit::{EditCommand, TrackChoice};
    use crate::history::Editor;
    use crate::testing::{media_with_av, project_with};

    fn edited_project() -> Project {
        let project = project_with(vec![media_with_av(10)]);
        let (media_id, v1, a1) = (
            project.media[0].id,
            project.first_sequence().tracks[0].id,
            project.first_sequence().tracks[1].id,
        );
        let sequence_id = project.first_sequence().id;
        let mut editor = Editor::new(project);
        editor
            .apply(&EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start: 12,
                source_start: 6,
                duration: Some(48),
                video_track: TrackChoice::Track(v1),
                audio_track: TrackChoice::Track(a1),
            })
            .unwrap();
        editor.project().clone()
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.studio");
        let project = edited_project();
        save(&project, &path).unwrap();
        assert_eq!(load(&path).unwrap(), project);
        assert!(!temp_path(&path).exists());
    }

    #[test]
    fn rejects_file_from_newer_schema() {
        let mut value = serde_json::to_value(edited_project()).unwrap();
        value["schemaVersion"] = Value::from(SCHEMA_VERSION + 1);
        let err = from_json(&value.to_string()).unwrap_err();
        assert!(matches!(err, PersistError::FromTheFuture(_)));
    }

    #[test]
    fn rejects_structurally_invalid_document() {
        let mut value = serde_json::to_value(edited_project()).unwrap();
        // Make the video clip overlap itself by pushing a duplicate.
        let clip = value["sequences"][0]["tracks"][0]["clips"][0].clone();
        value["sequences"][0]["tracks"][0]["clips"]
            .as_array_mut()
            .unwrap()
            .push(clip);
        assert!(from_json(&value.to_string()).is_err());
    }

    #[test]
    fn migrates_a_v1_document_to_one_sequence() {
        // v1 held a single `sequence`. Rewrite a current document into that shape and
        // check it comes back as a one-element list rather than being rejected.
        let mut value = serde_json::to_value(edited_project()).unwrap();
        let object = value.as_object_mut().unwrap();
        let sequence = object.remove("sequences").unwrap()[0].clone();
        object.insert("sequence".into(), sequence);
        object.insert("schemaVersion".into(), Value::from(1));

        let project = from_json(&value.to_string()).expect("v1 document should migrate");
        assert_eq!(project.schema_version, SCHEMA_VERSION);
        assert_eq!(project.sequences.len(), 1);
        assert!(
            project.first_sequence().clips().next().is_some(),
            "clips survive"
        );
    }

    #[test]
    fn migrates_a_v2_document_by_giving_every_clip_an_identity_transform() {
        let mut value = serde_json::to_value(edited_project()).unwrap();
        for track in value["sequences"][0]["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("transform");
            }
        }
        value["schemaVersion"] = Value::from(2);

        let project = from_json(&value.to_string()).expect("v2 document should migrate");
        assert_eq!(project.schema_version, SCHEMA_VERSION);
        let mut clips = project.first_sequence().clips().peekable();
        assert!(clips.peek().is_some(), "clips survive");
        for (_, clip) in clips {
            assert!(clip.transform.is_identity(), "{:?}", clip.transform);
        }
    }

    #[test]
    fn a_v3_document_missing_a_transform_is_rejected() {
        // Not a serde default: a file claiming to be current has to be current.
        let mut value = serde_json::to_value(edited_project()).unwrap();
        value["sequences"][0]["tracks"][0]["clips"][0]
            .as_object_mut()
            .unwrap()
            .remove("transform");
        assert!(matches!(
            from_json(&value.to_string()).unwrap_err(),
            PersistError::Parse(_)
        ));
    }

    const V4_CLIP_FIELDS: [&str; 5] = ["speed", "fadeIn", "fadeOut", "gain", "effects"];

    /// A current document with the fields a version before 4 never had taken out of
    /// every clip, the way an old file on disk looks.
    fn without_v4_fields(project: &Project) -> Value {
        let mut value = serde_json::to_value(project).unwrap();
        for sequence in value["sequences"].as_array_mut().unwrap() {
            for track in sequence["tracks"].as_array_mut().unwrap() {
                for clip in track["clips"].as_array_mut().unwrap() {
                    for field in V4_CLIP_FIELDS {
                        clip.as_object_mut().unwrap().remove(field);
                    }
                }
            }
        }
        value
    }

    #[test]
    fn migrates_a_v3_document_by_giving_every_clip_normal_speed_no_fades_no_gain_and_no_effects() {
        let original = edited_project();
        let mut value = without_v4_fields(&original);
        value["schemaVersion"] = Value::from(3);

        let project = from_json(&value.to_string()).expect("v3 document should migrate");
        assert_eq!(project.schema_version, SCHEMA_VERSION);
        let mut clips = project.first_sequence().clips().peekable();
        assert!(clips.peek().is_some(), "clips survive");
        for (_, clip) in clips {
            assert_eq!(clip.speed, MILLI);
            assert_eq!((clip.fade_in, clip.fade_out), (0, 0));
            assert_eq!(clip.gain, 0);
            assert!(clip.effects.is_empty());
        }
        // Nothing else moved: the migrated document is the one that was saved.
        assert_eq!(project, original);
    }

    #[test]
    fn a_migration_does_not_overwrite_a_field_the_clip_already_has() {
        // A document that claims to be v3 but already carries a speed keeps it, as the
        // v3 migration does for a transform.
        let mut value = without_v4_fields(&edited_project());
        // Both halves of the linked pair, which have to agree.
        for track in 0..2 {
            value["sequences"][0]["tracks"][track]["clips"][0]["speed"] = Value::from(500);
        }
        value["schemaVersion"] = Value::from(3);
        let project = from_json(&value.to_string()).unwrap();
        assert_eq!(project.first_sequence().tracks[0].clips[0].speed, 500);
    }

    #[test]
    fn migrates_a_v24_dissolve_to_a_cross_dissolve_that_starts_on_its_cut() {
        let mut value: Value = serde_json::from_str(&to_json(&edited_project()).unwrap()).unwrap();
        for track in value["sequences"][0]["tracks"].as_array_mut().unwrap() {
            for (index, clip) in track["clips"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                let clip = clip.as_object_mut().unwrap();
                clip.remove("transitionIn");
                clip.insert("dissolveIn".into(), Value::Bool(index == 0));
                if index == 0 {
                    clip.insert("fadeIn".into(), Value::from(1));
                }
            }
        }
        value["schemaVersion"] = Value::from(24);
        let project = from_json(&value.to_string()).expect("a v24 document should migrate");
        let clips = &project.first_sequence().tracks[0].clips;
        assert_eq!(
            clips[0].transition_in,
            Some(crate::model::Transition {
                kind: crate::model::TransitionKind::CrossDissolve,
                cut: 0
            })
        );
        assert!(clips.iter().skip(1).all(|c| c.transition_in.is_none()));
    }

    #[test]
    fn migrates_a_v26_document_by_giving_it_no_scenes() {
        let mut value: Value = serde_json::from_str(&to_json(&edited_project()).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("scenes");
        value["schemaVersion"] = Value::from(26);
        let project = from_json(&value.to_string()).expect("a v26 document should migrate");
        assert!(project.scenes.is_empty());
        assert_eq!(project.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn migrates_a_v27_document_by_giving_its_scenes_no_background() {
        let mut project = edited_project();
        project.scenes.push(crate::scene::Scene::new("Scene 1"));
        let mut value: Value = serde_json::from_str(&to_json(&project).unwrap()).unwrap();
        value["scenes"][0]
            .as_object_mut()
            .unwrap()
            .remove("background");
        value["schemaVersion"] = Value::from(27);
        let migrated = from_json(&value.to_string()).expect("a v27 document should migrate");
        assert_eq!(migrated.scenes[0].background, None);
        assert_eq!(migrated.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn a_scene_and_a_clip_that_plays_it_round_trip_through_a_file() {
        let mut project = edited_project();
        let scene = crate::scene::Scene::new("Scene 1");
        let scene_id = scene.id;
        project.scenes.push(scene);
        project.first_sequence_mut().tracks[0]
            .clips
            .push(crate::model::Clip::placed(
                "3D",
                1000,
                24,
                None,
                crate::model::ClipSource::Scene {
                    scene_id,
                    source_start: 0,
                },
            ));
        let read = from_json(&to_json(&project).unwrap()).expect("a scene document loads");
        assert_eq!(read, project);
    }

    #[test]
    fn migrates_a_v1_document_all_the_way_to_the_current_shape() {
        // v1 held one `sequence` and its clips had neither a transform nor anything
        // added since.
        let original = edited_project();
        let mut value = without_v4_fields(&original);
        for track in value["sequences"][0]["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("transform");
            }
        }
        let object = value.as_object_mut().unwrap();
        let sequence = object.remove("sequences").unwrap()[0].clone();
        object.insert("sequence".into(), sequence);
        object.insert("schemaVersion".into(), Value::from(1));

        let project = from_json(&value.to_string()).expect("v1 document should migrate");
        assert_eq!(project.schema_version, SCHEMA_VERSION);
        assert_eq!(project, original);
    }

    #[test]
    fn a_v4_document_missing_a_new_clip_field_is_rejected() {
        // Not a serde default: a file claiming to be current has to be current.
        for field in V4_CLIP_FIELDS {
            let mut value = serde_json::to_value(edited_project()).unwrap();
            value["sequences"][0]["tracks"][0]["clips"][0]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                matches!(
                    from_json(&value.to_string()).unwrap_err(),
                    PersistError::Parse(_)
                ),
                "{field}"
            );
        }
    }

    #[test]
    fn speed_fades_gain_and_effects_round_trip_through_a_file() {
        use crate::effect::Effect;
        let mut project = edited_project();
        let video = project.first_sequence().tracks[0].clips[0].id;
        let audio = project.first_sequence().tracks[1].clips[0].id;
        let mut editor = Editor::new(project);
        for command in [
            EditCommand::SetClipsSpeed {
                clip_ids: vec![video],
                speed: 2000,
            },
            EditCommand::SetClipsFade {
                clip_ids: vec![video],
                fade_in: Some(3),
                fade_out: Some(4),
            },
            EditCommand::SetClipsGain {
                clip_ids: vec![audio],
                gain: -6000,
            },
            EditCommand::SetClipsEffect {
                clip_ids: vec![video],
                effect: Effect::Blur { radius: 2500 },
            },
            EditCommand::SetClipsEffect {
                clip_ids: vec![audio],
                effect: Effect::Pan { balance: -250 },
            },
        ] {
            editor.apply(&command).unwrap();
        }
        project = editor.project().clone();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.studio");
        save(&project, &path).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded, project);
        let clip = &loaded.first_sequence().tracks[0].clips[0];
        assert_eq!((clip.speed, clip.fade_in, clip.fade_out), (2000, 3, 4));
    }
    #[test]
    fn rejects_missing_version() {
        assert!(matches!(
            from_json("{}").unwrap_err(),
            PersistError::MissingVersion
        ));
    }

    #[test]
    fn saving_again_replaces_the_file_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.studio");
        let mut project = edited_project();
        save(&project, &path).unwrap();
        project.name = "Second pass".into();
        save(&project, &path).unwrap();
        assert_eq!(load(&path).unwrap().name, "Second pass");
        assert!(!temp_path(&path).exists());
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["cut.studio"]);
    }

    #[test]
    fn a_rejected_save_leaves_the_previous_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.studio");
        let good = edited_project();
        save(&good, &path).unwrap();

        // Invalid: a project keeps at least one sequence.
        let mut bad = good.clone();
        bad.sequences.clear();
        assert!(matches!(save(&bad, &path), Err(PersistError::Invalid(_))));

        assert_eq!(load(&path).unwrap(), good, "the good file is still there");
        assert!(
            !temp_path(&path).exists(),
            "and no half-written temp beside it"
        );
    }

    #[test]
    fn a_save_that_cannot_be_written_reports_it_rather_than_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("no such folder").join("cut.studio");
        assert!(matches!(
            save(&edited_project(), &path),
            Err(PersistError::Io(_))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn writing_what_was_read_gives_the_same_bytes() {
        // Save, load, save: a file that goes through Studio untouched comes out
        // identical, so a project in version control does not churn on every open.
        let project = edited_project();
        let once = to_json(&project).unwrap();
        let twice = to_json(&from_json(&once).unwrap()).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn rejects_a_truncated_file() {
        let text = to_json(&edited_project()).unwrap();
        let half = &text[..text.len() / 2];
        assert!(matches!(
            from_json(half).unwrap_err(),
            PersistError::Parse(_)
        ));
    }

    #[test]
    fn rejects_a_file_that_is_not_json() {
        assert!(matches!(
            from_json("this is not a project").unwrap_err(),
            PersistError::Parse(_)
        ));
    }

    #[test]
    fn rejects_a_document_missing_a_required_field() {
        let mut value = serde_json::to_value(edited_project()).unwrap();
        value.as_object_mut().unwrap().remove("sequences");
        assert!(matches!(
            from_json(&value.to_string()).unwrap_err(),
            PersistError::Parse(_)
        ));
    }

    #[test]
    fn rejects_a_file_over_the_size_cap_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.studio");
        // Sparse, so the test costs no disk: the cap is checked from the metadata.
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_PROJECT_BYTES + 1).unwrap();
        drop(file);
        assert!(matches!(load(&path).unwrap_err(), PersistError::TooLarge));
    }

    #[test]
    fn reports_a_missing_file_rather_than_panicking() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            load(&dir.path().join("gone.studio")).unwrap_err(),
            PersistError::Io(_)
        ));
    }

    /// Fields this build does not know are dropped rather than refused. A file from a
    /// newer build is already turned away by its `schemaVersion`, so what is left here
    /// is a hand-edited file, and opening it beats refusing it.
    #[test]
    fn ignores_a_field_it_does_not_know() {
        let project = edited_project();
        let mut value = serde_json::to_value(&project).unwrap();
        value["somethingElse"] = Value::from("from a plugin that does not exist");
        assert_eq!(
            from_json(&value.to_string()).expect("opens anyway"),
            project
        );
    }

    #[test]
    fn a_name_in_any_script_survives_the_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.studio");
        let mut project = edited_project();
        project.name = "Sydney ツアー 🎬 recap".into();
        project.media[0].path = "/footage/día uno/A001_C004 \"take 2\".mov".into();
        save(&project, &path).unwrap();
        assert_eq!(load(&path).unwrap(), project);
    }

    #[test]
    fn migrating_is_idempotent_at_the_current_version() {
        let value = serde_json::to_value(edited_project()).unwrap();
        let mut migrated = value.clone();
        migrate(&mut migrated, SCHEMA_VERSION);
        assert_eq!(migrated, value);
    }
}
