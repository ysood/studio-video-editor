//! Serial corrections are ordered by the editor, and neutral nodes remain editable.

use crate::effect::{lut_path_ok, Grade, Tone};
use crate::ids::ColorNodeId;
use crate::Milli;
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
    /// A creative lookup table in a managed sequence, read between the encodings it
    /// expects and produces, and blended with the picture before it by `intensity`
    /// (thousandths, 0 to 1000). Without a file yet it passes the picture through.
    Look {
        file: Option<FileLook>,
        intensity: u16,
    },
    /// An omitted input follows the upstream signal. An explicit input assigns an encoding.
    Conversion {
        input: Option<LutSpace>,
        output: LutSpace,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LutSpace {
    DaVinciIntermediate,
    DaVinciLinear,
    AcesCg,
    SrgbGraphic,
    AcesCct,
    FinishedRec709,
    /// The finished Rec.709 picture encoded for how macOS decodes it (gamma 1.961):
    /// DaVinci Resolve's Rec.709-A.
    #[serde(rename = "rec709A")]
    #[ts(rename = "rec709A")]
    Rec709A,
    ArriLogC4,
    SonySLog3SGamut3,
    SonySLog3SGamut3Cine,
}

/// The two encoded domains and content identity of a creative lookup table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct FileLook {
    pub path: String,
    pub input: LutSpace,
    pub output: LutSpace,
    pub sha256: String,
}

impl FileLook {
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
/// style on ACEScct, with -100 to 100 spanning the range OpenColorIO allows.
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
/// curve of the same name, in its log style on ACEScct. An empty curve changes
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
                file.as_ref().is_none_or(FileLook::valid) && *intensity <= 1000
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

    #[test]
    fn editing_a_chain_is_atomic_undoable_and_survives_migration() {
        let original = sample_edit();
        let mut legacy = serde_json::to_value(&original).unwrap();
        legacy["schemaVersion"] = 12.into();
        for track in legacy["sequences"][0]["tracks"].as_array_mut().unwrap() {
            for clip in track["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("colorNodes");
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
