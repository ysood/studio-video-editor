// Shows a paused frame in the native viewer exactly as the export would draw it.
//
// The native player draws a clip where it is, how large, how turned and how faded
// (ADR-0007). It does not draw a blend mode, a mask, a grade, a lookup table, a title
// or a speed ramp, and for a long time the answer to "what will this look like" was to
// export a still. This asks for that still by itself: while the playhead rests on a
// frame whose clips have something the player cannot draw, the frame is rendered
// through the export's own graph and laid over the picture. Playing, moving the
// playhead or changing the document takes it away until the next rest.

import { useEffect, useRef } from "react";

import type { Sequence } from "../bindings/Sequence";
import { ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useActiveSequence, useEditor } from "../store";
import { playsGraded } from "./nativeViewer";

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
  if (sequence.managedColor) return true;
  return sequence.tracks.some(
    (track) =>
      track.kind === "video" &&
      track.enabled &&
      track.clips.some((clip) => {
        if (
          !clip.enabled ||
          frame < clip.start ||
          frame >= clip.start + clip.duration
        )
          return false;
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

/**
 * Take the rendered frame off the picture now. For a control that is about to show
 * its own effect live on the player, which the frame laid over it would hide.
 */
export function clearExactFrame() {
  if (isBrowserPreview) return;
  void ipc.viewerExactFrame(null, 0, nextRequest()).catch(() => {});
}

export type FrameState = "source" | "rendering" | "graded" | "unavailable";
export function useExactFrame(
  busy: boolean,
  bypassClip: string | null = null,
  onState?: (state: FrameState) => void,
  onScopes?: (s: import("../bindings/ScopeTrace").ScopeTrace | null) => void,
) {
  const sequence = useActiveSequence();
  const playing = useEditor((s) => s.playing);
  const scrubbing = useEditor((s) => s.scrubbing);
  const playhead = useEditor((s) => s.playhead);
  // A new document is a new object, so its identity is the sign that something changed.
  const project = useEditor((s) => s.snapshot?.project ?? null);
  const wanted =
    !isBrowserPreview &&
    !playing &&
    !scrubbing &&
    !busy &&
    sequence !== null &&
    needsRender(sequence, playhead);
  const sequenceId = sequence?.id ?? null;

  const previous = useRef<{ frame: number; sequence: string | null } | null>(
    null,
  );
  const clearStill = () => {
    void ipc.viewerExactFrame(null, 0, nextRequest()).catch(() => {});
  };
  useEffect(
    () => () => {
      if (!isBrowserPreview) clearStill();
    },
    [],
  );
  useEffect(() => {
    onScopes?.(null);
    if (isBrowserPreview) return;
    const moved =
      previous.current?.frame !== playhead ||
      previous.current?.sequence !== sequenceId;
    previous.current = { frame: playhead, sequence: sequenceId };
    // Where the player shows the grade itself, the frame from before a change is
    // taken off at once: left on, it hides the new grade for as long as its
    // replacement takes to render.
    if (!wanted || moved || playsGraded(sequence)) clearStill();
    if (!wanted || sequenceId === null) {
      onState?.("source");
      return;
    }
    onState?.("rendering");
    let current = true;
    const timer = window.setTimeout(() => {
      // A frame that cannot be rendered leaves the player's picture, which is what
      // was there before any of this.
      void ipc
        .viewerExactFrame(
          sequenceId,
          playhead,
          nextRequest(),
          bypassClip,
          !!onScopes,
        )
        .then((result) => {
          if (current) {
            onState?.(result.shown ? "graded" : "unavailable");
            onScopes?.(result.scopes);
          }
        })
        .catch(() => {
          if (current) onState?.("unavailable");
        });
    }, REST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [wanted, sequenceId, playhead, project, bypassClip, onState, onScopes]);
}
