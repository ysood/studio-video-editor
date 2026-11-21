// File-level actions that involve native dialogs. Kept out of components so menus,
// buttons and shortcuts all share one implementation.

import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { ipc } from "./ipc";
import { useDocument, useViewport, useShell, fail, notify } from "./store";
import type { MenuAction } from "./bindings/MenuAction";
import type { SequenceFormat } from "./bindings/SequenceFormat";
import { isTextInput } from "./focus";
import { useChat } from "./panels/chat-store";
import { resetLayout } from "./workspace/layout";
import { activeSequence } from "./sequences";

const PROJECT_FILTER = { name: "Studio project", extensions: ["studio"] };

export const MEDIA_EXTENSIONS = [
  "mov", "mp4", "m4v", "mxf", "mkv", "webm", "avi", "mts", "m2ts", "mpg",
  "wav", "aif", "aiff", "mp3", "m4a", "aac", "flac", "ogg",
  "png", "jpg", "jpeg", "tif", "tiff", "webp",
];

export const DEFAULT_FORMAT: SequenceFormat = {
  width: 1920,
  height: 1080,
  frameRate: { num: 24, den: 1 },
  sampleRate: 48000,
};

/** Ask before throwing away unsaved work. Resolves true when it is safe to continue. */
async function confirmDiscard(): Promise<boolean> {
  const snapshot = useDocument.getState().snapshot;
  if (!snapshot?.history.dirty) return true;
  // A fresh project nobody has touched has nothing to lose.
  if (snapshot.path === null && !snapshot.history.canUndo) return true;
  return ask(`"${snapshot.project.name}" has unsaved changes. Discard them?`, {
    title: "Unsaved changes",
    kind: "warning",
    okLabel: "Discard",
    cancelLabel: "Keep editing",
  });
}

function resetView() {
  useViewport.setState({ selection: [], playhead: 0, playing: false, scrollX: 0 });
}

/**
 * Ask for a name and a place rather than making an untitled project on the spot.
 *
 * The dialog writes the file as it creates it, so there is never a project that exists
 * only in memory: see `NewProjectDialog`.
 */
export async function newProject() {
  const shell = useShell.getState();
  try {
    if (!(await confirmDiscard())) return;
    shell.setNewProjectOpen(true);
  } catch (error) {
    fail(error);
  }
}

/** Put the project away and go back to the home screen. */
export async function closeProject() {
  const doc = useDocument.getState();
  try {
    if (!(await confirmDiscard())) return;
    await doc.closeProject();
    resetView();
  } catch (error) {
    fail(error);
  }
}

export async function openProject() {
  const doc = useDocument.getState();
  try {
    if (!(await confirmDiscard())) return;
    const path = await open({ multiple: false, directory: false, filters: [PROJECT_FILTER] });
    if (typeof path !== "string") return;
    doc.setSnapshot(await ipc.openProject(path));
    resetView();
    notify("info", `Opened ${path}`);
  } catch (error) {
    fail(error);
  }
}

export async function saveProject(saveAs = false) {
  const doc = useDocument.getState();
  const snapshot = doc.snapshot;
  if (!snapshot) return;
  try {
    let path: string | null = saveAs ? null : snapshot.path;
    if (!path) {
      path = await save({
        defaultPath: `${snapshot.project.name}.studio`,
        filters: [PROJECT_FILTER],
      });
      if (!path) return;
    }
    doc.setSnapshot(await ipc.saveProject(path));
    notify("info", `Saved ${path}`);
  } catch (error) {
    fail(error);
  }
}

export async function importMedia() {
  const doc = useDocument.getState();
  try {
    const picked = await open({
      multiple: true,
      directory: false,
      filters: [
        { name: "Media", extensions: MEDIA_EXTENSIONS },
        { name: "All files", extensions: ["*"] },
      ],
    });
    const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
    if (paths.length === 0) return;
    const result = await ipc.importMedia(paths);
    doc.setSnapshot(result.snapshot);
    const added = result.report.createdMedia.length;
    if (result.failed.length > 0) {
      const names = result.failed.map((f) => f.path.split("/").pop()).join(", ");
      notify("error", `Imported ${added}. Could not import ${names}: ${result.failed[0]?.reason}`);
    } else {
      notify("info", `Imported ${added} ${added === 1 ? "file" : "files"}`);
    }
  } catch (error) {
    fail(error);
  }
}

export type { MenuAction };

/**
 * A menu event that arrives this soon after the keyboard ran the same action is the same
 * key press seen twice (the web view and the native menu can both receive a shortcut).
 */
const DUPLICATE_WINDOW_MS = 300;
const lastFromKeyboard = new Map<MenuAction, number>();

/**
 * The one entry point for app-level actions, shared by the native menu, the in-window
 * File menu, buttons and shortcuts, so each action behaves the same wherever it starts.
 */
export function runAction(action: MenuAction, from: "ui" | "keyboard" | "menu" = "ui") {
  const now = performance.now();
  if (from === "keyboard") lastFromKeyboard.set(action, now);
  if (from === "menu" && now - (lastFromKeyboard.get(action) ?? -Infinity) < DUPLICATE_WINDOW_MS) return;

  const view = useViewport.getState();
  const doc = useDocument.getState();
  const shell = useShell.getState();
  switch (action) {
    case "newProject":
      return void newProject();
    case "openProject":
      return void openProject();
    case "closeProject":
      return void closeProject();
    case "save":
      return void saveProject();
    case "saveAs":
      return void saveProject(true);
    case "importMedia":
      return void importMedia();
    case "export": {
      const project = doc.snapshot?.project;
      const hasClips =
        project !== undefined &&
        activeSequence(project, view.activeSequenceId).tracks.some((t) => t.clips.length > 0);
      if (hasClips) shell.setExportOpen(true);
      return;
    }
    case "undo":
    case "redo":
      // The native Edit menu owns Cmd+Z, so a focused text field gets its undo from here.
      if (from === "menu" && isTextInput(document.activeElement)) {
        document.execCommand(action);
        return;
      }
      return void (action === "undo" ? doc.undo() : doc.redo());
    case "resetLayout":
      return resetLayout();
    case "workspaceColor":
      return shell.setWorkspace("color");
    case "workspaceEdit":
      return shell.setWorkspace("edit");
    case "workspaceAssistant":
      return shell.setWorkspace("assistant");
    case "assistantTools":
      return useChat.getState().setToolsOpen(true);
  }
}
