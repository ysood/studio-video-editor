// Where the scene is in time. The clip owns time (ADR-0011): the scene frame on screen
// is derived from the app's one playhead, and moving the playhead from here is the
// inverse of that, so Edit and 3D always agree on where we are. Plain functions over a
// clip, with no store, so each is tested on its own.

import type { Clip } from "../bindings/Clip";
import type { NodeKeyframe } from "../bindings/NodeKeyframe";
import { sourceFrameAt } from "../clip";
import { clipRange } from "./edits";

export interface Range {
  start: number;
  end: number;
}

const clamp = (n: number, low: number, high: number) => Math.min(high, Math.max(low, n));

/**
 * The scene frame the playhead shows: the clip's own source frame at that point (which
 * is where speed and a ramp are accounted for), held inside the clip's range so a
 * playhead before or past the clip shows its first or last frame and nothing else.
 */
export function sceneFrameAt(clip: Clip, playhead: number): number {
  const { start, end } = clipRange(clip);
  return clamp(sourceFrameAt(clip, playhead - clip.start), start, end);
}

/**
 * The timeline frame whose picture is `frame` of the scene: the inverse of
 * `sceneFrameAt`. A faster clip skips scene frames and a slower one repeats them, so
 * this is the offset whose frame is nearest (the earlier one when two are equally near)
 * rather than an exact solution, found by search because a ramp has no closed form.
 * `sourceFrameAt` never decreases with the offset, which is what makes the search sound.
 */
export function playheadFor(clip: Clip, frame: number): number {
  const target = clamp(frame, clipRange(clip).start, clipRange(clip).end);
  let low = 0;
  let high = Math.max(0, clip.duration - 1);
  // The first offset that reaches the target.
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (sourceFrameAt(clip, middle) >= target) high = middle;
    else low = middle + 1;
  }
  const before = low - 1;
  const nearest =
    before >= 0 && target - sourceFrameAt(clip, before) <= sourceFrameAt(clip, low) - target ? before : low;
  return clip.start + nearest;
}

/** Where the playhead goes on opening the workspace: the clip's start if it is outside the clip, else nowhere. */
export function playheadOnOpen(clip: Clip, playhead: number): number | null {
  const inside = playhead >= clip.start && playhead < clip.start + clip.duration;
  return inside ? null : clip.start;
}

/**
 * The playhead `elapsedMs` after play began from `from`, looping over the clip's own
 * frames at the sequence's rate. A loop, because there is nothing after the clip on
 * this page to play into.
 */
export function loopedPlayhead(
  clip: Pick<Clip, "start" | "duration">,
  from: number,
  elapsedMs: number,
  rate: { num: number; den: number },
): number {
  const advanced = Math.floor((elapsedMs * rate.num) / (rate.den * 1000));
  const offset = clamp(from - clip.start, 0, clip.duration - 1);
  return clip.start + ((offset + advanced) % Math.max(1, clip.duration));
}

/** A frame's place along the bar, 0 at the range's first frame and 1 at its last. */
export function fractionOf(frame: number, range: Range): number {
  if (range.end <= range.start) return 0;
  return clamp((frame - range.start) / (range.end - range.start), 0, 1);
}

/** The frame at a place along the bar, to a whole frame and held inside the range. */
export function frameAtFraction(fraction: number, range: Range): number {
  return clamp(Math.round(range.start + fraction * (range.end - range.start)), range.start, range.end);
}

/**
 * The frames of a node's keys that are inside the range, which are the ones the strip
 * shows. Keys outside it can exist (the clip was trimmed, or an agent wrote them) and
 * are left alone: they are simply not on this bar.
 */
export function keyFramesIn(keys: readonly NodeKeyframe[], range: Range): number[] {
  return keys.map((k) => k.at).filter((at) => at >= range.start && at <= range.end);
}

/** The nearest shown key before `frame`, or null. */
export function previousKey(frames: readonly number[], frame: number): number | null {
  return frames.filter((f) => f < frame).at(-1) ?? null;
}

/** The nearest shown key after `frame`, or null. */
export function nextKey(frames: readonly number[], frame: number): number | null {
  return frames.find((f) => f > frame) ?? null;
}
