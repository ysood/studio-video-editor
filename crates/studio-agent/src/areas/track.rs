//! Tracks: adding, removing, and turning them on, off or locked.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "AddTrack",
        name: "track.add",
        area: Area::Track,
        title: "Add a track",
        annotations: Annotations::ADDS,
        default: false,
        names: &[("sequenceId", Names::Sequence)],
    },
    Spec {
        variant: "RemoveTrack",
        name: "track.remove",
        area: Area::Track,
        title: "Remove a track",
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("trackId", Names::Track)],
    },
    Spec {
        variant: "SetTrackState",
        name: "track.set_state",
        area: Area::Track,
        title: "Enable or lock a track",
        annotations: Annotations::SETS,
        default: false,
        names: &[("trackId", Names::Track)],
    },
];
