// What plays at a given frame. Mirrors the render graph in
// crates/studio-core/src/export/render.rs: every enabled video clip under the playhead
// is drawn, lowest track first so higher ones sit over it, and every enabled audio clip
// under the playhead is heard.

import type { Clip } from "../bindings/Clip";
import type { MediaAsset } from "../bindings/MediaAsset";
import type { Project } from "../bindings/Project";
import type { Sequence } from "../bindings/Sequence";
import type { Track } from "../bindings/Track";
import type { Transform } from "../bindings/Transform";
import { fadeLevel, gainFactor, sourceFrameAt, transformAt } from "../clip";
import { framesToSeconds } from "../format";
import { units } from "../transform";
import type { Rational } from "../bindings/Rational";

export interface ActiveClip {
  clip: Clip;
  track: Track;
  media: MediaAsset;
  /** Position inside the media file, in seconds. */
  sourceSeconds: number;
  /** How fast the media plays: 1 is its own speed. */
  rate: number;
  /** How far up its fades the clip is here, 0 to 1. Scales opacity and loudness alike. */
  level: number;
  /** The clip's own loudness as a multiplier, before the fade. */
  volume: number;
  /** Where the picture is at this frame, which a clip with keyframes changes over time. */
  transform: Transform;
  /** How many frames into the clip this is, for anything else that changes over it. */
  into: number;
}

/**
 * What one track plays at a frame: usually one clip, and two while one is dissolving
 * in, when the clip before it is held on underneath from media past its own end. That
 * is the rule `held_for` applies in the render, and the held clip comes first here for
 * the reason it is drawn first there: it is the one underneath.
 */
function active(project: Project, rate: Rational, track: Track, frame: number): ActiveClip[] {
  if (!track.enabled) return [];
  const playing = track.clips.filter((c) => c.enabled);
  const clip = playing.find((c) => frame >= c.start && frame < c.start + c.duration);
  if (!clip) return [];
  const of = (c: Clip, level: number): ActiveClip | null => {
    const media = project.media.find((m) => m.id === c.source.mediaId);
    if (!media) return null;
    return {
      clip: c,
      track,
      media,
      sourceSeconds: framesToSeconds(sourceFrameAt(c, frame - c.start), rate),
      rate: units(c.speed),
      level,
      volume: gainFactor(c.gain),
      transform: transformAt(c, frame - c.start),
      into: frame - c.start,
    };
  };
  const out: (ActiveClip | null)[] = [];
  if (clip.dissolveIn && frame < clip.start + clip.fadeIn) {
    const before = playing.find((c) => c.start + c.duration === clip.start);
    // The picture underneath is whole, since the one above covers it as it comes up.
    // The sound goes down as the other comes up, or the two would simply be added.
    if (before) out.push(of(before, track.kind === "audio" ? 1 - fadeLevel(clip, frame) : 1));
  }
  out.push(of(clip, fadeLevel(clip, frame)));
  return out.filter((a): a is ActiveClip => a !== null);
}

/**
 * Every enabled video clip under the playhead, in painting order: the lowest track
 * first, so later ones are drawn over it. A clip no longer hides what is beneath it,
 * because it may be scaled, turned or faded and then the layers below show through.
 */
export function videoStackAt(project: Project, sequence: Sequence, frame: number): ActiveClip[] {
  const rate = sequence.format.frameRate;
  return sequence.tracks
    .filter((t) => t.kind === "video")
    .flatMap((t) => active(project, rate, t, frame));
}

/** The frontmost video clip under the playhead, or null when nothing is there. */
export function videoAt(project: Project, sequence: Sequence, frame: number): ActiveClip | null {
  const stack = videoStackAt(project, sequence, frame);
  return stack.length === 0 ? null : stack[stack.length - 1]!;
}

export function audioAt(project: Project, sequence: Sequence, frame: number): ActiveClip[] {
  const rate = sequence.format.frameRate;
  return sequence.tracks
    .filter((t) => t.kind === "audio")
    .flatMap((t) => active(project, rate, t, frame));
}

export function sequenceEnd(sequence: Sequence): number {
  return Math.max(0, ...sequence.tracks.flatMap((t) => t.clips.map((c) => c.start + c.duration)));
}
