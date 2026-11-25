import { useEffect, useMemo, useRef } from "react";
import { useNativeViewerAway } from "../playback/nativeViewer";
import { useDocument, useViewport } from "../store";
import { useTheme } from "../theme";
import { EmptyState, Panel } from "../ui";
import { clipRange, moveNodeCommand, openScene, type OpenScene } from "./edits";
import type { SceneView } from "./SceneView";
import { useSceneView } from "./useSceneView";
import "./scene3d.css";

/**
 * The 3D page, which for now is the frame and nothing around it: the panels, the
 * properties and the time strip are the next layer. What is here is what makes the
 * round trip real, a scene opened from its clip, drawn, moved, and the move written back
 * to the one scene every clip of it shares.
 */
export function SceneWorkspace() {
  const snapshot = useDocument((s) => s.snapshot);
  const sceneClip = useViewport((s) => s.sceneClip);
  // The picture is a native layer above the webview, so left where the viewer put it
  // it would lie over this page.
  useNativeViewerAway();
  const open = useMemo(
    () => (snapshot ? openScene(snapshot.project, sceneClip) : null),
    [snapshot, sceneClip],
  );
  return (
    <Panel>
      {open ? (
        <SceneStage open={open} />
      ) : (
        <EmptyState>Double click a 3D layer on the timeline to open it here.</EmptyState>
      )}
    </Panel>
  );
}

function SceneStage({ open }: { open: OpenScene }) {
  const { ref, view } = useSceneView();
  const theme = useTheme();
  const { clip, scene, sequence } = open;
  const { width, height, frameRate } = sequence.format;
  const { start, end } = clipRange(clip);
  // The scene as the frame was last given it, so a change to the document is sent as an
  // update only when the frame does not already have it. A reference to the document's
  // object and not a copy: the scene stays one object, here and everywhere.
  const sent = useRef<OpenScene["scene"] | null>(null);

  // A new frame, or a different clip, picture size, rate, length or theme: loaded whole.
  useEffect(() => {
    if (!view) return;
    sent.current = scene;
    view.load({ scene, fps: frameRate, width, height, range: { start, end }, theme });
    // The scene itself is deliberately not a dependency: editing it is an update.
  }, [view, clip.id, width, height, frameRate.num, frameRate.den, start, end, theme]);

  useEffect(() => {
    if (!view || sent.current === scene) return;
    sent.current = scene;
    view.update(scene);
  }, [view, scene]);

  useGizmoEdits(view);

  return <div ref={ref} className="scene-stage" />;
}

/**
 * What the frame reports back. The scene is read from the document when a report
 * arrives, never held from when the handlers were put up: a gizmo released after an
 * undo must replace a node in the scene as it is now.
 */
function useGizmoEdits(view: SceneView | null) {
  useEffect(() => {
    if (!view) return;
    const offPicked = view.on("picked", (nodeId) => view.select(nodeId));
    const offMoved = view.on("moved", ({ nodeId, transform, final }) => {
      // A drag in progress is the frame's own picture. Only its end is an edit, so a
      // drag is one step to undo.
      if (!final) return;
      const { snapshot, edit } = useDocument.getState();
      const open = snapshot ? openScene(snapshot.project, useViewport.getState().sceneClip) : null;
      const command = open && moveNodeCommand(open.scene, nodeId, transform);
      if (command) void edit(command);
    });
    return () => {
      offPicked();
      offMoved();
    };
  }, [view]);
}
