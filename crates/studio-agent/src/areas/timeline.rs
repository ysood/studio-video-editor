//! Putting clips on the timeline and moving them about.
//!
//! These are the ordinary editing loop, which is why most of them are offered without
//! anyone asking.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "InsertMedia",
        name: "timeline.insert_media",
        area: Area::Timeline,
        // The most destructive tool here, and the description says so: what is under
        // the new clip is trimmed, split or removed to make room.
        title: "Put media on the timeline",
        annotations: Annotations::REMOVES.not_idempotent(),
        default: true,
        names: &[
            ("sequenceId", Names::Sequence),
            ("mediaId", Names::Media),
            ("start", Names::Time),
            ("sourceStart", Names::Time),
            ("videoTrack", Names::TrackOrWord),
            ("audioTrack", Names::TrackOrWord),
        ],
    },
    Spec {
        variant: "InsertScene",
        name: "timeline.insert_scene",
        area: Area::Timeline,
        title: "Put a 3D layer on the timeline",
        // Clears what is under the new clip, as timeline.insert_media does.
        annotations: Annotations::REMOVES.not_idempotent(),
        default: false,
        names: &[
            ("sequenceId", Names::Sequence),
            ("sceneId", Names::Scene),
            ("start", Names::Time),
            ("track", Names::TrackOrWord),
        ],
    },
    Spec {
        variant: "MoveClip",
        name: "timeline.move_clip",
        area: Area::Timeline,
        title: "Move a clip",
        // Destructive because the place it lands is cleared the same way.
        annotations: Annotations::REMOVES,
        default: true,
        names: &[
            ("clipId", Names::Clip),
            ("start", Names::Time),
            ("trackId", Names::Track),
        ],
    },
    Spec {
        variant: "TrimClip",
        name: "timeline.trim_clip",
        area: Area::Timeline,
        title: "Trim a clip",
        // Not destructive: the new edge is clamped to the neighbours, so trimming can
        // never take another clip with it.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipId", Names::Clip), ("frame", Names::Time)],
    },
    Spec {
        variant: "SplitClips",
        name: "timeline.split_clips",
        area: Area::Timeline,
        title: "Split clips",
        // Idempotent for a reason worth knowing: after a split at a frame, no clip
        // spans it any more, so asking again does nothing.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips), ("at", Names::Time)],
    },
    Spec {
        variant: "DeleteClips",
        name: "timeline.delete_clips",
        area: Area::Timeline,
        title: "Delete clips",
        annotations: Annotations::REMOVES,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
];
