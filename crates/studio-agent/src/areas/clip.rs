//! Changing a clip that is already placed.

use crate::commands::{Names, Spec};
use crate::tool::{Annotations, Area};

/// The commands in this area that are tools.
pub(crate) const SPECS: &[Spec] = &[
    Spec {
        variant: "SetClipColorNodes",
        name: "clip.set_color_nodes",
        area: Area::Clip,
        title: "Set a clip's serial color nodes",
        annotations: Annotations::SETS,
        default: false,
        names: &[("clipId", Names::Clip)],
    },
    Spec {
        variant: "ResetClipColor",
        name: "clip.reset_color",
        area: Area::Clip,
        title: "Lay a clip's color transforms back on it",
        // The grade on the clip goes, and nothing here puts one back.
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("clipId", Names::Clip)],
    },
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
    Spec {
        variant: "SetClipsSpeed",
        name: "clip.set_speed",
        area: Area::Clip,
        title: "Speed a clip up or slow it down",
        // The clip changes length, and one that grows stops at its neighbour, so what
        // it showed past that point is no longer shown. Nothing is removed, and the
        // speed can be put back.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipsFade",
        name: "clip.set_fade",
        area: Area::Clip,
        title: "Fade a clip in or out",
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipsTransition",
        name: "clip.set_transition",
        area: Area::Clip,
        title: "Put a transition on the cut into a clip",
        // It rolls the edit point, so both clips change length, but nothing either
        // showed is lost, zero frames puts the cut back, and asking twice lands in
        // the same place.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipsGain",
        name: "clip.set_gain",
        area: Area::Clip,
        title: "Make a clip louder or quieter",
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipsRamp",
        name: "clip.set_ramp",
        area: Area::Clip,
        title: "Make a clip speed up or slow down across itself",
        annotations: Annotations::SETS,
        default: false,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipKeyframe",
        name: "clip.set_keyframe",
        area: Area::Clip,
        title: "Set what a clip's picture is doing at a frame",
        annotations: Annotations::SETS,
        default: false,
        names: &[("clipId", Names::Clip), ("frame", Names::Time)],
    },
    Spec {
        variant: "RemoveClipKeyframes",
        name: "clip.remove_keyframes",
        area: Area::Clip,
        title: "Take keyframes off a clip",
        annotations: Annotations::REMOVES,
        default: false,
        names: &[("clipId", Names::Clip), ("frame", Names::Time)],
    },
    Spec {
        variant: "SetClipsBlend",
        name: "clip.set_blend",
        area: Area::Clip,
        title: "Blend a clip with the layers under it",
        annotations: Annotations::SETS,
        // Off by default: it is a finishing choice, and every tool offered costs a
        // caller on every turn.
        default: false,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "SetClipsEffect",
        name: "clip.set_effect",
        area: Area::Clip,
        title: "Put an effect on a clip",
        // Replaces the effect of that kind if there is one, to values that could be
        // read first, which is a setter and not a loss.
        annotations: Annotations::SETS,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
    Spec {
        variant: "RemoveClipsEffect",
        name: "clip.remove_effect",
        area: Area::Clip,
        title: "Take an effect off a clip",
        // The settings of the effect go with it.
        annotations: Annotations::REMOVES,
        default: true,
        names: &[("clipIds", Names::Clips)],
    },
];
