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
        exposure: Milli,
        warmth: Milli,
        tint: Milli,
        pivot: Milli,
        grade: Grade,
        wheels: [ColorWheel; 4],
        /// Master, red, green and blue control points in thousandths.
        curves: [Vec<CurvePoint>; 4],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        look: Option<FileLook>,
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
                warmth,
                tint,
                pivot,
                grade,
                wheels,
                curves,
                look,
            } => {
                (-16000..=16000).contains(exposure)
                    && (-2000..=2000).contains(warmth)
                    && (-2000..=2000).contains(tint)
                    && (0..=1000).contains(pivot)
                    && *grade == grade.clamped()
                    && wheels.iter().all(|w| w.hue < 360 && w.strength <= 1000)
                    && curves.iter().all(|p| valid_curve(p))
                    && look.as_ref().is_none_or(FileLook::valid)
            }
            ColorOperation::Conversion { .. } => true,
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
