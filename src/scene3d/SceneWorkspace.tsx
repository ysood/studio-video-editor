import { useCallback, useEffect, useMemo, useState } from "react";
import { useNativeViewerAway } from "../playback/nativeViewer";
import { useShortcut } from "../keyboard";
import { activeSequence } from "../sequences";
import { useDocument, useViewport } from "../store";
import { useTheme } from "../theme";
import { EmptyState, Panel } from "../ui";
import { SIDE_PANEL } from "../workspace/panels";
import { editNodes } from "./dispatch";
import { chooseSceneClip, isSceneClipOf } from "./choose";
import { clipRange, openScene, type OpenScene } from "./edits";
import { InspectorTabs } from "./InspectorTabs";
import { Outliner } from "./Outliner";
import { deleteNode, nodeById } from "./outline";
import type { Tool, ViewMode } from "./protocol";
import { SceneSessionContext, type SceneSession } from "./session";
import { SceneToolbar } from "./SceneToolbar";
import { TimeStrip } from "./TimeStrip";
import { playheadFor, sceneFrameAt } from "./timing";
import { useFrameSync } from "./useFrameSync";
import { useOpenAtClip, usePlayback } from "./usePlayback";
import { useSceneView } from "./useSceneView";
import "./scene3d.css";

/**
 * The 3D page: a viewport, the outliner and the properties beside it, and the clip's
 * time strip under it, all on the one scene the open clip plays.
 *
 * This is the page and nothing else: it finds the clip's scene in the document and puts
 * the parts in their places. Each part reads that scene and writes to it with an edit,
 * so there is no copy of it anywhere on the page, and undo and redo are the app's own.
 */
export function SceneWorkspace() {
  const snapshot = useDocument((s) => s.snapshot);
  const sceneClip = useViewport((s) => s.sceneClip);
  // The picture is a native layer above the webview, so left where the viewer put it
  // it would lie over this page.
  useNativeViewerAway();
  useOpenSomething();
  const open = useMemo(
    () => (snapshot ? openScene(snapshot.project, sceneClip) : null),
    [snapshot, sceneClip],
  );
  return (
    <Panel>
      {/* Keyed by the clip: a different layer opened here is a new page, with nothing
          selected, nothing playing and a new frame. */}
      {open ? (
        <SceneSessionPage key={open.clip.id} open={open} />
      ) : (
        <EmptyState>
          No 3D layer to show. Create one in the bin and place it on the timeline, then double click it to open it here.
        </EmptyState>
      )}
    </Panel>
  );
}

/**
 * Keeps a layer open while this page is shown: the one already open stays until it goes
 * away or the user opens another, and when there is none (or it is not of the sequence on
 * screen, which is what switching sequences does to it) one is chosen. The playhead and
 * selection are read when the choice is made, not subscribed to, so moving either never
 * takes a layer away from the user.
 */
function useOpenSomething() {
  const snapshot = useDocument((s) => s.snapshot);
  const sceneClip = useViewport((s) => s.sceneClip);
  const sequenceId = useViewport((s) => s.activeSequenceId);
  useEffect(() => {
    if (!snapshot) return;
    const { project } = snapshot;
    const sequence = activeSequence(project, sequenceId);
    if (isSceneClipOf(project, sequence, sceneClip)) return;
    const { selection, playhead } = useViewport.getState();
    const chosen = chooseSceneClip(project, sequence, selection, playhead);
    if (chosen !== sceneClip) useViewport.setState({ sceneClip: chosen });
  }, [snapshot, sceneClip, sequenceId]);
}

function SceneSessionPage({ open }: { open: OpenScene }) {
  const { ref, view } = useSceneView();
  const theme = useTheme();
  const { clip, scene, sequence, track } = open;
  const rate = sequence.format.frameRate;
  const playhead = useViewport((s) => s.playhead);
  const [selected, select] = useState<string | null>(null);
  const [tool, setTool] = useState<Tool>("select");
  const [mode, setMode] = useState<ViewMode>("editor");
  const [scriptError, setScriptError] = useState<string | null>(null);
  const locked = track.locked;
  const range = clipRange(clip);
  const frame = sceneFrameAt(clip, playhead);
  const offset = Math.min(clip.duration - 1, Math.max(0, playhead - clip.start));
  // A node that is gone is no selection, whatever was selected when it was there.
  const selectedId = nodeById(scene.nodes, selected)?.id ?? null;
  // Read only means looking: the gizmo is not offered on a locked track.
  const shownTool: Tool = locked ? "select" : tool;

  useOpenAtClip(clip);
  const { playing, togglePlay, pause } = usePlayback(clip, rate);

  useFrameSync(
    view,
    open,
    theme,
    { frame, selectedId, tool: shownTool, mode },
    {
      picked: select,
      // A key in the frame changed its gizmo. On a locked track that is not allowed to
      // stand, or the toolbar would say select over a frame showing a gizmo.
      tool: (next) => (locked ? view?.setTool("select") : setTool(next)),
      status: setScriptError,
      locked: () => locked,
    },
  );

  const seek = useCallback(
    (sceneFrame: number) => {
      pause();
      useViewport.getState().setPlayhead(playheadFor(clip, sceneFrame));
    },
    [clip, pause],
  );
  const step = useCallback(
    (frames: number) => {
      pause();
      const to = useViewport.getState().playhead + frames;
      useViewport.getState().setPlayhead(Math.min(clip.start + clip.duration - 1, Math.max(clip.start, to)));
    },
    [clip.start, clip.duration, pause],
  );

  // This page has the window to itself (the dock is cleared to show it), so the keys
  // here are the page's: the edit page's handlers are not mounted to take them, which is
  // what keeps Delete from reaching a clip on the timeline. Typing in a field never gets
  // here (the shortcut layer leaves text fields alone), and a key pressed inside the
  // viewport stays in the viewport's own frame.
  useShortcut(
    useCallback(
      (e: KeyboardEvent) => {
        if (e.metaKey || e.ctrlKey || e.altKey) return false;
        if (e.key === " ") {
          togglePlay();
          return true;
        }
        if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
          step((e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? Math.round(rate.num / rate.den) : 1));
          return true;
        }
        if ((e.key === "Delete" || e.key === "Backspace") && selectedId !== null) {
          if (!locked) void editNodes(scene.id, (nodes) => deleteNode(nodes, selectedId));
          return true;
        }
        return false;
      },
      [togglePlay, step, rate.num, rate.den, selectedId, locked, scene.id],
    ),
  );

  const session: SceneSession = {
    open,
    rate,
    range,
    frame,
    offset,
    locked,
    selectedId,
    select,
    tool: shownTool,
    setTool,
    mode,
    setMode,
    playing,
    togglePlay,
    seek,
    step,
    scriptError,
  };

  return (
    <SceneSessionContext value={session}>
      <SceneToolbar />
      {/* The side panels' width is the edit page's, so the two pages' panels line up. */}
      <div className="scene-body" style={{ "--scene-side": `${SIDE_PANEL}px` } as React.CSSProperties}>
        <div ref={ref} className="scene-stage" />
        <aside className="scene-side">
          <Outliner />
          <InspectorTabs />
        </aside>
      </div>
      <TimeStrip />
    </SceneSessionContext>
  );
}
