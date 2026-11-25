// Where the window is looking: which sequence, which clips, which frame, how close in.
//
// None of this is an edit, which is the whole reason it is apart from the document: a
// selection survives an undo, a playhead means nothing to a renderer, and two windows
// on one project would each have their own. It follows the document rather than being
// part of it, which is what the subscription at the bottom does.

import { create } from "zustand";
import type { ClipId } from "../bindings/ClipId";
import type { Snapshot } from "../bindings/Snapshot";
import { activeSequence } from "../sequences";
import { useDocument } from "./document";
import { useShell } from "./shell";

export const ZOOM_MIN = 0.25; // pixels per frame
export const ZOOM_MAX = 40;

/** Where you were in one timeline: kept per sequence, so switching does not move it. */
interface SequenceView {
  playhead: number;
  zoom: number;
  scrollX: number;
}

const DEFAULT_VIEW: SequenceView = { playhead: 0, zoom: 4, scrollX: 0 };

const ACTIVE_KEY = "studio.activeSequence";

/** Which sequence was open, per project, so reopening lands where you left. */
function rememberedSequence(projectId: string): string | null {
  try {
    const all = JSON.parse(localStorage.getItem(ACTIVE_KEY) ?? "{}") as Record<string, string>;
    return all[projectId] ?? null;
  } catch {
    return null;
  }
}

function rememberSequence(projectId: string, sequenceId: string) {
  try {
    const all = JSON.parse(localStorage.getItem(ACTIVE_KEY) ?? "{}") as Record<string, string>;
    all[projectId] = sequenceId;
    localStorage.setItem(ACTIVE_KEY, JSON.stringify(all));
  } catch {
    // Remembering is a convenience; a project still opens without it.
  }
}

interface ViewportState {
  selection: ClipId[];
  /**
   * The transition that is selected, named by the clip it leads into, or null. The
   * clip and whatever is linked to it are in `selection` as well, so everything that
   * asks what is selected still has an answer; this says that it is the transition on
   * that clip that was picked, not the clip.
   */
  transition: ClipId | null;
  playhead: number;
  playing: boolean;
  scrubbing: boolean;
  reviewState: "source" | "building" | "ready" | "failed";
  zoom: number;
  scrollX: number;
  /**
   * Whether a click on the picture places a point of the selected clip's drawn mask,
   * instead of grabbing the clip. View state: which tool is in the hand.
   */
  maskDrawing: boolean;
  /**
   * The clip of a 3D layer the 3D workspace is open on, or null. View state, like the
   * sequence shown: it names a clip and holds nothing of the scene, which is read from
   * the document every time it is drawn.
   */
  sceneClip: ClipId | null;
  /** Which sequence the window is showing. Switching is not an edit. */
  activeSequenceId: string | null;
  /** The playhead, zoom and scroll of every sequence visited this session. */
  views: Record<string, SequenceView>;

  select: (ids: ClipId[], mode?: "replace" | "toggle") => void;
  /** Pick the transition into a clip. `group` is that clip and what is linked to it. */
  selectTransition: (id: ClipId, group: ClipId[]) => void;
  setPlayhead: (frame: number) => void;
  setPlaying: (playing: boolean) => void;
  setZoom: (zoom: number) => void;
  setScrollX: (scrollX: number) => void;
  setMaskDrawing: (on: boolean) => void;
  setActiveSequence: (id: string) => void;
  /** Open the 3D workspace on a clip of a 3D layer. */
  openScene: (clipId: ClipId) => void;
  /** Forget where we were looking, for a project that has just been put away. */
  reset: () => void;
}

export const useViewport = create<ViewportState>((set) => ({
  selection: [],
  transition: null,
  playhead: 0,
  playing: false,
  scrubbing: false,
  reviewState: "source",
  zoom: 4,
  scrollX: 0,
  maskDrawing: false,
  sceneClip: null,
  activeSequenceId: null,
  views: {},

  select: (ids, mode = "replace") =>
    set((state) => {
      // Picking clips is picking something other than a transition.
      if (mode === "replace") return { selection: ids, transition: null };
      const next = new Set(state.selection);
      for (const id of ids) {
        if (next.has(id)) next.delete(id);
        else next.add(id);
      }
      return { selection: [...next], transition: null };
    }),
  selectTransition: (id, group) => set({ selection: group, transition: id }),

  setPlayhead: (frame) => set({ playhead: Math.max(0, Math.round(frame)) }),
  setPlaying: (playing) => set({ playing }),
  setZoom: (zoom) => set({ zoom: Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom)) }),
  setScrollX: (scrollX) => set({ scrollX: Math.max(0, scrollX) }),
  setMaskDrawing: (maskDrawing) => set({ maskDrawing }),
  reset: () =>
    set({ selection: [], transition: null, sceneClip: null, playhead: 0, playing: false, scrollX: 0, views: {} }),

  openScene: (clipId) => {
    set({ sceneClip: clipId });
    useShell.getState().setWorkspace("scene");
  },

  // Switching timelines keeps each one's playhead, zoom and scroll where it was. A
  // single shared playhead would jump to a frame that means nothing in the sequence
  // being opened, and on a shorter one would sit past the end.
  setActiveSequence: (id) =>
    set((state) => {
      const snapshot = useDocument.getState().snapshot;
      if (!snapshot) return { activeSequenceId: id };
      const leaving = activeSequence(snapshot.project, state.activeSequenceId).id;
      if (leaving === id) return {};
      const views = {
        ...state.views,
        [leaving]: { playhead: state.playhead, zoom: state.zoom, scrollX: state.scrollX },
      };
      rememberSequence(snapshot.project.id, id);
      return { activeSequenceId: id, views, ...(views[id] ?? DEFAULT_VIEW) };
    }),
}));

/**
 * Which sequence to show after the project changed. Keeps the one on screen if it is
 * still there, otherwise the one this project was last left on, otherwise the first.
 * A sequence can be deleted, or a different project opened, while one is shown.
 */
function openSequence(snapshot: Snapshot, current: string | null): string | null {
  const exists = (id: string | null) =>
    id !== null && snapshot.project.sequences.some((q) => q.id === id);
  if (exists(current)) return current;
  const remembered = rememberedSequence(snapshot.project.id);
  return exists(remembered) ? remembered : null;
}

/** Whether the clip a selected transition leads into still has one. */
function stillThere(id: ClipId | null, snapshot: Snapshot): boolean {
  if (id === null) return false;
  return snapshot.project.sequences.some((q) =>
    q.tracks.some((t) => t.clips.some((c) => c.id === id && c.transitionIn !== null)),
  );
}

/** Whether a clip of a 3D layer with this id is still on any timeline. */
function sceneClipThere(id: ClipId | null, snapshot: Snapshot): boolean {
  if (id === null) return false;
  return snapshot.project.sequences.some((q) =>
    q.tracks.some((t) => t.clips.some((c) => c.id === id && c.source.type === "scene")),
  );
}

/** Keep only selected ids that still exist after the project changed. */
function pruneSelection(selection: ClipId[], snapshot: Snapshot): ClipId[] {
  const live = new Set<string>();
  for (const track of snapshot.project.sequences.flatMap((q) => q.tracks)) {
    for (const clip of track.clips) live.add(clip.id);
  }
  return selection.filter((id) => live.has(id));
}

// The viewport follows the document, rather than the document reaching in to correct
// it. A clip that has just been deleted cannot stay selected and a sequence that has
// been removed cannot stay open, but neither is the document's business to know.
//
// Every document change is re-checked rather than only a change of snapshot identity:
// the same snapshot handed back after a project is reopened is a real case, and it is
// the one where the sequence to show has to be worked out again.
function same(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((id, i) => id === b[i]);
}

useDocument.subscribe((state) => {
  const snapshot = state.snapshot;
  if (!snapshot) {
    const view = useViewport.getState();
    if (view.activeSequenceId !== null || view.selection.length > 0 || view.sceneClip !== null) view.reset();
    return;
  }
  const view = useViewport.getState();
  const selection = pruneSelection(view.selection, snapshot);
  const activeSequenceId = openSequence(snapshot, view.activeSequenceId);
  // Nothing is set unless something moved: a store that writes on every notification
  // re-renders every panel that reads it.
  // A transition that was taken off, or whose clip has gone, is no longer selected.
  const transition = stillThere(view.transition, snapshot) ? view.transition : null;
  // The 3D workspace is open on a clip that has been deleted (or whose project has gone):
  // it falls back to its empty state rather than drawing a scene nobody placed.
  const sceneClip = sceneClipThere(view.sceneClip, snapshot) ? view.sceneClip : null;
  if (
    activeSequenceId === view.activeSequenceId &&
    same(selection, view.selection) &&
    transition === view.transition &&
    sceneClip === view.sceneClip
  )
    return;
  useViewport.setState({ selection, activeSequenceId, transition, sceneClip });
});
