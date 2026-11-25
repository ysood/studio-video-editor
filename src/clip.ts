// What a clip does beyond sitting on the timeline, mirrored for the UI: its speed, its
// fades, its level and its effects.
//
// These are the same rules as `Clip` in crates/studio-core/src/model.rs and the render
// graph in export/render.rs. The core decides; this exists so that a drag preview, the
// browser preview and the timeline canvas can show what the core will say without
// asking it on every pointer move. Each function here names the one it mirrors, and the
// tests hold the two to the same numbers.

import type { BlendMode } from "./bindings/BlendMode";
import type { Clip } from "./bindings/Clip";
import type { ClipSource } from "./bindings/ClipSource";
import type { Grade } from "./bindings/Grade";
import type { Keyframe } from "./bindings/Keyframe";
import type { Transform } from "./bindings/Transform";
import type { Effect } from "./bindings/Effect";
import type { EffectKind } from "./bindings/EffectKind";
import { MILLI, units } from "./transform";

/** The file a clip plays, or null for a clip of a 3D scene, which plays none (ADR-0011). */
export function mediaIdOf(source: ClipSource): string | null {
  return source.type === "media" ? source.mediaId : null;
}

/** The scene a clip plays, or null for a clip of a file. */
export function sceneIdOf(source: ClipSource): string | null {
  return source.type === "scene" ? source.sceneId : null;
}

/**
 * How long a still, and a 3D layer, is when nothing says: five seconds, as
 * `still_frames` in the core.
 */
export function stillFrames(rate: { num: number; den: number }): number {
  return Math.floor((5 * rate.num) / rate.den);
}

/** A clip as it is first placed: its own speed and level, no fades, no effects. */
export const PLAIN = {
  blend: "normal",
  keyframes: [] as Keyframe[],
  speed: MILLI,
  ramp: 0,
  fadeIn: 0,
  transitionIn: null,
  fadeOut: 0,
  gain: 0,
  effects: [] as Effect[],
  colorNodes: [] as Clip["colorNodes"],
} satisfies Pick<Clip, "blend" | "keyframes" | "speed" | "ramp" | "fadeIn" | "transitionIn" | "fadeOut" | "gain" | "effects" | "colorNodes">;

/** Limits, as `MIN_SPEED` and friends in the core. */
export const SPEED_RANGE = { min: 100, max: 16000 } as const;
export const GAIN_RANGE = { min: -60000, max: 24000 } as const;

/** Frames of media a stretch of timeline reads. Mirrors `source_frames`: rounds up. */
export function sourceFrames(timeline: number, speed: number): number {
  return Math.ceil((timeline * speed) / MILLI);
}

/** Frames of timeline a stretch of media fills. Mirrors `timeline_frames`: rounds down. */
export function timelineFrames(source: number, speed: number): number {
  return Math.floor((source * MILLI) / Math.max(1, speed));
}

/** How many frames of its source a clip reads, as `Clip::source_duration`. */
export function sourceDuration(clip: Clip): number {
  return sourceFrames(clip.duration, clip.speed);
}

/** The first frame of its source a clip does not read, as `Clip::source_end`. */
export function sourceEnd(clip: Clip): number {
  return clip.source.sourceStart + sourceDuration(clip);
}

/** Which frame of its media shows `offset` frames into the clip. Mirrors `source_frame_at`. */
export function sourceFrameAt(clip: Clip, offset: number): number {
  if (clip.ramp === 0 || clip.duration < 1) {
    return clip.source.sourceStart + Math.floor((offset * clip.speed) / MILLI);
  }
  // A ramped clip covers the same media by its end, but not at an even rate: after a
  // share u of its length it has covered u + r(u² - u) of it. Past its own end, where
  // a dissolve holds it on, it carries on at the speed it ended at.
  const total = sourceFrames(clip.duration, clip.speed);
  const [d, r] = [clip.duration, clip.ramp];
  if (offset >= d) {
    const ending = Math.floor((clip.speed * (MILLI + r)) / MILLI);
    return clip.source.sourceStart + total + Math.floor(((offset - d) * ending) / MILLI);
  }
  const o = Math.max(0, offset);
  return clip.source.sourceStart + Math.floor((total * (o * d * MILLI + r * (o * o - o * d))) / (d * d * MILLI));
}

/**
 * How fast a clip is playing `offset` frames in, as a factor of its media's own speed:
 * its speed, leaned by its ramp. For a player that has to be told a rate.
 */
export function rateAt(clip: Clip, offset: number): number {
  const share = clip.duration > 1 ? Math.min(1, Math.max(0, offset / (clip.duration - 1))) : 0;
  return units(clip.speed) * (1 + units(clip.ramp) * (2 * share - 1));
}

/** As `MAX_RAMP` in the core. */
export const RAMP_LIMIT = 900;

/**
 * How far up a fade the clip is at a timeline frame, from 0 (nothing) to 1 (all there).
 * The picture's opacity and the sound's level are both multiplied by this, which is
 * what `fade` and `afade` do in the render.
 */
export function fadeLevel(clip: Clip, frame: number): number {
  const into = frame - clip.start;
  const left = clip.start + clip.duration - frame;
  let level = 1;
  if (clip.fadeIn > 0 && into < clip.fadeIn) level = Math.min(level, into / clip.fadeIn);
  if (clip.fadeOut > 0 && left <= clip.fadeOut) level = Math.min(level, left / clip.fadeOut);
  return Math.max(0, Math.min(1, level));
}

/** Decibels, as the document holds them in thousandths, to a plain multiplier. */
export function gainFactor(gain: number): number {
  return 10 ** (units(gain) / 20);
}

export function effectOf<K extends EffectKind>(clip: Clip, kind: K): Extract<Effect, { type: K }> | undefined {
  return clip.effects.find((e): e is Extract<Effect, { type: K }> => e.type === kind);
}

/**
 * The CSS filter that approximates a clip's picture effects in the browser preview.
 *
 * An approximation on purpose. CSS has a brightness, a contrast, a saturation and a
 * blur, and they are close to FFmpeg's `eq` and `gblur` without being the same
 * arithmetic; it has nothing for a lookup table, a key, a denoise or a stabiliser. So
 * this shows the direction of a grade while it is being dialled in, and the render,
 * which `export.still` will show one frame of, is the truth.
 */
export function previewFilter(clip: Clip, into = 0, bypassNodes = false): string {
  const parts: string[] = [];
  // A colour that lives on the keyframes is shown as the colour effect it would be
  // at this frame, ahead of the others, which is where the render grades.
  const keyed = colorAt(clip, into);
  const effects: Effect[] = keyed ? [{ type: "color", ...keyed }, ...clip.effects] : clip.effects;
  const corrections: Effect[] = bypassNodes ? [] : clip.colorNodes.flatMap(({ enabled, operation }) => enabled && operation.type === "correction" ? [{type: "color", ...operation.grade}] : []);
  for (const effect of [...effects, ...corrections]) {
    if (effect.type === "color") {
      // `eq` adds brightness to the signal; CSS multiplies it. Close enough near zero.
      parts.push(`brightness(${(1 + units(effect.brightness)).toFixed(3)})`);
      parts.push(`contrast(${units(effect.contrast).toFixed(3)})`);
      parts.push(`saturate(${units(effect.saturation).toFixed(3)})`);
    } else if (effect.type === "blur") {
      parts.push(`blur(${units(effect.radius).toFixed(2)}px)`);
    }
  }
  return parts.join(" ");
}

/** Whether anything at all has been done to the clip beyond placing it. */
export function isPlain(clip: Clip): boolean {
  return (
    clip.speed === MILLI && clip.fadeIn === 0 && clip.fadeOut === 0 && clip.gain === 0 && clip.effects.length === 0 && clip.colorNodes.length === 0
  );
}

/**
 * A blend mode as the browser preview's CSS. The names differ in two places and the
 * arithmetic is the same, so unlike a filter this one is not an approximation.
 */
export function previewBlend(mode: BlendMode): string {
  if (mode === "add") return "plus-lighter";
  if (mode === "softLight") return "soft-light";
  return mode;
}

/** A value part of the way from `a` to `b`, rounded as `between` in the core rounds it. */
function between(a: number, b: number, done: number, of: number): number {
  const travelled = (b - a) * done;
  return a + Math.sign(travelled) * Math.floor((2 * Math.abs(travelled) + of) / (2 * of));
}

/**
 * The transform a clip has `into` frames from its first: `Clip::transform_at` in the
 * core. The one it has, or the one its keyframes give there: a straight line between
 * two keyframes, and held before the first and after the last.
 */
export function transformAt(clip: Clip, into: number): Transform {
  const keys = clip.keyframes;
  const first = keys[0];
  const last = keys[keys.length - 1];
  if (!first || !last) return clip.transform;
  if (into <= first.at) return first.transform;
  if (into >= last.at) return last.transform;
  const next = keys.findIndex((k) => k.at > into);
  const a = keys[next - 1]!;
  const b = keys[next]!;
  // How far along the leg, as `Ease::progress` in the core has it. A smooth leg's
  // fraction is a cube, too large to hold exactly here, so it is taken as a share of
  // a million: the picture is within a thousandth of a pixel of the render's.
  const [done, of] = [into - a.at, b.at - a.at];
  const SHARE = 1_000_000;
  const [travelled, whole] =
    a.ease === "smooth" ? [Math.round(((done * done * (3 * of - 2 * done)) / (of * of * of)) * SHARE), SHARE] : [done, of];
  const mix = (from: number, to: number) => between(from, to, travelled, whole);
  const [s, t] = [a.transform, b.transform];
  return {
    position: { x: mix(s.position.x, t.position.x), y: mix(s.position.y, t.position.y) },
    scale: { x: mix(s.scale.x, t.scale.x), y: mix(s.scale.y, t.scale.y) },
    rotation: mix(s.rotation, t.rotation),
    anchor: { x: mix(s.anchor.x, t.anchor.x), y: mix(s.anchor.y, t.anchor.y) },
    opacity: mix(s.opacity, t.opacity),
  };
}

/**
 * The grade a clip has `into` frames from its first when its keyframes carry one, or
 * null when its colour does not change: `Clip::color_at` in the core.
 */
export function colorAt(clip: Clip, into: number): Grade | null {
  const keys = clip.keyframes;
  const first = keys[0];
  const last = keys[keys.length - 1];
  if (!first?.color || !last?.color) return null;
  if (into <= first.at) return first.color;
  if (into >= last.at) return last.color;
  const next = keys.findIndex((k) => k.at > into);
  const a = keys[next - 1]!;
  const b = keys[next]!;
  if (!a.color || !b.color) return null;
  const [done, of] = [into - a.at, b.at - a.at];
  const SHARE = 1_000_000;
  const [travelled, whole] =
    a.ease === "smooth" ? [Math.round(((done * done * (3 * of - 2 * done)) / (of * of * of)) * SHARE), SHARE] : [done, of];
  const mix = (from: number, to: number) => between(from, to, travelled, whole);
  return {
    brightness: mix(a.color.brightness, b.color.brightness),
    contrast: mix(a.color.contrast, b.color.contrast),
    saturation: mix(a.color.saturation, b.color.saturation),
    gamma: mix(a.color.gamma, b.color.gamma),
  };
}

/** The frame of `clip` the playhead is on, or the nearest one it has. */
export function frameInClip(clip: Clip, playhead: number): number {
  return Math.min(clip.start + clip.duration - 1, Math.max(clip.start, playhead));
}
