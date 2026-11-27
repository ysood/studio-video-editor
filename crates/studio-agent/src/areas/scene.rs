//! 3D layers: the scenes in the bin, and what each is built from.
//!
//! Two tools replace a scene's halves whole, one for its nodes and one for its script,
//! rather than one tool per kind of object: an agent lays a scene out by sending the
//! list, and the catalogue stays the same size however many shapes there are.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "AddScene",
        name: "scene.add",
        area: Area::Scene,
        title: "Add a 3D scene",
        annotations: Annotations::ADDS,
        default: false,
        names: &[],
    },
    Spec {
        variant: "RemoveScene",
        name: "scene.remove",
        area: Area::Scene,
        title: "Remove a 3D scene",
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("sceneId", Names::Scene)],
    },
    Spec {
        variant: "RenameScene",
        name: "scene.rename",
        area: Area::Scene,
        title: "Rename a 3D scene",
        annotations: Annotations::SETS,
        default: false,
        names: &[("sceneId", Names::Scene)],
    },
    Spec {
        variant: "SetSceneNodes",
        name: "scene.set_nodes",
        area: Area::Scene,
        title: "Replace a scene's nodes",
        // The whole list is replaced, so a node left out of it is gone.
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("sceneId", Names::Scene)],
    },
    Spec {
        variant: "SetSceneScript",
        name: "scene.set_script",
        area: Area::Scene,
        title: "Replace a scene's script",
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("sceneId", Names::Scene)],
    },
    Spec {
        variant: "SetSceneBackground",
        name: "scene.set_background",
        area: Area::Scene,
        title: "Set a scene's background",
        annotations: Annotations::SETS,
        default: false,
        names: &[("sceneId", Names::Scene)],
    },
];
