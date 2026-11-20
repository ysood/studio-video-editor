//! Serial corrections are ordered by the editor, and neutral nodes remain editable.

use crate::effect::{lut_path_ok, Grade, Tone};
use crate::ids::ColorNodeId;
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
