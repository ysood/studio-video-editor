// What the colour page reads back from the shell about the picture, one hook to a
// thing: what a clip was shot in, the scopes of what is on screen, a picture
// of the clip after each node, and a shot as its nodes grade it.
//
// The last three are the same thing in the shell (pictures.rs): a small picture of the
// clip taken through a table for some of its nodes. They differ in where the small
// picture comes from (the frame the player is showing, or the bin's filmstrip) and in
// whether the result is counted or drawn. Each hook here only asks at the right moment
// and holds the answer, so the page that uses them stays about the page.

import { useEffect, useRef, useState } from "react";
import type { GradedThumb } from "../bindings/GradedThumb";
import type { Encoding } from "../bindings/Encoding";
import type { MediaAsset } from "../bindings/MediaAsset";
import type { NodeThumbs } from "../bindings/NodeThumbs";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import { ipc } from "../ipc";
import { tableLaid } from "../playback/nativeViewer";
import { isBrowserPreview } from "../preview/mode";

/** What everything is delivered as, which is what a file that says nothing is read as. */
const DELIVERY: Encoding = { space: "rec709", gamma: "rec709A" };

/** What each file was shot in, asked once per media and window. */
const sourceAnswers = new Map<string, Promise<Encoding>>();

/**
 * The colour space and gamma a clip was shot in, which its first transform starts
 * from: what the document was told, else what the camera wrote into the file, which a
 * Sony S-Log3 clip names there and nowhere else. The shell works it out, so the one
 * table of what a profile means stays in the core. Undefined while asking.
 */
export function useSourceEncoding(media: MediaAsset | undefined): Encoding | undefined {
  const [answer, setAnswer] = useState<{ id: string; encoding: Encoding } | null>(null);
  const id = media?.kind === "video" ? media.id : null;
  useEffect(() => {
    if (!id) return;
    let asking = sourceAnswers.get(id);
    if (!asking) {
      asking = ipc.mediaSourceEncoding(id).catch(() => DELIVERY);
      sourceAnswers.set(id, asking);
    }
    let current = true;
    void asking.then((encoding) => current && setAnswer({ id, encoding }));
    return () => {
      current = false;
    };
  }, [id]);
  if (!id) return DELIVERY;
  return answer?.id === id ? answer.encoding : undefined;
}

/** The pace of the scopes while the picture moves: about twelve a second. */
const SCOPE_EVERY_MS = 80;
/** How often, and how many times, the player is asked again for a frame it has not
 *  landed on yet. */
const SCOPE_WAIT_MS = 40;
const SCOPE_WAITS = 40;

/**
 * The scopes of the picture on screen: the frame the player has already decoded,
 * through the table it is wearing. Reading that back costs a few milliseconds, so they
 * follow the playhead while it is dragged and the picture while it plays, and are asked
 * for again when the picture is given a new table.
 *
 * `frame` is where the picture is at rest, and null while it plays. Nothing is asked
 * without a sequence.
 */
export function useLiveScopes(
  sequenceId: string | undefined,
  frame: number | null,
  onScopes: (scopes: ScopeTrace) => void,
) {
  const [laid, setLaid] = useState(0);
  useEffect(() => {
    const bump = () => setLaid((n) => n + 1);
    tableLaid.addEventListener("laid", bump);
    return () => tableLaid.removeEventListener("laid", bump);
  }, []);
  const last = useRef(0);
  const report = useRef(onScopes);
  report.current = onScopes;
  useEffect(() => {
    if (!sequenceId) return;
    let current = true;
    let timer = 0;
    let waits = 0;
    const ask = () => {
      last.current = performance.now();
      void ipc
        .viewerScopes(sequenceId, frame)
        .then((scopes) => {
          if (!current) return;
          if (scopes) {
            report.current(scopes);
            waits = 0;
            // While it plays there is a new picture each time; at rest, one answer.
            if (frame === null) timer = window.setTimeout(ask, SCOPE_EVERY_MS);
          } else if (waits++ < SCOPE_WAITS) {
            // The player has not landed on the frame yet.
            timer = window.setTimeout(ask, SCOPE_WAIT_MS);
          }
        })
        .catch(() => {});
    };
    // No more often than the pace above, however fast the playhead is dragged.
    timer = window.setTimeout(ask, Math.max(0, SCOPE_EVERY_MS - (performance.now() - last.current)));
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [sequenceId, frame, laid]);
}

/** How long the playhead and the grade rest before the nodes' pictures are redrawn. */
const THUMB_REST_MS = 200;

/**
 * A picture of a clip after each of its nodes, at the frame at rest. `revision` is
 * anything that changes when the grade does. Null without a sequence or a clip, and
 * where the clip is not the whole picture.
 */
export function useNodeThumbs(
  sequenceId: string | undefined,
  clipId: string | undefined,
  frame: number,
  revision: unknown,
): { clip: string; data: NodeThumbs } | null {
  const [thumbs, setThumbs] = useState<{ clip: string; data: NodeThumbs } | null>(null);
  useEffect(() => {
    if (!sequenceId || !clipId) return;
    let current = true;
    const timer = window.setTimeout(() => {
      void ipc
        .viewerNodeThumbs(sequenceId, clipId, frame)
        .then((data) => current && setThumbs(data ? { clip: clipId, data } : null))
        .catch(() => {});
    }, THUMB_REST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [sequenceId, clipId, frame, revision]);
  return thumbs;
}

/** A shot's graded picture by what it was made from, so one grade is drawn once. */
const gradedThumbs = new Map<string, Promise<GradedThumb | null>>();

/**
 * A shot as its whole chain of nodes leaves it, for the shot strip. `grade` is anything
 * that says what the picture is made from (the clip's nodes and where it starts in its
 * media). Null while asking, where there are no colour nodes, and in a browser.
 */
export function useGradedThumb(
  sequenceId: string | undefined,
  clipId: string,
  grade: string,
): GradedThumb | null {
  const key = `${sequenceId}/${clipId}/${grade}`;
  const [thumb, setThumb] = useState<{ key: string; thumb: GradedThumb | null } | null>(null);
  useEffect(() => {
    if (!sequenceId || isBrowserPreview) return;
    let asking = gradedThumbs.get(key);
    if (!asking) {
      asking = ipc.clipGradedThumb(sequenceId, clipId).catch(() => null);
      gradedThumbs.set(key, asking);
      // A grade being worked on makes a new key at every change; keep the newest few.
      if (gradedThumbs.size > 256) gradedThumbs.delete(gradedThumbs.keys().next().value!);
    }
    let current = true;
    void asking.then((answer) => current && setThumb({ key, thumb: answer }));
    return () => {
      current = false;
    };
  }, [key, sequenceId, clipId]);
  return thumb?.key === key ? thumb.thumb : null;
}
