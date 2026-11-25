// How the 3D layers' movies are getting on: which ones the project needs, how far the
// one being drawn has got, and a counter that says a movie has landed.
//
// Its own store, and a leaf like `status`: the baker writes it from outside React, and
// the timeline, the status area and the viewer's sync read it. None of it is the
// document, and none of it survives the window.

import { create } from "zustand";
import type { BakeKey } from "../bindings/BakeKey";
import type { BakeStatus } from "../bindings/BakeStatus";
import type { SceneId } from "../bindings/SceneId";
import type { SequenceId } from "../bindings/SequenceId";

/** The bake being drawn right now. */
export interface BakeProgress {
  key: BakeKey;
  sceneId: SceneId;
  sequenceId: SequenceId;
  /** 0 to 1: the share of its frames the encoder has taken. */
  fraction: number;
}

interface BakeState {
  /** What the project needed the last time the baker asked, in the order it will draw. */
  needed: BakeStatus[];
  active: BakeProgress | null;
  /**
   * Rises every time a movie lands. The viewer's sync lists it among what makes it run
   * again, which is how a layer appears in the viewer without a second way of being
   * shown (a preview built before the movie existed has no picture for the clip).
   */
  revision: number;
  /** Keys this window finished itself, so the shell's own event for them is not a second landing. */
  own: Set<BakeKey>;

  setNeeded: (needed: BakeStatus[]) => void;
  setActive: (active: BakeProgress | null) => void;
  /** A movie is in the cache. `own` is true when this window drew it. */
  landed: (key: BakeKey, source: "own" | "event") => void;
  reset: () => void;
}

export const useBake = create<BakeState>((set) => ({
  needed: [],
  active: null,
  revision: 0,
  own: new Set(),

  setNeeded: (needed) => set({ needed }),
  setActive: (active) => set({ active }),
  landed: (key, source) =>
    set((state) => {
      if (source === "event" && state.own.delete(key)) return {};
      if (source === "own") state.own.add(key);
      return {
        revision: state.revision + 1,
        needed: state.needed.map((s) => (s.request.key === key ? { ...s, ready: true } : s)),
      };
    }),
  reset: () => set({ needed: [], active: null }),
}));

/**
 * The scenes one sequence plays whose movie is not drawn yet, each with how far along
 * it is: 0 while it waits its turn. A scene that is ready is not in the answer, so the
 * timeline draws nothing special for it.
 */
export function unbaked(
  needed: readonly BakeStatus[],
  active: BakeProgress | null,
  sequenceId: SequenceId,
): Map<SceneId, number> {
  const waiting = new Map<SceneId, number>();
  for (const { request, ready } of needed) {
    if (ready || request.sequenceId !== sequenceId) continue;
    waiting.set(request.sceneId, active?.key === request.key ? active.fraction : 0);
  }
  return waiting;
}
