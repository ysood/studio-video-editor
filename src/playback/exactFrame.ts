// Shows a paused frame in the native viewer exactly as the export would draw it.
//
// The native player draws a clip where it is, how large, how turned and how faded
// (ADR-0007). It does not draw a blend mode, a mask, a grade, a lookup table, a title
// or a speed ramp, and for a long time the answer to "what will this look like" was to
// export a still. This asks for that still by itself: while the playhead rests on a
// frame whose clips have something the player cannot draw, the frame is rendered
// through the export's own graph and laid over the picture. Playing, moving the
// playhead or changing the document takes it away until the next rest.

import { useEffect } from "react";

import type { Sequence } from "../bindings/Sequence";
import { ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useActiveSequence, useEditor } from "../store";

/** How long the playhead has to rest before a frame is worth rendering for it. */
const REST_MS = 250;

/**
 * Whether a frame of a sequence has anything on it the native player does not draw.
 *
 * Asked of every enabled video clip under the frame, and of the clip a dissolve is
 * holding on underneath, since a dissolve is one of the things the player shows as
 * something else.
 */
export function needsRender(sequence: Sequence, frame: number): boolean {
  return sequence.tracks.some(
    (track) =>
      track.kind === "video" &&
      track.enabled &&
      track.clips.some((clip) => {
        if (!clip.enabled || frame < clip.start || frame >= clip.start + clip.duration) return false;
        return (
          clip.effects.length > 0 ||
          clip.colorNodes.some((node) => node.enabled) ||
          clip.blend !== "normal" ||
          clip.ramp !== 0 ||
          (clip.keyframes[0]?.color ?? null) !== null ||
          (clip.dissolveIn && frame < clip.start + clip.fadeIn)
        );
      }),
  );
}

// The native still layer outlives each workspace and its viewer component.
let lastRequest = 0;
function nextRequest() {
  lastRequest = Math.max(lastRequest + 1, Date.now());
  return lastRequest;
}

export type FrameState = "source" | "rendering" | "graded" | "unavailable";
export function useExactFrame(busy: boolean, bypassClip: string | null = null, onState?: (state: FrameState) => void) {
  const sequence = useActiveSequence();
  const playing = useEditor((s) => s.playing);
  const playhead = useEditor((s) => s.playhead);
  // A new document is a new object, so its identity is the sign that something changed.
  const project = useEditor((s) => s.snapshot?.project ?? null);
  const wanted = !isBrowserPreview && !playing && !busy && sequence !== null && needsRender(sequence, playhead);
  const sequenceId = sequence?.id ?? null;

  useEffect(() => {
    if (isBrowserPreview) return;
    if (!wanted || sequenceId === null) {
      onState?.("source");
      return;
    }
    onState?.("rendering");
    let current = true;
    let issued = false;
    const timer = window.setTimeout(() => {
      issued = true;
      // A frame that cannot be rendered leaves the player's picture, which is what
      // was there before any of this.
      void ipc.viewerExactFrame(sequenceId, playhead, nextRequest(), bypassClip)
        .then(shown => { if (current) onState?.(shown ? "graded" : "unavailable"); })
        .catch(() => { if (current) onState?.("unavailable"); });
    }, REST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
      if (issued) void ipc.viewerExactFrame(null, 0, nextRequest()).catch(() => {});
    };
  }, [wanted, sequenceId, playhead, project, bypassClip, onState]);
}
