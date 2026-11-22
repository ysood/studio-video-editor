//! Serial corrections are ordered by the editor, and neutral nodes remain editable.

use crate::color_management::{ColorSpace, Encoding, Gamma, TimelineColor, ToneMapping, DELIVERY};
use crate::effect::{lut_path_ok, Grade, Tone};
use crate::ids::ColorNodeId;
use crate::units::Milli;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ColorNode {
    pub id: ColorNodeId,
    pub name: String,
    pub enabled: bool,
    pub operation: ColorOperation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub enum ColorOperation {
    /// A single corrector. Tools have a fixed processing order within each node.
    Serial {
        /// Thousandths of a stop, on scene-linear light.
        exposure: Milli,
        /// The light the shot is corrected from, in kelvin, 1000 to 15000: 6500 changes
        /// nothing, lower makes the picture cooler. A CAT02 chromatic adaptation.
        temperature: i32,
        /// Green to magenta in Lightroom's units, -150 to 150 (3000 to one Duv): positive
        /// makes the picture more magenta.
        tint: i32,
        pivot: Milli,
        grade: Grade,
        wheels: [ColorWheel; 4],
        /// Highlights, shadows, whites, blacks and faded film, applied after contrast.
        tone: ToneRanges,
        /// Master, red, green and blue control points in thousandths.
        curves: Box<[Vec<CurvePoint>; 4]>,
        /// Hue and saturation curves, applied after the RGB curves.
        #[serde(rename = "hueCurves")]
        #[ts(rename = "hueCurves")]
        hue_curves: Box<HueCurves>,
        /// Shadows, midtones and highlights wheels, applied after the curves.
        #[serde(rename = "rangeWheels")]
        #[ts(rename = "rangeWheels")]
        range_wheels: [RangeWheel; 3],
    },
    /// A lookup table, applied to the numbers that reach it and blended with the
    /// picture before it by `intensity` (thousandths, 0 to 1000). Without a file yet it
    /// passes the picture through.
    Look {
        file: Option<LutFile>,
        intensity: u16,
    },
    /// A colour space transform: the numbers that reach it are read as the input
    /// colour space and gamma and written as the output's.
    #[serde(rename_all = "camelCase")]
    Conversion {
        input_space: ColorSpace,
        input_gamma: Gamma,
        output_space: ColorSpace,
        output_gamma: Gamma,
        tone_mapping: ToneMapping,
    },
    Balance {
        shadows: ColorWheel,
        midtones: ColorWheel,
        highlights: ColorWheel,
    },
    Correction {
        grade: Grade,
    },
    Curves {
        master: Tone,
        red: Tone,
        green: Tone,
        blue: Tone,
    },
    Lut {
        path: String,
    },
}

/// A lookup table file and what was in it when it was chosen. A table maps whatever
/// numbers reach it; feeding it the ones it was made for is the chain's job, as a
/// colour space transform before it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LutFile {
    pub path: String,
    pub sha256: String,
}

impl LutFile {
    fn valid(&self) -> bool {
        lut_path_ok(&self.path)
            && !self.path.chars().any(char::is_control)
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }
}

/// Ordered coordinates of an editable custom curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CurvePoint {
    pub x: u16,
    pub y: u16,
}

fn valid_curve(points: &[CurvePoint]) -> bool {
    (2..=32).contains(&points.len())
        && points.first().is_some_and(|p| p.x == 0)
        && points.last().is_some_and(|p| p.x == 1000)
        && points.iter().all(|p| p.y <= 1000)
        && points.windows(2).all(|pair| pair[0].x < pair[1].x)
}

/// Lumetri's tone ranges, each in tenths from -1000 to 1000 (shown as -100 to 100).
/// Each is OpenColorIO's `GradingToneTransform` range of the same name, in its log
/// style on the numbers that reach the corrector, with -100 to 100 spanning the range OpenColorIO allows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ToneRanges {
    pub highlights: i32,
    pub shadows: i32,
    pub whites: i32,
    pub blacks: i32,
    /// A lifted, milky black, tenths from 0 to 1000 (shown as 0 to 100). Lumetri's
    /// Creative control; built as the black end of a master curve raised.
    pub faded_film: i32,
}

impl ToneRanges {
    fn valid(&self) -> bool {
        [self.highlights, self.shadows, self.whites, self.blacks]
            .iter()
            .all(|v| (-1000..=1000).contains(v))
            && (0..=1000).contains(&self.faded_film)
    }
}

/// Lumetri's hue and saturation curves, each OpenColorIO's `GradingHueCurveTransform`
/// curve of the same name, in its log style on the numbers that reach the corrector. An empty curve changes
/// nothing. Points run 0 to 1000 across the axis (hue as OpenColorIO measures it, red at
/// a sixth of the way round) and 0 to 1000 up it, 500 changing nothing: a gain of 0 to
/// 2 for the saturation and luma curves, a shift of half a turn either way for hue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct HueCurves {
    pub hue_sat: Vec<CurvePoint>,
    pub hue_hue: Vec<CurvePoint>,
    pub hue_lum: Vec<CurvePoint>,
    pub lum_sat: Vec<CurvePoint>,
    pub sat_sat: Vec<CurvePoint>,
}

impl HueCurves {
    fn all(&self) -> [&Vec<CurvePoint>; 5] {
        [
            &self.hue_sat,
            &self.hue_hue,
            &self.hue_lum,
            &self.lum_sat,
            &self.sat_sat,
        ]
    }
}

fn valid_hue_curve(points: &[CurvePoint]) -> bool {
    (points.is_empty() || (2..=16).contains(&points.len()))
        && points.iter().all(|p| p.x <= 1000 && p.y <= 1000)
        && points.windows(2).all(|pair| pair[0].x < pair[1].x)
}

/// A shadows, midtones or highlights wheel: its colour as hue in degrees and strength
/// in thousandths, and its level in tenths from -1000 to 1000 (shown as -100 to 100).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RangeWheel {
    pub hue: u16,
    pub strength: u16,
    pub level: i32,
}

impl RangeWheel {
    fn valid(&self) -> bool {
        self.hue < 360 && self.strength <= 1000 && (-1000..=1000).contains(&self.level)
    }
}

/// Hue in degrees around the wheel and strength in thousandths from its center.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ColorWheel {
    pub hue: u16,
    pub strength: u16,
}

impl ColorWheel {
    pub fn channels(self) -> [i32; 3] {
        [0.0, 120.0, 240.0].map(|angle| {
            ((f64::from(self.hue) - angle).to_radians().cos() * f64::from(self.strength)).round()
                as i32
        })
    }
}

pub const MAX_COLOR_NODES: usize = 64;

impl ColorNode {
    /// Whether this node leaves the numbers exactly as they arrived, so that nothing
    /// has to be worked out for it.
    ///
    /// A clip laid in a timeline starts with a transform in and a transform out, and on
    /// footage that is already what it will be delivered as both of them convert
    /// between a space and itself. That is most footage, and a picture that passes
    /// through untouched must cost what it costs today: no table baked for it, and a
    /// cut that is only a trim still copied rather than encoded.
    ///
    /// A transform between a space and itself is one of these: the numbers are read on
    /// the curve they are already on and written back on it, and tone mapping has
    /// nothing to fit, since it only acts where the output holds less light than the
    /// input. So is a look with no file chosen yet, or one mixed in at nothing.
    pub fn is_no_op(&self) -> bool {
        if !self.enabled {
            return true;
        }
        match &self.operation {
            ColorOperation::Conversion {
                input_space,
                input_gamma,
                output_space,
                output_gamma,
                ..
            } => input_space == output_space && input_gamma == output_gamma,
            ColorOperation::Look { file, intensity } => file.is_none() || *intensity == 0,
            _ => false,
        }
    }
}

impl ColorNode {
    /// Whether this node is read against the sequence's timeline colour space, so that
    /// a clip carrying it has to be in a sequence that has one.
    ///
    /// A corrector's exposure and white balance are defined on light, and a look is
    /// fed whatever the chain leaves it, so both are part of a graded sequence. A
    /// transform that converts nothing is not: footage laid in as what it will be
    /// delivered as leaves its sequence exactly as ungraded as it was. The older
    /// colour effects are rendered as they always were and ask for nothing.
    pub fn needs_timeline_color(&self) -> bool {
        match &self.operation {
            ColorOperation::Conversion { .. } => !self.is_no_op(),
            ColorOperation::Serial { .. } | ColorOperation::Look { .. } => true,
            _ => false,
        }
    }
}

/// Whether a chain has to be graded against a timeline colour space.
pub fn needs_timeline_color(nodes: &[ColorNode]) -> bool {
    nodes.iter().any(ColorNode::needs_timeline_color)
}

/// The same chain laid out for another source, where it is still only the two
/// transforms a clip is laid in with: a clip nobody has graded yet follows what the
/// file turns out to have been shot in. `None` once anything has been changed on it,
/// so a grade is never rearranged under the person who made it.
///
/// Ids and names are kept, so a node that is open in the inspector stays open and one
/// that was renamed keeps its name.
pub fn relaid(nodes: &[ColorNode], from: Encoding, to: Encoding) -> Option<Vec<ColorNode>> {
    let laid_in = starting_chain(from);
    let unchanged = nodes.len() == laid_in.len()
        && nodes
            .iter()
            .zip(&laid_in)
            .all(|(node, start)| node.enabled && node.operation == start.operation);
    if !unchanged {
        return None;
    }
    Some(
        starting_chain(to)
            .into_iter()
            .zip(nodes)
            .map(|(laid, old)| ColorNode {
                id: old.id,
                name: old.name.clone(),
                ..laid
            })
            .collect(),
    )
}

/// Whether nothing has been done to a clip's colour: its chain is still the two
/// transforms it was laid in with, or it has none at all, as a clip from a project
/// older than those transforms does.
pub fn is_laid_in(nodes: &[ColorNode], source: Encoding) -> bool {
    nodes.is_empty() || relaid(nodes, source, source).is_some()
}

/// The nodes in a chain that do something, which is what has to be rendered.
pub fn effective(nodes: &[ColorNode]) -> impl Iterator<Item = &ColorNode> {
    nodes.iter().filter(|node| !node.is_no_op())
}

/// The nodes a clip is laid in with, as a grade is laid out in DaVinci Resolve: CST IN
/// from what the clip was shot in to where it is graded, and CST OUT from there to the
/// delivery.
///
/// Log footage is graded in DaVinci Wide Gamut / Intermediate and its highlights rolled
/// off on the way out. Anything else is graded as it is, which makes both transforms a
/// conversion between a space and itself: the picture is untouched, and the two nodes
/// are there to be filled in rather than to convert anything.
///
/// Tone mapping is on for both, as it is on a new transform in Resolve. It only acts
/// where the output cannot hold the input's light, which is the way out to Rec.709.
pub fn starting_chain(source: Encoding) -> Vec<ColorNode> {
    let graded = if source.gamma == Gamma::SLog3 {
        Encoding::from(TimelineColor::default())
    } else {
        DELIVERY
    };
    let node = |name: &str, from: Encoding, to: Encoding| ColorNode {
        id: ColorNodeId::new(),
        name: name.to_string(),
        enabled: true,
        operation: ColorOperation::Conversion {
            input_space: from.space,
            input_gamma: from.gamma,
            output_space: to.space,
            output_gamma: to.gamma,
            tone_mapping: ToneMapping::DaVinci,
        },
    };
    vec![
        node("CST IN", source, graded),
        node("CST OUT", graded, DELIVERY),
    ]
}

pub fn validate_chain(nodes: &[ColorNode]) -> Result<(), &'static str> {
    if nodes.len() > MAX_COLOR_NODES {
        return Err("a clip can have up to 64 color nodes");
    }
    let mut ids = HashSet::new();
    for node in nodes {
        if !ids.insert(node.id) {
            return Err("each color node on a clip needs its own id");
        }
        if node.name.trim().is_empty()
            || node.name.chars().count() > 64
            || node.name.chars().any(char::is_control)
        {
            return Err("a color node name needs 1 to 64 printable characters");
        }
        let valid = match &node.operation {
            ColorOperation::Serial {
                exposure,
                temperature,
                tint,
                pivot,
                grade,
                wheels,
                curves,
                tone,
                hue_curves,
                range_wheels,
            } => {
                (-16000..=16000).contains(exposure)
                    && crate::white_balance::KELVIN_RANGE.contains(temperature)
                    && crate::white_balance::TINT_RANGE.contains(tint)
                    && (0..=1000).contains(pivot)
                    && *grade == grade.clamped()
                    && wheels.iter().all(|w| w.hue < 360 && w.strength <= 1000)
                    && curves.iter().all(|p| valid_curve(p))
                    && tone.valid()
                    && hue_curves.all().iter().all(|p| valid_hue_curve(p))
                    && range_wheels.iter().all(RangeWheel::valid)
            }
            ColorOperation::Conversion { .. } => true,
            ColorOperation::Look { file, intensity } => {
                file.as_ref().is_none_or(LutFile::valid) && *intensity <= 1000
            }
            ColorOperation::Balance {
                shadows,
                midtones,
                highlights,
            } => [shadows, midtones, highlights]
                .iter()
                .all(|w| w.hue < 360 && w.strength <= 1000),
            ColorOperation::Correction { grade } => *grade == grade.clamped(),
            ColorOperation::Curves {
                master,
                red,
                green,
                blue,
            } => [master, red, green, blue]
                .into_iter()
                .all(|tone| *tone == tone.clamped()),
            ColorOperation::Lut { path } => lut_path_ok(path) && !path.contains(char::is_control),
        };
        if !valid {
            return Err("color node settings are outside their range or the LUT path is invalid");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_management::InputProfile;
    use crate::{persist, testing::sample_edit, EditCommand, Editor};
    #[test]
    fn a_v17_balance_in_channel_gains_migrates_to_kelvin_and_tint() {
        let mut legacy = serde_json::to_value(sample_edit()).unwrap();
        legacy["schemaVersion"] = 17.into();
        // A serial corrector belongs to a colour-managed sequence.
        legacy["sequences"][0]["managedColor"] = "aces20Rec709AV1".into();
        let identity = serde_json::json!([{ "x": 0, "y": 0 }, { "x": 1000, "y": 1000 }]);
        // A corrector warmed by 0.3 of a stop on red against blue, the old way.
        legacy["sequences"][0]["tracks"][0]["clips"][0]["colorNodes"] = serde_json::json!([{
            "id": ColorNodeId::new(),
            "name": "Warm",
            "enabled": true,
            "operation": {
                "type": "serial",
                "exposure": 0,
                "warmth": 300,
                "tint": 0,
                "pivot": 435,
                "grade": Grade::NEUTRAL,
                "wheels": [{ "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }],
                "curves": [identity.clone(), identity.clone(), identity.clone(), identity],
            },
        }]);
        let project = persist::from_json(&legacy.to_string()).expect("migrates and validates");
        let node = &project.first_sequence().tracks[0].clips[0].color_nodes[0];
        let ColorOperation::Serial {
            temperature, tint, ..
        } = node.operation
        else {
            panic!("still a serial corrector");
        };
        // A warmer picture is a correction from a bluer light: above the reference. AP1's
        // red against its blue does not run along the Planckian locus, so a little tint
        // comes with it; `white_balance` checks the colour is neutralised all the same.
        assert!(temperature > 6500, "{temperature} K");
        assert!(tint.abs() <= 40, "tint {tint}");
    }

    #[test]
    fn a_v20_creative_section_folds_into_the_corrector_and_its_look_becomes_a_node() {
        let mut legacy = serde_json::to_value(sample_edit()).unwrap();
        legacy["schemaVersion"] = 20.into();
        legacy["sequences"][0]["managedColor"] = "aces20Rec709AV1".into();
        let identity = serde_json::json!([{ "x": 0, "y": 0 }, { "x": 1000, "y": 1000 }]);
        let still = serde_json::json!({ "hue": 0, "strength": 0, "level": 0 });
        legacy["sequences"][0]["tracks"][0]["clips"][0]["colorNodes"] = serde_json::json!([{
            "id": ColorNodeId::new(),
            "name": "Grade",
            "enabled": false,
            "operation": {
                "type": "serial",
                "exposure": 0, "temperature": 6500, "tint": 0, "pivot": 435,
                "grade": { "brightness": 0, "contrast": 1000, "gamma": 1000, "saturation": 1200 },
                "wheels": [{ "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }, { "hue": 0, "strength": 0 }],
                "tone": { "highlights": 0, "shadows": 0, "whites": 0, "blacks": 0 },
                "creative": {
                    "intensity": 600, "fadedFilm": 250, "vibrance": 400, "saturation": 1500,
                    "shadowTint": { "hue": 200, "strength": 400 },
                    "highlightTint": { "hue": 40, "strength": 300 },
                    "tintBalance": 0,
                },
                "curves": [identity.clone(), identity.clone(), identity.clone(), identity],
                "hueCurves": { "hueSat": [], "hueHue": [], "hueLum": [], "lumSat": [], "satSat": [] },
                "rangeWheels": [still.clone(), still.clone(), still],
                "look": {
                    "path": "/luts/film.cube",
                    "input": "daVinciIntermediate",
                    "output": "daVinciIntermediate",
                    "sha256": "a".repeat(64),
                },
            },
        }]);
        let project = persist::from_json(&legacy.to_string()).expect("migrates and validates");
        let nodes = &project.first_sequence().tracks[0].clips[0].color_nodes;
        assert_eq!(
            nodes.len(),
            2,
            "the look is a node of its own, after the corrector"
        );
        let ColorOperation::Serial {
            grade,
            tone,
            range_wheels,
            ..
        } = &nodes[0].operation
        else {
            panic!("the corrector stays first");
        };
        // 1.2 and 1.5 multiply; faded film moves to tone; each tint is its wheel's colour.
        assert_eq!(grade.saturation, 1800);
        assert_eq!(tone.faded_film, 250);
        assert_eq!((range_wheels[0].hue, range_wheels[0].strength), (200, 400));
        assert_eq!((range_wheels[2].hue, range_wheels[2].strength), (40, 300));
        let ColorOperation::Look {
            file: Some(file),
            intensity,
        } = &nodes[1].operation
        else {
            panic!("then the look");
        };
        assert_eq!((file.path.as_str(), *intensity), ("/luts/film.cube", 600));
        // A switched-off corrector's look was switched off with it.
        assert!(!nodes[1].enabled);
    }

    /// Lay the first clip of `media` in at the top of V1 and answer what it carries.
    fn laid_in(editor: &mut Editor, media: crate::ids::MediaId) -> Vec<ColorNode> {
        let sequence = editor.project().first_sequence();
        let (sequence_id, v1) = (sequence.id, sequence.tracks[0].id);
        editor
            .apply(&EditCommand::InsertMedia {
                sequence_id,
                media_id: media,
                start: 500,
                source_start: 0,
                duration: Some(24),
                video_track: crate::edit::TrackChoice::Track(v1),
                audio_track: crate::edit::TrackChoice::Skip,
            })
            .expect("laid in");
        editor.project().first_sequence().tracks[0]
            .clips
            .iter()
            .find(|clip| clip.start == 500)
            .expect("the clip that was laid in")
            .color_nodes
            .clone()
    }

    fn conversion(node: &ColorNode) -> (ColorSpace, Gamma, ColorSpace, Gamma) {
        let ColorOperation::Conversion {
            input_space,
            input_gamma,
            output_space,
            output_gamma,
            ..
        } = node.operation
        else {
            panic!("{} is not a colour space transform", node.name);
        };
        (input_space, input_gamma, output_space, output_gamma)
    }

    #[test]
    fn a_clip_is_laid_in_converted_and_only_log_footage_grades_its_sequence() {
        let mut editor = Editor::new(sample_edit());
        let media = editor.project().media[0].id;

        // Footage that says nothing about itself is taken as what it will be delivered
        // as: both transforms convert a space to itself, so the picture is untouched
        // and the sequence is left as ungraded as it was.
        let nodes = laid_in(&mut editor, media);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["CST IN", "CST OUT"]);
        assert!(nodes.iter().all(ColorNode::is_no_op), "{nodes:?}");
        assert_eq!(effective(&nodes).count(), 0);
        assert!(editor.project().first_sequence().timeline_color.is_none());

        // The same file, once it is known to have been shot on a Sony in S-Log3: in to
        // where it is graded, out to the delivery, and the sequence is now graded.
        editor
            .apply(&EditCommand::SetMediaInputProfile {
                media_id: media,
                profile: Some(InputProfile::SonySLog3SGamut3Cine),
            })
            .expect("the file says S-Log3");
        let nodes = laid_in(&mut editor, media);
        assert_eq!(
            conversion(&nodes[0]),
            (
                ColorSpace::SGamut3Cine,
                Gamma::SLog3,
                ColorSpace::DaVinciWideGamut,
                Gamma::DaVinciIntermediate
            )
        );
        assert_eq!(
            conversion(&nodes[1]),
            (
                ColorSpace::DaVinciWideGamut,
                Gamma::DaVinciIntermediate,
                ColorSpace::Rec709,
                Gamma::Rec709A
            )
        );
        assert_eq!(effective(&nodes).count(), 2);
        assert_eq!(
            editor.project().first_sequence().timeline_color,
            Some(TimelineColor::default())
        );
    }

    #[test]
    fn being_told_what_a_file_was_shot_in_relays_an_ungraded_clip_and_leaves_a_graded_one() {
        let mut editor = Editor::new(sample_edit());
        let media = editor.project().media[0].id;
        let clips: Vec<_> = editor.project().first_sequence().tracks[0]
            .clips
            .iter()
            .map(|clip| clip.id)
            .collect();
        // One clip of the file is graded; the other is as it was laid in.
        let mut nodes = editor.project().first_sequence().tracks[0].clips[1]
            .color_nodes
            .clone();
        nodes.insert(
            1,
            ColorNode {
                id: ColorNodeId::new(),
                name: "Lift".into(),
                enabled: true,
                operation: ColorOperation::Correction {
                    grade: Grade {
                        brightness: 120,
                        ..Grade::NEUTRAL
                    },
                },
            },
        );
        editor
            .apply(&EditCommand::SetClipColorNodes {
                clip_id: clips[1],
                nodes: nodes.clone(),
                expected: None,
            })
            .expect("graded");
        let was_id = editor.project().first_sequence().tracks[0].clips[0].color_nodes[0].id;
        editor
            .apply(&EditCommand::SetMediaInputProfile {
                media_id: media,
                profile: Some(InputProfile::SonySLog3SGamut3),
            })
            .expect("told what it was shot in");
        let track = &editor.project().first_sequence().tracks[0];
        // The ungraded clip now converts from S-Gamut3, keeping the node ids it had.
        let untouched = &track.clips[0];
        assert_eq!(
            conversion(&untouched.color_nodes[0]).0,
            ColorSpace::SGamut3,
            "an ungraded clip follows the file"
        );
        assert_eq!(
            untouched.color_nodes[0].id, was_id,
            "a new id would close the inspector"
        );
        // The graded one is left exactly as its grade was made.
        assert_eq!(track.clips[1].color_nodes, nodes);
    }

    #[test]
    fn resetting_a_clip_lays_the_transforms_back_on_it() {
        let mut editor = Editor::new(sample_edit());
        let clip_id = editor.project().first_sequence().tracks[0].clips[0].id;
        let laid_in = editor.project().first_sequence().tracks[0].clips[0]
            .color_nodes
            .clone();
        editor
            .apply(&EditCommand::SetClipColorNodes {
                clip_id,
                nodes: vec![ColorNode {
                    id: ColorNodeId::new(),
                    name: "Film".into(),
                    enabled: true,
                    operation: ColorOperation::Look {
                        file: None,
                        intensity: 1000,
                    },
                }],
                expected: None,
            })
            .expect("graded");
        editor
            .apply(&EditCommand::ResetClipColor { clip_id })
            .expect("reset");
        let nodes = &editor.project().first_sequence().tracks[0].clips[0].color_nodes;
        let shape = |nodes: &[ColorNode]| {
            nodes
                .iter()
                .map(|n| (n.name.clone(), n.operation.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(nodes), shape(&laid_in));
        assert!(editor.undo());
        assert_eq!(
            editor.project().first_sequence().tracks[0].clips[0]
                .color_nodes
                .len(),
            1,
            "the grade comes back"
        );
    }

    #[test]
    fn editing_a_chain_is_atomic_undoable_and_survives_migration() {
        // A project from before colour nodes existed: every clip arrives with an empty
        // chain, since a migration reads what was written and invents no nodes. The
        // transforms a clip is laid in with are given to it as it is laid in, which is
        // an edit and not a migration.
        let mut original = sample_edit();
        let mut legacy = serde_json::to_value(&original).unwrap();
        legacy["schemaVersion"] = 12.into();
        for track in legacy["sequences"][0]["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("colorNodes");
            }
        }
        for track in original.tracks_mut() {
            for clip in &mut track.clips {
                clip.color_nodes.clear();
            }
        }
        let mut editor = Editor::new(persist::from_json(&legacy.to_string()).unwrap());
        assert_eq!(editor.project(), &original);
        let tracks = &original.first_sequence().tracks;
        let clip_id = tracks[0].clips[0].id;
        let node = ColorNode {
            id: ColorNodeId::new(),
            name: "Balance".into(),
            enabled: false,
            operation: ColorOperation::Correction {
                grade: Grade::NEUTRAL,
            },
        };
        let set = |id, nodes, expected| EditCommand::SetClipColorNodes {
            clip_id: id,
            nodes,
            expected,
        };
        editor
            .apply(&set(clip_id, vec![node.clone()], Some(vec![])))
            .unwrap();
        let graded = editor.project().clone();
        for refused in [
            set(clip_id, vec![], Some(vec![])),
            set(clip_id, vec![node.clone(), node.clone()], None),
            set(tracks[1].clips[0].id, vec![node.clone()], None),
            set(
                clip_id,
                vec![ColorNode {
                    operation: ColorOperation::Lut {
                        path: "relative.cube".into(),
                    },
                    ..node
                }],
                None,
            ),
        ] {
            assert!(editor.apply(&refused).is_err());
            assert_eq!(editor.project(), &graded);
        }
        assert_eq!(
            persist::from_json(&persist::to_json(&graded).unwrap()).unwrap(),
            graded
        );
        assert!(editor.undo());
        assert_eq!(editor.project(), &original);
        assert!(editor.redo());
        assert_eq!(editor.project(), &graded);
    }
}
