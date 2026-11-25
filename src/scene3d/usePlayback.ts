import { useCallback, useEffect, useState } from "react";
import type { Clip } from "../bindings/Clip";
import type { Rational } from "../bindings/Rational";
import { useViewport } from "../store";
import { loopedPlayhead, playheadFor, playheadOnOpen } from "./timing";

/**
 * Playing the clip's range in a loop, which moves the app's playhead and nothing else.
 * The native viewer is hidden on this page, so its playback is not an option, and the
 * app's `playing` flag stays false here: it means the viewer is playing, and a viewer
 * that is hidden is not. Leaving for Edit stops the loop (the effect is undone on
 * unmount), so Edit opens paused at the frame this page was on.
 */
export function usePlayback(clip: Clip, rate: Rational) {
  const [playing, setPlaying] = useState(false);
  const { start, duration } = clip;

  useEffect(() => {
    if (!playing) return;
    const from = useViewport.getState().playhead;
    const began = performance.now();
    let frame = requestAnimationFrame(function tick(now) {
      useViewport.getState().setPlayhead(loopedPlayhead({ start, duration }, from, now - began, rate));
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
    // The rate is read through its parts: the sequence's object changes with every edit.
  }, [playing, start, duration, rate.num, rate.den]);

  const togglePlay = useCallback(() => setPlaying((on) => !on), []);
  const pause = useCallback(() => setPlaying(false), []);
  return { playing, togglePlay, pause };
}

/** On opening, stop the app's own playback and bring a playhead from elsewhere to the clip. */
export function useOpenAtClip(clip: Clip) {
  const { id } = clip;
  useEffect(() => {
    const { playhead, setPlayhead, setPlaying } = useViewport.getState();
    setPlaying(false);
    const to = playheadOnOpen(clip, playhead);
    if (to !== null) setPlayhead(to);
    // Once per clip opened: the clip's later edits are not a reason to move the playhead.
  }, [id]);
}

/** The playhead that shows a scene frame, set. */
export function seekScene(clip: Clip, sceneFrame: number) {
  useViewport.getState().setPlayhead(playheadFor(clip, sceneFrame));
}
