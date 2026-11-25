// Starts the baker once for the window and wires it to the real shell, the real
// document and a hidden scene frame. The rules are in `bake.ts`.

import { useEffect } from "react";
import type { Scene } from "../bindings/Scene";
import type { SceneId } from "../bindings/SceneId";
import { events, ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { fail, useBake, useDocument } from "../store";
import { getTheme } from "../theme";
import { BakeQueue, type BakeHost, type BakeRenderer, type Needs } from "./bake";
import { SceneView } from "./SceneView";
import { windowScriptReports } from "./scriptShell";
import "./scene3d.css";

/** How many times a read is repeated when an edit lands in the middle of it. */
const READ_ATTEMPTS = 3;

/**
 * What the shell says is needed, and the scenes as the shell has them. The two come
 * from one document only if it did not move between the calls, which the revision says.
 */
async function read(): Promise<Needs> {
  for (let attempt = 0; attempt < READ_ATTEMPTS; attempt += 1) {
    const before = await ipc.snapshot();
    if (!before) return { statuses: [], scenes: new Map(), revision: 0, settled: true };
    const statuses = await ipc.sceneBakes();
    const after = await ipc.snapshot();
    if (after?.history.revision !== before.history.revision) continue;
    const scenes = new Map<SceneId, Scene>(before.project.scenes.map((s) => [s.id, s]));
    return { statuses, scenes, revision: before.history.revision, settled: true };
  }
  return { statuses: [], scenes: new Map(), revision: 0, settled: false };
}

function hiddenRenderer(): BakeRenderer {
  const container = document.createElement("div");
  container.className = "scene-bake-host";
  container.setAttribute("aria-hidden", "true");
  document.body.appendChild(container);
  const view = new SceneView(container);
  // A layer only on the timeline is never opened in the workspace, so this frame is the
  // one that finds out whether its script runs.
  const reports = windowScriptReports();
  view.on("status", (error) => void reports.status(error));
  return {
    load: (request, scene, revision) => {
      reports.running(scene.id, revision, scene.script);
      view.load({
        scene,
        fps: request.frameRate,
        width: request.width,
        height: request.height,
        range: { start: 0, end: request.frames - 1 },
        theme: getTheme(),
      });
    },
    renderFrame: (frame, width, height) => view.renderFrame(frame, width, height),
    dispose: () => {
      view.dispose();
      container.remove();
    },
  };
}

function windowHost(): BakeHost {
  const bake = useBake.getState();
  return {
    shell: {
      bakes: ipc.sceneBakes,
      begin: ipc.sceneBakeBegin,
      frame: ipc.sceneBakeFrame,
      finish: ipc.sceneBakeFinish,
      cancel: ipc.sceneBakeCancel,
    },
    createRenderer: hiddenRenderer,
    read,
    needed: bake.setNeeded,
    progress: bake.setActive,
    baked: (key) => bake.landed(key, "own"),
    failed: fail,
  };
}

/** Bake what the open project needs, for as long as the window is open. Mount it once. */
export function useBaker(): void {
  useEffect(() => {
    // Nothing is drawn in a browser: there is no shell to encode the movie.
    if (isBrowserPreview) return;
    const queue = new BakeQueue(windowHost());
    queue.touch();
    const unsubscribe = useDocument.subscribe((state, previous) => {
      if (state.snapshot?.project !== previous.snapshot?.project) queue.touch();
    });
    // A movie from somewhere else (another window, a bake the app left from last time)
    // lands the same way as one drawn here.
    const listening = events.onSceneBaked(({ key }) => useBake.getState().landed(key, "event"));
    return () => {
      unsubscribe();
      queue.dispose();
      useBake.getState().reset();
      void listening.then((unlisten) => unlisten());
    };
  }, []);
}
