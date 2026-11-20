// What the window does when the document, or a job on it, moves without the window
// having asked. Kept apart from App so that it can be run without a window: the paths
// here are the ones nobody is watching when they go wrong.

import type { DocumentChanged } from "./bindings/DocumentChanged";
import type { EditCommand } from "./bindings/EditCommand";
import type { JobFinished } from "./bindings/JobFinished";
import type { Snapshot } from "./bindings/Snapshot";

/** The parts of the editor these need, so a test can stand in for it. */
export interface Window {
  snapshot: Snapshot | null;
  setSnapshot: (snapshot: Snapshot) => void;
  notify: (level: "info" | "error", message: string) => void;
  fail: (error: unknown) => void;
  edit: (command: EditCommand) => Promise<unknown>;
  /** Ask the application for the document as it is now. */
  read: () => Promise<Snapshot | null>;
}

/**
 * The assistant edits the document from Rust, where the reply goes to the model and
 * not to this window. The event says only that it moved, so the document is asked for
 * when it is not the one already shown, and what was done is said, so that a timeline
 * changing under the person watching it has a cause.
 */
export async function onDocumentChanged(change: DocumentChanged, window: Window): Promise<void> {
  if (change.source !== "agent" || window.snapshot?.history.revision === change.revision) return;
  try {
    const next = await window.read();
    if (!next) return;
    window.setSnapshot(next);
    if (change.label) window.notify("info", `Assistant: ${change.label}`);
  } catch (error) {
    window.fail(error);
  }
}

/**
 * A proxy is named in the document when its render starts, so that the bin can show
 * it is on its way. One whose render failed or was cancelled was never made, and is
 * taken back out, or the media would go on naming a file that is not there.
 */
export async function onJobFinished(finished: JobFinished, window: Window): Promise<void> {
  if (finished.ok) return;
  const orphan = window.snapshot?.project.media.find((media) => media.proxy === finished.output);
  if (!orphan) return;
  try {
    await window.edit({ type: "SetMediaProxy", mediaId: orphan.id, path: null });
  } catch (error) {
    window.fail(error);
  }
}
