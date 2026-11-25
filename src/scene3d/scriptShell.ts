// The real shell and document behind a `ScriptReporter`.

import type { Scene } from "../bindings/Scene";
import { ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useDocument } from "../store";
import { ScriptReporter, type ScriptShell } from "./scriptReports";

const shell: ScriptShell = {
  revision: async () => (await ipc.snapshot())?.history.revision ?? null,
  keys: ipc.sceneScriptKeys,
  report: ipc.sceneScriptReport,
};

/** A reporter for one frame. It does nothing in a browser, where there is no shell. */
export function windowScriptReports(): ScriptReporter {
  return new ScriptReporter(shell, !isBrowserPreview);
}

/**
 * The revision of the document if it still holds exactly this scene, else null. The
 * visible frame is handed the document's own object, so identity says whether the
 * revision on record is the one the scene came from.
 */
export function revisionHolding(scene: Scene): number | null {
  const snapshot = useDocument.getState().snapshot;
  const held = snapshot?.project.scenes.find((s) => s.id === scene.id);
  return snapshot && held === scene ? snapshot.history.revision : null;
}
