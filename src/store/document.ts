// The project, and the only ways it changes.
//
// The document itself is never edited here: an `EditCommand` goes to Rust, and what
// comes back is a whole `Snapshot` that replaces the one before it. So this store holds
// one value and four verbs, and the rule that makes the invariant easy to keep is that
// nothing else in the UI may hold a copy of the project.
//
// What the window is doing with the document, which clips are selected and where the
// playhead is, is `viewport`'s; which dialog is open is `shell`'s. They were one store
// once, and adding a dialog meant editing the document's own state.
//
// This module knows about `status` and nothing else. `viewport` follows it rather than
// the other way about, which is what keeps the dependency one way and the modules
// loadable in any order.

import { create } from "zustand";
import type { EditCommand } from "../bindings/EditCommand";
import type { EditReport } from "../bindings/EditReport";
import type { Snapshot } from "../bindings/Snapshot";
import type { ToolsStatus } from "../bindings/ToolsStatus";
import { ipc } from "../ipc";
import { fail, notify } from "./status";

interface DocumentState {
  snapshot: Snapshot | null;
  /** False until the first snapshot has been asked for, so the home screen does not
   *  flash past on launch before the answer arrives. */
  ready: boolean;
  tools: ToolsStatus | null;

  init: () => Promise<void>;
  setSnapshot: (snapshot: Snapshot) => void;
  closeProject: () => Promise<void>;
  edit: (command: EditCommand) => Promise<EditReport | null>;
  /** Several commands as one step to undo. None is made if any is refused. */
  editAll: (commands: EditCommand[]) => Promise<void>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
}

export const useDocument = create<DocumentState>((set, get) => ({
  snapshot: null,
  ready: false,
  tools: null,

  init: async () => {
    try {
      const [snapshot, tools] = await Promise.all([ipc.snapshot(), ipc.toolsStatus()]);
      // A null snapshot is the ordinary state on launch: no project is open yet.
      set({ snapshot, tools, ready: true });
      if (!tools.ffmpeg || !tools.ffprobe) {
        notify("error", "FFmpeg was not found. Install it with: brew install ffmpeg");
      }
    } catch (error) {
      fail(error);
    }
  },

  setSnapshot: (snapshot) => set({ snapshot }),

  /** Put the project away and return to the home screen. */
  closeProject: async () => {
    try {
      await ipc.closeProject();
      set({ snapshot: null });
    } catch (error) {
      fail(error);
    }
  },

  edit: async (command) => {
    try {
      const { snapshot, report } = await ipc.edit(command);
      get().setSnapshot(snapshot);
      return report;
    } catch (error) {
      fail(error);
      return null;
    }
  },

  editAll: async (commands) => {
    if (commands.length === 0) return;
    try {
      get().setSnapshot(await ipc.editAll(commands));
    } catch (error) {
      fail(error);
    }
  },

  undo: async () => {
    try {
      get().setSnapshot(await ipc.undo());
    } catch (error) {
      fail(error);
    }
  },

  redo: async () => {
    try {
      get().setSnapshot(await ipc.redo());
    } catch (error) {
      fail(error);
    }
  },
}));
