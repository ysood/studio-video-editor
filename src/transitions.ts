// The transitions there are, and how the browser preview draws each.
//
// The render is what a transition looks like (ADR-0007): each kind is one of FFmpeg's
// `xfade` transitions, named in `TransitionKind::xfade` in the core. What is here is
// the list a person picks from and the nearest thing CSS can do to each, for the
// preview that runs in a browser.

import type { Clip } from "./bindings/Clip";
import type { TransitionAlign } from "./bindings/TransitionAlign";
import type { TransitionKind } from "./bindings/TransitionKind";
import type { IconName } from "./ui/Icon";

/** Every kind, in the order the core lists them, with what a person calls it. */
export const TRANSITIONS: { kind: TransitionKind; title: string; icon: IconName }[] = [
  { kind: "crossDissolve", title: "Cross Dissolve", icon: "dissolve" },
  { kind: "dipToBlack", title: "Dip to Black", icon: "dip" },
  { kind: "dipToWhite", title: "Dip to White", icon: "dip" },
  { kind: "wipeLeft", title: "Wipe Left", icon: "wipeLeft" },
  { kind: "wipeRight", title: "Wipe Right", icon: "wipeRight" },
  { kind: "wipeUp", title: "Wipe Up", icon: "wipeUp" },
  { kind: "wipeDown", title: "Wipe Down", icon: "wipeDown" },
  { kind: "pushLeft", title: "Push Left", icon: "pushLeft" },
  { kind: "pushRight", title: "Push Right", icon: "pushRight" },
  { kind: "pushUp", title: "Push Up", icon: "pushUp" },
  { kind: "pushDown", title: "Push Down", icon: "pushDown" },
  { kind: "iris", title: "Iris", icon: "iris" },
];

export const TRANSITION_DRAG_TYPE = "application/x-studio-transition";

/**
 * The transition being dragged from its panel. Browsers hide drag data until the drop,
 * and the timeline has to know while hovering that it is a transition and which.
 */
export const transitionDrag: { current: TransitionKind | null } = { current: null };

/**
 * The clip a transition dropped at a frame of a track would go into: the later clip of
 * the cut nearest that frame, among the cuts that have a clip either side. Null when
 * the track has no such cut.
 */
export function cutNear(clips: Clip[], frame: number): Clip | null {
  let best: Clip | null = null;
  for (const clip of clips) {
    if (!clips.some((other) => other.start + other.duration === clip.start)) continue;
    if (!best || Math.abs(clip.start - frame) < Math.abs(best.start - frame)) best = clip;
  }
  return best;
}

/** Where a transition's cut is on the timeline, which is not where its clip begins. */
export function cutOf(clip: Clip): number {
  return clip.start + (clip.transitionIn?.cut ?? 0);
}

export function transitionTitle(kind: TransitionKind): string {
  return TRANSITIONS.find((t) => t.kind === kind)?.title ?? kind;
}

/** How a clip's transition sits against its cut, read back the way the core reads it. */
export function alignOf(clip: Pick<Clip, "transitionIn" | "fadeIn">): TransitionAlign | null {
  const transition = clip.transitionIn;
  if (!transition) return null;
  if (transition.cut <= 0) return "start";
  return transition.cut >= clip.fadeIn ? "end" : "center";
}

/** How one side of a transition is drawn at one moment of it. */
export interface Look {
  /** Multiplies the layer's own opacity. */
  opacity: number;
  /** How much is cut off each edge, as shares of the frame: top, right, bottom, left. */
  inset: [number, number, number, number];
  /** How far the picture is moved, as shares of the frame's width and height. */
  shift: [number, number];
  /** The radius of the circle it shows through, as a share of the frame's diagonal, or null for all of it. */
  circle: number | null;
}

const WHOLE: Look = { opacity: 1, inset: [0, 0, 0, 0], shift: [0, 0], circle: null };

/**
 * Both sides of a transition `progress` of the way through it, from 0 (all the earlier
 * clip) to 1 (all the later). The later clip is drawn over the earlier.
 *
 * The wipes and pushes are the render's geometry exactly. The dips go through nothing
 * rather than through a colour, so both read as a dip to whatever is under the track,
 * and the iris has a hard edge where the render's is soft.
 */
export function transitionLook(kind: TransitionKind, progress: number): { from: Look; to: Look } {
  const p = Math.max(0, Math.min(1, progress));
  const to = (look: Partial<Look>): { from: Look; to: Look } => ({ from: WHOLE, to: { ...WHOLE, ...look } });
  switch (kind) {
    case "crossDissolve":
      return to({ opacity: p });
    case "dipToBlack":
    case "dipToWhite":
      return {
        from: { ...WHOLE, opacity: Math.max(0, 1 - 2 * p) },
        to: { ...WHOLE, opacity: Math.max(0, 2 * p - 1) },
      };
    case "wipeLeft":
      return to({ inset: [0, 0, 0, 1 - p] });
    case "wipeRight":
      return to({ inset: [0, 1 - p, 0, 0] });
    case "wipeUp":
      return to({ inset: [1 - p, 0, 0, 0] });
    case "wipeDown":
      return to({ inset: [0, 0, 1 - p, 0] });
    case "pushLeft":
      return { from: { ...WHOLE, shift: [-p, 0] }, to: { ...WHOLE, shift: [1 - p, 0] } };
    case "pushRight":
      return { from: { ...WHOLE, shift: [p, 0] }, to: { ...WHOLE, shift: [p - 1, 0] } };
    case "pushUp":
      return { from: { ...WHOLE, shift: [0, -p] }, to: { ...WHOLE, shift: [0, 1 - p] } };
    case "pushDown":
      return { from: { ...WHOLE, shift: [0, p] }, to: { ...WHOLE, shift: [0, p - 1] } };
    case "iris":
      return to({ circle: p / 2 });
  }
}
