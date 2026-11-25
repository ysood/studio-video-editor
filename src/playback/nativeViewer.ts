// Keeps the native preview surface in step with the UI (ADR-0003).
//
// The surface is an AVPlayerLayer in a native view sitting over the viewer's matte. The
// web side owns where it goes and when it plays; AVFoundation owns the picture and the
// clock. The playhead follows the player rather than wall time, so there is one clock
// and the number on screen always matches the frame being shown.

import { useCallback, useEffect, useRef, type RefObject } from "react";
import type { Sequence } from "../bindings/Sequence";

import { microsToFrames } from "../format";
import { events, ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useOverlaysOpen } from "../ui/overlay";
import { useBake, useDocument, useViewport, useStatus, useActiveSequence } from "../store";
import { sequenceEnd } from "./resolve";

/**
 * Whether the player can show a managed sequence graded by itself: one track of
 * picture, so one clip is the whole picture at any frame and its colour table can be
 * laid over the player. More than one and the layers each want their own table, which
 * a player cannot do, so the sequence is rendered as a review movie instead.
 */
/**
 * Says when the picture has been given the colour table of the clip now under it, so
 * what measures the picture (the scopes) can measure it again through the new one.
 */
export const tableLaid = new EventTarget();

export function playsGraded(sequence: Sequence | null): boolean {
  if (!sequence?.timelineColor) return false;
  const pictures = sequence.tracks.filter(
    (track) => track.kind === "video" && track.enabled && track.clips.some((clip) => clip.enabled),
  );
  return pictures.length <= 1;
}

/** The one enabled picture clip under a frame, which is whose table the player wears. */
function clipUnder(sequence: Sequence | null, frame: number): string | null {
  for (const track of sequence?.tracks ?? []) {
    if (track.kind !== "video" || !track.enabled) continue;
    const clip = track.clips.find(
      (c) => c.enabled && frame >= c.start && frame < c.start + c.duration,
    );
    if (clip) return clip.id;
  }
  return null;
}

/**
 * Sequences whose review movie last failed. A build that failed once is likely to
 * fail the same way after the next edit, and each try is a whole render, so one that
 * has failed waits for the edits to stop for a good while before it is tried again.
 */
const failedReviews = new Set<string>();
const REVIEW_AFTER_MS = 350;
const REVIEW_AFTER_A_FAILURE_MS = 5000;

let reviewToken = 0;
const nextReview = () => (reviewToken = Math.max(reviewToken + 1, Date.now()));

/**
 * Takes the native picture out of the way while a page with no viewer of its own is on
 * screen, and puts it back after. The surface is a view above the webview and stays
 * where the last viewer left it, so without this a page like the 3D workspace is drawn
 * under a stale picture.
 */
export function useNativeViewerAway() {
  useEffect(() => {
    awayCount += 1;
    if (isBrowserPreview) return () => void (awayCount -= 1);
    void ipc.viewerSetHidden(true);
    return () => {
      awayCount -= 1;
      void ipc.viewerSetHidden(false);
    };
  }, []);
}

/**
 * How many pages are holding the picture away. While one is, the page owns the playhead
 * and the hidden player's clock is not allowed to write it: the player still runs and
 * still reports its time (it was seeked to the page's frame and settles near it, not on
 * it), and a report that is believed moves the playhead out from under the page.
 */
let awayCount = 0;

/** Whether a time the player reported is the playhead's to follow. */
export function followsPlayer(playing: boolean, away: number): boolean {
  return playing && away === 0;
}

export function useNativeViewer(stage: RefObject<HTMLElement | null>) {
  const snapshot = useDocument((s) => s.snapshot);
  const reviewState = useViewport(s => s.reviewState);
  const playing = useViewport((s) => s.playing);
  const playhead = useViewport((s) => s.playhead);
  // A 3D layer's movie arriving is a reason to build the composition again, the same as
  // an edit: what was built before it landed has no picture for the layer.
  const bakeRevision = useBake((s) => s.revision);
  const lastRect = useRef("");
  // Whether the surface is currently out of the way. Held in a ref so the effect that
  // puts it back knows there is something to put back.
  const hidden = useRef(false);
  // The last frame the player reported, so its own updates do not bounce back as seeks.
  const fromPlayer = useRef<number | null>(null);

  const sequence = useActiveSequence();
  const sequenceId = sequence?.id ?? null;
  const rate = sequence?.format.frameRate ?? { num: 24, den: 1 };
  const num = rate.num;
  const den = rate.den;
  const end = sequence ? sequenceEnd(sequence) : 0;

  // The surface is positioned in CSS pixels, which match AppKit points because the
  // webview fills the window. Pushed only when it actually moves, since this runs on
  // every render.
  const pushRect = useCallback(() => {
    const element = stage.current;
    if (isBrowserPreview || !element) return;
    const rect = element.getBoundingClientRect();
    const key = `${rect.x},${rect.y},${rect.width},${rect.height}`;
    if (key === lastRect.current) return;
    lastRect.current = key;
    void ipc.viewerSetRect(rect.x, rect.y, rect.width, rect.height);
  }, [stage]);

  useEffect(pushRect);

  const setHidden = useCallback((next: boolean) => {
    if (hidden.current === next) return;
    hidden.current = next;
    void ipc.viewerSetHidden(next);
  }, []);

  // The surface is a native view above the webview, so it paints over anything the web
  // layer draws in the same place: a dialog over the viewer comes out half buried. While
  // something is open, step aside. A modal always counts, because it takes the whole
  // window; a menu or popover only counts where it actually reaches the picture, so
  // right-clicking a clip does not blank the viewer. Menus move while open, so the test
  // runs per frame, which costs nothing because it only runs while one is open.
  const overlaysOpen = useOverlaysOpen();
  useEffect(() => {
    if (isBrowserPreview) return;
    if (!overlaysOpen) {
      setHidden(false);
      return;
    }
    let frame = 0;
    const tick = () => {
      const element = stage.current;
      if (element) {
        const picture = element.getBoundingClientRect();
        setHidden(
          document.querySelector("dialog[open]") !== null ||
            [...document.querySelectorAll(".ui-overlay")].some((node) => {
              const over = node.getBoundingClientRect();
              return (
                over.width > 0 &&
                over.height > 0 &&
                over.left < picture.right &&
                over.right > picture.left &&
                over.top < picture.bottom &&
                over.bottom > picture.top
              );
            }),
        );
      }
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, [overlaysOpen, stage, setHidden]);

  // Dockview can resize the panel without re-rendering this component.
  useEffect(() => {
    const element = stage.current;
    if (isBrowserPreview || !element) return;
    const observer = new ResizeObserver(pushRect);
    observer.observe(element);
    window.addEventListener("resize", pushRect);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", pushRect);
    };
  }, [stage, pushRect]);

  // The composition is derived, so it is rebuilt after every edit, and again when
  // another sequence is opened. The playhead goes with it: rebuilding replaces the
  // player's item, which would otherwise leave the viewer showing the first frame of the
  // timeline instead of the frame you are on.
  useEffect(() => {
    if (isBrowserPreview || !sequenceId) return;
    // A sequence the player can show graded by itself needs no review movie, and
    // that is most of them: a grade is then seen the moment it changes.
    const managed = !!sequence?.timelineColor && end > 0 && !playsGraded(sequence);
    const token = nextReview();
    let current = true;
    useViewport.setState({ reviewState: managed ? "building" : "source" });
    void ipc.viewerSync(sequenceId, useViewport.getState().playhead);
    const timer = window.setTimeout(() => {
      if (!managed) return;
      void ipc.viewerReview(sequenceId, token).then(async key => {
        if (!key || !current) return;
        await ipc.viewerSync(sequenceId, useViewport.getState().playhead, key);
        failedReviews.delete(sequenceId);
        if (current) useViewport.setState({reviewState: "ready"});
      }).catch(error => {
        failedReviews.add(sequenceId);
        if (current) {
          useViewport.setState({reviewState:"failed", playing:false});
          useStatus.getState().fail(error);
        }
      });
    }, failedReviews.has(sequenceId) ? REVIEW_AFTER_A_FAILURE_MS : REVIEW_AFTER_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
      if (managed) void ipc.viewerReview(null, nextReview());
    };
  }, [snapshot?.project, sequenceId, sequence, end, bakeRevision]);

  // Follow the player's clock while it runs, and stop when it reaches the end.
  useEffect(() => {
    if (isBrowserPreview) return;
    const { setPlayhead, setPlaying } = useViewport.getState();
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void events
      .onViewerTime((micros: number) => {
        if (!followsPlayer(useViewport.getState().playing, awayCount)) return;
        const frame = Math.min(microsToFrames(micros, { num, den }), end);
        fromPlayer.current = frame;
        setPlayhead(frame);
        if (frame >= end) setPlaying(false);
      })
      .then((fn: () => void) => {
        if (cancelled) fn();
        else unlisten = fn;
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [num, den, end]);

  useEffect(() => {
    if (isBrowserPreview) return;
    const awaited = !!sequence?.timelineColor && !playsGraded(sequence);
    if (!playing || !sequenceId || (awaited && reviewState !== "ready")) {
      void ipc.viewerPause();
      return;
    }
    // Start from where the playhead is, then hand timing to AVFoundation.
    let current = true;
    void ipc.viewerSeek(sequenceId, useViewport.getState().playhead).then(() => {
      if (current) return ipc.viewerPlay();
    });
    return () => { current = false; };
  }, [playing, sequenceId, sequence?.timelineColor, reviewState]);

  // The table follows the clip under the playhead, and is asked for again only when
  // that is a different clip or the document has changed, not once a frame.
  const live = playsGraded(sequence);
  const under = clipUnder(sequence, playhead);
  const atChange = useRef(playhead);
  atChange.current = playhead;
  useEffect(() => {
    if (isBrowserPreview || !sequenceId) return;
    void ipc
      .viewerTable(sequenceId, atChange.current, live)
      .then(() => tableLaid.dispatchEvent(new Event("laid")))
      .catch(() => {});
  }, [sequenceId, live, under, snapshot?.project]);

  // Scrubbing only. During playback the player is the clock, and a seek per reported
  // frame would flush the decoder.
  useEffect(() => {
    if (isBrowserPreview || playing || !sequenceId) return;
    const reported = fromPlayer.current;
    fromPlayer.current = null;
    if (reported === playhead) return;
    void ipc.viewerSeek(sequenceId, playhead);
  }, [playhead, playing, sequenceId]);
}
