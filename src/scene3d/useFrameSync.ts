import { useEffect, useRef } from "react";
import type { Transform3 } from "../bindings/Transform3";
import type { Theme } from "../theme/types";
import { useDocument, useViewport } from "../store";
import { currentScene, editScene } from "./dispatch";
import { clipRange, moveNodeAtCommand, openScene, type OpenScene } from "./edits";
import type { Tool, ViewMode } from "./protocol";
import type { SceneView } from "./SceneView";
import { revisionHolding, windowScriptReports } from "./scriptShell";
import { sceneFrameAt } from "./timing";

export interface FrameState {
  frame: number;
  selectedId: string | null;
  tool: Tool;
  mode: ViewMode;
}

export interface FrameHandlers {
  picked: (nodeId: string | null) => void;
  tool: (tool: Tool) => void;
  status: (error: string | null) => void;
  /** Whether the page is read only, asked when a report arrives so it is never stale. */
  locked: () => boolean;
}

/**
 * Keeps the frame in step with the page: the scene (loaded whole when the picture
 * changes, an update when only the scene did), the frame to draw, the selection, the
 * tool and the view, and what it reports back.
 *
 * The scene is sent as the document's own object and compared by identity, so an update
 * goes out only when the frame does not already have it.
 */
export function useFrameSync(
  view: SceneView | null,
  open: OpenScene,
  theme: Theme,
  state: FrameState,
  handlers: FrameHandlers,
) {
  const { clip, scene, sequence } = open;
  const { width, height, frameRate } = sequence.format;
  const { start, end } = clipRange(clip);
  const sent = useRef<OpenScene["scene"] | null>(null);
  // What the frame has to be told again after a whole load, which resets it.
  const latest = useRef(state);
  latest.current = state;
  const callbacks = useRef(handlers);
  callbacks.current = handlers;
  // Tells the shell whether the script ran, for an agent that wrote it to read.
  const reports = useRef(windowScriptReports());

  useEffect(() => {
    if (!view) return;
    sent.current = scene;
    reports.current.running(scene.id, revisionHolding(scene), scene.script);
    view.load({ scene, fps: frameRate, width, height, range: { start, end }, theme });
    const { frame, selectedId, tool, mode } = latest.current;
    view.seek(frame);
    view.select(selectedId);
    view.setTool(tool);
    view.setView(mode);
    // The scene itself is deliberately not a dependency: editing it is an update.
  }, [view, clip.id, width, height, frameRate.num, frameRate.den, start, end, theme]);

  useEffect(() => {
    if (!view || sent.current === scene) return;
    sent.current = scene;
    reports.current.running(scene.id, revisionHolding(scene), scene.script);
    view.update(scene);
  }, [view, scene]);

  useEffect(() => void view?.seek(state.frame), [view, state.frame]);
  useEffect(() => void view?.select(state.selectedId), [view, state.selectedId]);
  useEffect(() => void view?.setTool(state.tool), [view, state.tool]);
  useEffect(() => void view?.setView(state.mode), [view, state.mode]);

  useEffect(() => {
    if (!view) return;
    const off = [
      view.on("picked", (nodeId) => callbacks.current.picked(nodeId)),
      view.on("tool", (tool) => callbacks.current.tool(tool)),
      view.on("status", (error) => {
        callbacks.current.status(error);
        void reports.current.status(error);
      }),
      view.on("moved", ({ nodeId, transform, final }) => {
        // A drag in progress is the frame's own picture. Only its end is an edit, so a
        // drag is one step to undo.
        if (final) void moveInDocument(view, nodeId, transform, callbacks.current.locked());
      }),
    ];
    return () => off.forEach((f) => f());
  }, [view]);
}

/**
 * A gizmo's move, written at the frame the playhead is on. The document, the clip and
 * the playhead are read now, not when the handler was put up: a gizmo released after an
 * undo, or after a scrub, must act on things as they are.
 *
 * When the move is not taken (a locked track, a node that went away, a value the core
 * refuses, a drag that ended where it began) the frame is given the document's scene
 * again, because it is showing a drag the document does not have.
 */
async function moveInDocument(view: SceneView, nodeId: string, transform: Transform3, locked: boolean) {
  const { snapshot } = useDocument.getState();
  const open = snapshot ? openScene(snapshot.project, useViewport.getState().sceneClip) : null;
  if (!open) return;
  const taken =
    !locked &&
    (await editScene(open.scene.id, (scene) =>
      moveNodeAtCommand(scene, nodeId, transform, sceneFrameAt(open.clip, useViewport.getState().playhead)),
    ));
  if (taken) return;
  const scene = currentScene(open.scene.id);
  if (scene) view.update(scene);
}
