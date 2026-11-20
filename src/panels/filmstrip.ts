// Pictures for the bin's video tiles: a strip of frames across each clip, made once by
// FFmpeg in the shell and kept for as long as the window is open.
//
// The webview's own video element cannot decode every file the editor can (a Sony
// camera's 10 bit 4:2:2 HEVC is one it cannot), so the tile asks the shell, which can.
// Kept at module level, like peaks, because a strip is a fact about a file and not
// state: the key carries the file's fingerprint, so a replaced file is asked about again.

import { useEffect, useState } from "react";
import type { Filmstrip } from "../bindings/Filmstrip";
import type { MediaAsset } from "../bindings/MediaAsset";
import { ipc } from "../ipc";

/** Null for a file the shell could not draw, or a backend with no strips to give. */
const strips = new Map<string, Promise<Filmstrip | null>>();

function keyOf(media: MediaAsset) {
  return `${media.id}:${media.path}:${media.fingerprint.sizeBytes}:${media.fingerprint.modifiedUnixMs}`;
}

/**
 * The strip for a video tile. Undefined while it is being made, null when there is
 * none, in which case the tile falls back to the webview's own video element.
 */
export function useFilmstrip(media: MediaAsset, offline: boolean): Filmstrip | null | undefined {
  const key = keyOf(media);
  const [strip, setStrip] = useState<{ key: string; strip: Filmstrip | null } | null>(null);
  const wanted = media.kind === "video" && !offline;

  useEffect(() => {
    if (!wanted) return;
    let asking = strips.get(key);
    if (!asking) {
      // A failure is remembered as "none", so a file FFmpeg cannot read is not asked
      // about again every time the bin redraws.
      asking = ipc.mediaFilmstrip(media.id).catch(() => null);
      strips.set(key, asking);
    }
    let current = true;
    void asking.then((answer) => {
      if (current) setStrip({ key, strip: answer });
    });
    return () => {
      current = false;
    };
  }, [key, media.id, wanted]);

  if (!wanted) return null;
  return strip?.key === key ? strip.strip : undefined;
}
