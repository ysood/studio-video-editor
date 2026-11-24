// Dragging a clip in the viewer (ADR-0006).
//
// The gesture is the same wherever the picture comes from: the web layer decides what a
// pointer is over and what the drag does, and the only difference is who draws the
// handles. On macOS the picture is a native view above the webview, so the overlay is
// pushed to it and mouse events come back as `viewer://pointer`; in the browser preview
// the handles are SVG over the stage and the events are the DOM's own.
//
// One edit per gesture, committed on release, so undo steps through drags rather than
// through pointer moves. While the drag runs only the outline moves: the picture
// follows when the edit lands, the way a timeline drag shows a ghost and the clip moves
// on drop.

import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import type { Clip } from "../bindings/Clip";
import type { Track } from "../bindings/Track";
import { effectOf, frameInClip, mediaIdOf, transformAt } from "../clip";
import { moveClip, setEffect } from "../edits";
import { events, ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useDocument, useViewport, useActiveSequence } from "../store";
import { findClip } from "../timeline/geometry";
import {
  pictureShare,
  changed,
  clipQuad,
  dragged,
  grabAt,
  overlayBox,
  sourceSize,
  type DragStart,
  type OverlayBox,
  type Point,
  type Size,
} from "./framing";

/** The one video clip the handles belong to, or null when they do not belong anywhere. */
function framedClip(
  selection: string[],
  sequence: ReturnType<typeof useActiveSequence>,
): { clip: Clip; track: Track } | null {
  if (!sequence) return null;
  const found = selection
    .map((id) => findClip(sequence, id))
    .filter((f): f is { clip: Clip; track: Track } => f !== null)
    .filter((f) => f.track.kind === "video");
  return found.length === 1 ? found[0]! : null;
}

export interface Framing {
  /** Where to draw the handles, or null for none. Stage pixels, y from the top. */
  box: OverlayBox | null;
  /** True while a drag is running, so the stage can suppress its click. */
  dragging: boolean;
  onPointerDown: (event: React.PointerEvent<HTMLElement>) => void;
  /** The corners of the selected clip's drawn mask, as shares of the box. */
  points: Point[];
  /**
   * True while a click on the picture places a mask point, so the stage does not also
   * take the click as play or pause.
   */
  placing: boolean;
}

/** How far a press may travel and still be a click that places a point. */
const CLICK_SLACK = 4;
/** As `MAX_MASK_POINTS` in the core. */
const MAX_MASK_POINTS = 16;

export function useFraming(stage: RefObject<HTMLElement | null>, enabled = true): Framing {
  const selection = useViewport((s) => s.selection);
  const sequence = useActiveSequence();
  const snapshot = useDocument((s) => s.snapshot);
  const entry = enabled ? framedClip(selection, sequence) : null;
  const format = sequence?.format ?? null;
  const media = entry
    ? (snapshot?.project.media.find((m) => m.id === mediaIdOf(entry.clip.source)) ?? null)
    : null;
  const locked = entry?.track.locked ?? false;

  // The transform the outline shows: the clip's, or where the drag has got to.
  const [preview, setPreview] = useState<DragStart["transform"] | null>(null);
  const drag = useRef<DragStart | null>(null);

  const stageSize = useCallback((): Size | null => {
    const element = stage.current;
    if (!element) return null;
    const rect = element.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0 ? { width: rect.width, height: rect.height } : null;
  }, [stage]);

  // Where the clip is at the playhead, which for one with keyframes is not where it
  // is anywhere else.
  const playhead = useViewport((s) => s.playhead);
  const resting = entry ? transformAt(entry.clip, frameInClip(entry.clip, playhead) - entry.clip.start) : null;
  const transform = preview ?? resting;
  const size = stageSize();
  const box =
    transform && media && format && size ? overlayBox(transform, sourceSize(media, format), format, size) : null;

  // The selected clip's drawn mask, when it has one, whose points are shown on the
  // picture and, while the tool is on, placed by clicking it.
  const maskDrawing = useViewport((s) => s.maskDrawing);
  const mask = entry ? effectOf(entry.clip, "mask") : undefined;
  const polygon = mask?.shape === "polygon" ? mask : null;
  const drawing = useRef(false);
  drawing.current = maskDrawing;
  const press = useRef<Point | null>(null);
  const points = polygon ? polygon.points.map((p) => ({ x: p.x / 1000, y: p.y / 1000 })) : [];

  // Act on a pointer, wherever it came from. Kept in a ref so the native listener does
  // not have to be torn down and rebuilt every time the selection changes.
  const act = useRef<(phase: string, at: Point, shift: boolean) => void>(() => {});
  act.current = (phase, at, shift) => {
    if (!entry || !media || !format) return;
    const stageNow = stageSize();
    if (!stageNow) return;
    const source = sourceSize(media, format);

    // Placing points of a drawn mask: a click that does not travel puts one where
    // it landed on the picture. The clip is not grabbed while this is on, or every
    // click meant for a point would also nudge the clip.
    if (drawing.current && polygon) {
      if (phase === "down") {
        press.current = at;
        return;
      }
      if (phase !== "up" || !press.current) return;
      const travelled = Math.hypot(at.x - press.current.x, at.y - press.current.y);
      press.current = null;
      if (locked || travelled > CLICK_SLACK || polygon.points.length >= MAX_MASK_POINTS || !box) return;
      const share = pictureShare(box, at);
      const within = (value: number) => Math.round(Math.min(1, Math.max(0, value)) * 1000);
      void useDocument.getState().edit(
        setEffect([entry.clip.id], { ...polygon, points: [...polygon.points, { x: within(share.x), y: within(share.y) }] }),
      );
      return;
    }

    if (phase === "down") {
      if (locked) return;
      if (!resting) return;
      const quad = clipQuad(resting, source, { width: format.width, height: format.height });
      const grab = grabAt(at, quad, { width: format.width, height: format.height }, stageNow);
      if (!grab) return;
      drag.current = { grab, transform: resting, at };
      setPreview(resting);
      return;
    }

    const started = drag.current;
    if (!started) return;
    const next = dragged(started, at, source, format, stageNow, { perAxis: shift });
    if (phase === "moved") {
      setPreview(next);
      return;
    }
    drag.current = null;
    setPreview(null);
    // Nothing to undo for a click that did not move anything.
    if (changed(started.transform, next)) {
      void useDocument.getState().edit(
        moveClip(entry.clip, [entry.clip.id], playhead, {
          position: next.position,
          scale: next.scale,
          rotation: next.rotation,
          anchor: next.anchor,
          opacity: next.opacity,
        }),
      );
    }
  };

  // Native: the surface reports the mouse, because it covers the webview.
  useEffect(() => {
    if (isBrowserPreview) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void events
      .onViewerPointer((pointer) => {
        act.current(pointer.phase, { x: pointer.x, y: pointer.y }, pointer.shift);
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Native: push the outline whenever it moves. AppKit measures y from the bottom of
  // the surface, which is the same conversion `viewerSetRect` already makes.
  const pushed = useRef("");
  useEffect(() => {
    if (isBrowserPreview) return;
    const size = stageSize();
    const payload =
      box && size
        ? {
            x: box.x,
            y: size.height - (box.y + box.height),
            width: box.width,
            height: box.height,
            points: points.map((p) => [p.x, p.y] as [number, number]),
            // The affine was worked out with y downwards, so flipping the space flips
            // the two terms that cross the axes, and the vertical shift.
            transform: [
              box.affine[0],
              -box.affine[1],
              -box.affine[2],
              box.affine[3],
              box.affine[4],
              -box.affine[5],
            ] as [number, number, number, number, number, number],
          }
        : null;
    const key = JSON.stringify(payload);
    if (key === pushed.current) return;
    pushed.current = key;
    void ipc.viewerSetOverlay(payload);
  }, [box, stageSize]);

  // Browser preview: the DOM reports the mouse itself, and the pointer is captured so a
  // drag that leaves the stage still finishes.
  //
  // Only there. The native surface covers the stage but the webview still sees the press
  // underneath it, so leaving this on would start the drag from the DOM's coordinates and
  // finish it with the surface's. They differ, and the clip jumped by the difference on
  // every drag.
  const onPointerDown = useCallback(
    (event: React.PointerEvent<HTMLElement>) => {
      const element = stage.current;
      if (!isBrowserPreview || !element) return;
      const rect = element.getBoundingClientRect();
      const at = { x: event.clientX - rect.left, y: event.clientY - rect.top };
      act.current("down", at, event.shiftKey);
      if (!drag.current) return;
      event.preventDefault();
      element.setPointerCapture(event.pointerId);

      const move = (e: PointerEvent) => {
        const r = element.getBoundingClientRect();
        act.current("moved", { x: e.clientX - r.left, y: e.clientY - r.top }, e.shiftKey);
      };
      const up = (e: PointerEvent) => {
        const r = element.getBoundingClientRect();
        act.current("up", { x: e.clientX - r.left, y: e.clientY - r.top }, e.shiftKey);
        element.releasePointerCapture(e.pointerId);
        element.removeEventListener("pointermove", move);
        element.removeEventListener("pointerup", up);
      };
      element.addEventListener("pointermove", move);
      element.addEventListener("pointerup", up);
    },
    [stage],
  );

  return { box, points, placing: maskDrawing && polygon !== null, dragging: preview !== null, onPointerDown };
}
