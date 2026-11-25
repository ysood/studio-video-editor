//! What is known about whether a scene's script runs.
//!
//! Only a window can run a script, so whether one works is learned long after the edit
//! that wrote it. The window writes down what happened, named by the script that was
//! run, and whoever asks reads it back. Naming it by content means nothing has to
//! invalidate it: an edited script has a new name, and the old file is simply never
//! asked for again.

use crate::scene::bake::fnv1a;
use crate::scene::Scene;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Names one run of a scene's script: the nodes it builds on and the code itself. Name,
/// id, format and length are left out because none of them can change whether the
/// script runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(transparent)]
#[ts(export)]
pub struct ScriptKey(pub String);

/// The key of the script as `scene` has it now.
pub fn script_key(scene: &Scene) -> ScriptKey {
    let bytes = serde_json::to_vec(&(&scene.nodes, &scene.script))
        .expect("nodes and a script always serialise");
    // Salted so a script's key never equals the key of a bake of the same scene.
    let mut salted = b"script\0".to_vec();
    salted.extend(bytes);
    ScriptKey(format!("{:016x}", fnv1a(&salted)))
}

/// What a window found when it ran a script. No error means it ran clean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScriptReport {
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_content_is_the_same_key() {
        let a = Scene::new("Logo");
        let mut b = a.clone();
        b.id = crate::ids::SceneId::new();
        assert_eq!(script_key(&a), script_key(&b));
        assert_eq!(script_key(&a).0.len(), 16);
    }

    #[test]
    fn a_new_script_or_new_nodes_is_a_new_key() {
        let a = Scene::new("Logo");
        let mut edited = a.clone();
        edited.script.push_str("scene.add(box);");
        assert_ne!(script_key(&a), script_key(&edited));

        let mut fewer = a.clone();
        fewer.nodes.pop();
        assert_ne!(script_key(&a), script_key(&fewer));
    }

    #[test]
    fn a_rename_is_the_same_key() {
        let a = Scene::new("Logo");
        let mut renamed = a.clone();
        renamed.name = "Other".into();
        assert_eq!(script_key(&a), script_key(&renamed));
    }
}
