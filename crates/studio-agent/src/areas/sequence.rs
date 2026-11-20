//! Sequences: adding, removing, renaming and resizing them.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "SetSequenceColor",
        name: "sequence.set_color",
        area: Area::Sequence,
        title: "Choose sequence color management",
        annotations: Annotations::SETS,
        default: false,
        names: &[("sequenceId", Names::Sequence)],
    },
    Spec {
        variant: "SetSequenceFormat",
        name: "sequence.set_format",
        area: Area::Sequence,
        title: "Change sequence settings",
        // Changing the frame rate is refused unless the sequence is empty, but the size
        // can change under clips that were framed for the old one.
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("sequenceId", Names::Sequence)],
    },
    Spec {
        variant: "AddSequence",
        name: "sequence.add",
        area: Area::Sequence,
        title: "Add a sequence",
        annotations: Annotations::ADDS,
        default: false,
        names: &[],
    },
    Spec {
        variant: "RemoveSequence",
        name: "sequence.remove",
        area: Area::Sequence,
        title: "Remove a sequence",
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("sequenceId", Names::Sequence)],
    },
    Spec {
        variant: "RenameSequence",
        name: "sequence.rename",
        area: Area::Sequence,
        title: "Rename a sequence",
        annotations: Annotations::SETS,
        default: false,
        names: &[("sequenceId", Names::Sequence)],
    },
];
