//! Changing a clip that is already placed.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "SetClipsEnabled",
        name: "clip.set_enabled",
        area: Area::Clip,
        title: "Enable or disable clips",
        annotations: Annotations::SETS,
        default: false,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "RenameClip",
        name: "clip.rename",
        area: Area::Clip,
        title: "Rename a clip",
        annotations: Annotations::SETS,
        default: false,
        names: &[("clipId", Names::Clip)],
    },
    Spec {
        variant: "SetClipsTransform",
        name: "clip.set_transform",
        area: Area::Clip,
        title: "Move, scale, turn or fade a clip",
        // Values are clamped and rotation wraps, so what is stored is already the
        // canonical form of what was asked for and asking twice changes nothing.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "UnlinkClips",
        name: "clip.unlink",
        area: Area::Clip,
        title: "Unlink picture from sound",
        // Destructive: it destroys a relation, and there is no command that makes one.
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("clipIds", Names::Clips)],
    },
];
