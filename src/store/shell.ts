// The window around the document: which arrangement of panels, which dialog is open,
// and whether the menus are the system's.
//
// Apart from the document because none of it is about the project. Adding a dialog used
// to mean adding a field to the store that holds the project, which is how a store ends
// up holding twenty things that have nothing to do with each other.

import { create } from "zustand";
import { ipc } from "../ipc";
import type { MediaId } from "../bindings/MediaId";
import type { SequenceFormat } from "../bindings/SequenceFormat";
import type { TrackChoice } from "../bindings/TrackChoice";
import { currentWorkspace, showWorkspace, type WorkspaceName } from "../workspace/layout";

/**
 * An insert held back while the user decides whether the sequence should adopt the
 * clip's format. The sequence can only change while the timeline is empty, so this
 * question can only be asked for the first clip.
 */
export interface PendingInsert {
  mediaId: MediaId;
  frame: number;
  targets: { video?: TrackChoice; audio?: TrackChoice };
  suggested: SequenceFormat;
}

interface ShellState {
  /** The OS menu bar carries the File and Edit menus (macOS), so the top bar omits its own. */
  nativeMenu: boolean;
  exportOpen: boolean;
  newProjectOpen: boolean;
  pendingInsert: PendingInsert | null;
  /** Which arrangement of panels is on screen. UI state, like the sequence shown. */
  workspace: WorkspaceName;

  /** Ask the shell whether the system menu bar is carrying the File and Edit menus. */
  init: () => Promise<void>;
  setExportOpen: (open: boolean) => void;
  setNewProjectOpen: (open: boolean) => void;
  setPendingInsert: (pending: PendingInsert | null) => void;
  /**
   * Show a workspace. `arrange: false` only records which one is showing, for the
   * moment the dock has just filled itself and is telling the store what it chose.
   */
  setWorkspace: (workspace: WorkspaceName, options?: { arrange: boolean }) => void;
}

export const useShell = create<ShellState>((set) => ({
  nativeMenu: false,
  exportOpen: false,
  newProjectOpen: false,
  pendingInsert: null,
  workspace: currentWorkspace(),

  init: async () => {
    // A window that cannot answer has no native menu, which is the safe answer: the
    // top bar then carries its own File menu rather than none.
    set({ nativeMenu: await ipc.nativeMenuActive().catch(() => false) });
  },
  setExportOpen: (exportOpen) => set({ exportOpen }),
  setNewProjectOpen: (newProjectOpen) => set({ newProjectOpen }),
  setPendingInsert: (pendingInsert) => set({ pendingInsert }),
  setWorkspace: (workspace, options) => {
    if (options?.arrange !== false) showWorkspace(workspace);
    set({ workspace });
  },
}));
