// Pure timeline geometry: where tracks and clips are drawn, what a pointer is over, and
// how drag previews are constrained. Kept free of React and canvas so it is unit tested.
//
// Trim clamping mirrors `trim_clip` in crates/studio-core/src/edit.rs so the preview
// matches what the core will accept. The core stays authoritative.

import type { Clip } from "../bindings/Clip";
import type { ClipEdge } from "../bindings/ClipEdge";
import type { ClipId } from "../bindings/ClipId";
import type { Project } from "../bindings/Project";
import type { Sequence } from "../bindings/Sequence";
import type { Track } from "../bindings/Track";
import type { TrackKind } from "../bindings/TrackKind";
import type { TrackId } from "../bindings/TrackId";
import { mediaIdOf, timelineFrames } from "../clip";
import { microsToFrames } from "../format";
import type { Theme } from "../theme";

/** Timeline dimensions come from the theme so density and proportions are themeable. */
export type TimelineMetrics = Theme["timeline"];

export interface View {
  zoom: number; // pixels per frame
  scrollX: number; // pixels
}

export interface Row {
  track: Track;
  y: number;
  height: number;
}

/** The height the ruler and every row need. */
export function naturalHeight(sequence: Sequence, m: TimelineMetrics): number {
  return m.rulerHeight + sequence.tracks.length * (m.rowHeight + m.rowGap);
}

/**
 * Display order: video tracks from the highest down to V1, then audio from A1 down.
 *
 * `available` is the height the rows have to sit in. The line where V1 meets A1 is the
 * anchor, held at the middle of that space, so video grows upward from it and audio
 * downward and neither moves the tracks already there: a clip stays under the cursor you
 * were about to put on it. This is Premiere's arrangement, and the reason to copy it is
 * that stability, not the symmetry.
 *
 * Premiere pins the line at the halfway mark whatever happens, which is why its users see
 * video tracks crowded off the top of a panel that is half empty underneath. Here the
 * line gives way as soon as a side needs the room, so the rows stay whole for as long as
 * they fit at all. Past that they sit at the top, as they did before any of this.
 *
 * Leaving `available` out keeps the rows at the top, which is what a fixed height context
 * such as the design gallery wants.
 */
export function layoutRows(sequence: Sequence, m: TimelineMetrics, available = 0): Row[] {
  const tracks = sequence.tracks;
  const video = tracks.filter((t) => t.kind === "video").reverse();
  const audio = tracks.filter((t) => t.kind === "audio");
  const row = m.rowHeight + m.rowGap;
  const videoHeight = video.length * row;
  const audioHeight = audio.length * row;

  // Where V1 ends and A1 begins, measured from the top of the canvas.
  let boundary = m.rulerHeight + videoHeight;
  if (available >= naturalHeight(sequence, m)) {
    const middle = m.rulerHeight + (available - m.rulerHeight) / 2;
    boundary = Math.round(
      Math.min(Math.max(middle, m.rulerHeight + videoHeight), available - audioHeight),
    );
  }

  let y = boundary - videoHeight;
  return [...video, ...audio].map((track) => {
    const laid = { track, y, height: m.rowHeight };
    y += row;
    return laid;
  });
}

/**
 * Rows for the tracks a drop has to create, one per kind, laid where the core will put
 * them: a new video track above every row, a new audio track below every one.
 *
 * Nothing already laid out moves, so a clip stays under the cursor that is about to be
 * dropped on it. The real layout does shift when the track arrives, which is why this is
 * only a preview; what it buys is that a drop which has to make a track says so first.
 * A kind with no room left inside `height` gets no row, and that drop goes back to
 * arriving unannounced, which is the lesser of the two surprises in a panel already too
 * small for the tracks it has.
 */
export function pendingRows(
  rows: Row[],
  kinds: TrackKind[],
  m: TimelineMetrics,
  height: number,
): Row[] {
  const step = m.rowHeight + m.rowGap;
  const first = rows[0];
  const last = rows[rows.length - 1];
  const laid: Row[] = [];
  for (const kind of new Set(kinds)) {
    const y = kind === "video" ? (first?.y ?? m.rulerHeight + step) - step : last ? last.y + step : m.rulerHeight;
    if (y < m.rulerHeight || y + m.rowHeight > height) continue;
    // A placeholder, so the preview can be drawn like any other row. It is never hit
    // tested: only the real rows reach `rowAt`.
    const track: Track = { id: "", kind, name: "", enabled: true, locked: false, clips: [] };
    laid.push({ track, y, height: m.rowHeight });
  }
  return laid;
}

export function contentHeight(rows: Row[], m: TimelineMetrics): number {
  const last = rows[rows.length - 1];
  return last ? last.y + last.height + m.rowGap : m.rulerHeight;
}

export const frameToX = (frame: number, view: View) => frame * view.zoom - view.scrollX;
export const xToFrame = (x: number, view: View) => (x + view.scrollX) / view.zoom;
export const clipEnd = (clip: Clip) => clip.start + clip.duration;

export type Hit =
  | { type: "ruler" }
  | { type: "clip"; clip: Clip; track: Track; zone: "body" | "start" | "end" | "transition" }
  | { type: "track"; track: Track }
  | { type: "none" };

/**
 * Where a clip is drawn from and to, which a transition makes different from where the
 * document has it. The document rolls the edit back to where a transition begins, so
 * the later clip starts early and the earlier one ends early; drawn that way, a centred
 * transition sits wholly on the second clip and the cut appears to have moved. So each
 * clip is drawn to the cut the transition was put on, as every editor draws it, and the
 * transition is laid across that cut.
 */
export function shownSpan(clips: Clip[], clip: Clip): { start: number; end: number } {
  const lead = clip.transitionIn && clip.fadeIn > 0 ? clip.transitionIn.cut : 0;
  const next = clips.find((c) => c.start === clipEnd(clip) && c.transitionIn !== null && c.fadeIn > 0);
  return { start: clip.start + lead, end: clipEnd(clip) + (next?.transitionIn?.cut ?? 0) };
}

export function rowAt(rows: Row[], y: number): Row | null {
  return rows.find((r) => y >= r.y && y < r.y + r.height) ?? null;
}

export function hitTest(rows: Row[], view: View, x: number, y: number, m: TimelineMetrics): Hit {
  if (y < m.rulerHeight) return { type: "ruler" };
  const row = rowAt(rows, y);
  if (!row) return { type: "none" };
  // A transition is picked by its plate: under the name band, from where it begins to
  // where it ends, across the cut it sits on. Asked first, because the plate lies over
  // the ends of both clips. The name band above it still moves and trims them.
  const underBand = y >= row.y + m.clipInset + m.clipBand;
  for (const clip of row.track.clips) {
    if (!underBand || clip.transitionIn === null || clip.fadeIn === 0) continue;
    if (x >= frameToX(clip.start, view) && x < frameToX(clip.start + clip.fadeIn, view)) {
      return { type: "clip", clip, track: row.track, zone: "transition" };
    }
  }
  for (const clip of row.track.clips) {
    const shown = shownSpan(row.track.clips, clip);
    const left = frameToX(shown.start, view);
    const right = frameToX(shown.end, view);
    if (x < left || x >= right) continue;
    // On short clips the edges would cover the whole body; keep a middle to grab.
    const grab = Math.min(m.edgeGrab, (right - left) / 3);
    const zone = x < left + grab ? "start" : x >= right - grab ? "end" : "body";
    return { type: "clip", clip, track: row.track, zone };
  }
  return { type: "track", track: row.track };
}

export function findClip(sequence: Sequence, id: ClipId): { clip: Clip; track: Track } | null {
  for (const track of sequence.tracks) {
    const clip = track.clips.find((c) => c.id === id);
    if (clip) return { clip, track };
  }
  return null;
}

/** The clip and every clip linked to it. Mirrors Project::link_group. */
export function linkGroup(sequence: Sequence, id: ClipId): ClipId[] {
  const found = findClip(sequence, id);
  if (!found) return [];
  const link = found.clip.link;
  if (!link) return [id];
  return sequence.tracks.flatMap((t) => t.clips.filter((c) => c.link === link).map((c) => c.id));
}

/** Frames of media available at the sequence rate, or null for stills. */
export function mediaFrames(project: Project, sequence: Sequence, clip: Clip): number | null {
  const media = project.media.find((m) => m.id === mediaIdOf(clip.source));
  if (!media || media.kind === "image" || media.durationUs === null) return null;
  return microsToFrames(media.durationUs, sequence.format.frameRate);
}

/** Clip edges and the playhead, excluding the clips being dragged. */
export function snapTargets(sequence: Sequence, exclude: Set<ClipId>, playhead: number): number[] {
  const targets = [0, playhead];
  for (const track of sequence.tracks) {
    for (const clip of track.clips) {
      if (exclude.has(clip.id)) continue;
      targets.push(clip.start, clipEnd(clip));
    }
  }
  return targets;
}

/** Nearest target within `threshold` frames of any probe, as a delta to apply. */
export function snapDelta(probes: number[], targets: number[], threshold: number): number {
  let best = 0;
  let bestDistance = threshold + 1;
  for (const probe of probes) {
    for (const target of targets) {
      const distance = Math.abs(target - probe);
      if (distance < bestDistance) {
        bestDistance = distance;
        best = target - probe;
      }
    }
  }
  return bestDistance <= threshold ? best : 0;
}

export interface MovePreview {
  start: number;
  trackId: TrackId;
}

/**
 * Where a moved clip lands: snapped by its start or end, never before zero, and kept on
 * a track of its own kind.
 */
export function previewMove(
  sequence: Sequence,
  clipId: ClipId,
  rawStart: number,
  overTrack: Track | null,
  snap: { enabled: boolean; playhead: number; thresholdFrames: number },
): MovePreview | null {
  const found = findClip(sequence, clipId);
  if (!found) return null;
  const { clip, track } = found;
  let start = Math.round(rawStart);
  if (snap.enabled) {
    const group = new Set(linkGroup(sequence, clipId));
    const targets = snapTargets(sequence, group, snap.playhead);
    start += snapDelta([start, start + clip.duration], targets, snap.thresholdFrames);
  }
  // A linked clip moves with its group, so the earliest member bounds the move.
  const earliest = Math.min(
    ...linkGroup(sequence, clipId).map((id) => findClip(sequence, id)?.clip.start ?? clip.start),
  );
  start = Math.max(start, clip.start - earliest);
  const trackId =
    overTrack && overTrack.kind === track.kind && !overTrack.locked ? overTrack.id : track.id;
  return { start, trackId };
}

/** Where a dragged edge lands, clamped exactly like the core's trim. */
export function previewTrim(
  project: Project,
  sequence: Sequence,
  clipId: ClipId,
  edge: ClipEdge,
  rawFrame: number,
): number | null {
  const group = linkGroup(sequence, clipId);
  if (group.length === 0) return null;
  const members = new Set(group);
  let lower = -Infinity;
  let upper = Infinity;
  for (const id of group) {
    const found = findClip(sequence, id);
    if (!found) return null;
    const { clip, track } = found;
    const others = track.clips.filter((c) => !members.has(c.id));
    if (edge === "start") {
      const neighbourEnd = Math.max(0, ...others.filter((c) => clipEnd(c) <= clip.start).map(clipEnd));
      // At another speed the media before the head is not the same count of frames
      // on the timeline as it is in the file.
      const mediaStart = clip.start - timelineFrames(clip.source.sourceStart, clip.speed);
      lower = Math.max(lower, neighbourEnd, mediaStart, 0);
      upper = Math.min(upper, clipEnd(clip) - 1);
    } else {
      const neighbourStart = Math.min(
        Infinity,
        ...others.filter((c) => c.start >= clipEnd(clip)).map((c) => c.start),
      );
      const total = mediaFrames(project, sequence, clip);
      const mediaEnd =
        total === null ? Infinity : clip.start + timelineFrames(total - clip.source.sourceStart, clip.speed);
      lower = Math.max(lower, clip.start + 1);
      upper = Math.min(upper, neighbourStart, mediaEnd);
    }
  }
  if (lower > upper) return null;
  return Math.min(upper, Math.max(lower, Math.round(rawFrame)));
}

/** Ruler tick spacing in frames: the smallest step at least `minPx` apart. */
export function tickStep(fps: number, zoom: number, minPx: number): number {
  const steps = [1, 2, 5, 10, fps, 2 * fps, 5 * fps, 10 * fps, 30 * fps, 60 * fps, 300 * fps, 600 * fps, 1800 * fps];
  return steps.find((s) => s * zoom >= minPx) ?? steps[steps.length - 1]!;
}
