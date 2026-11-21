// What the window is telling the person: one line at the bottom, and how far along the
// one long job is.
//
// Its own store because everything reports here and nothing reads it but the status bar:
// the document store fails an edit, a panel notes a file it could not read, the job
// announces its progress. A store they all write to is a leaf, which is why `fail` can
// be called from anywhere without the document store having to know what a dialog is.

import { create } from "zustand";
import type { JobKind } from "../bindings/JobKind";
import { errorMessage } from "../ipc";

export interface StatusMessage {
  kind: "info" | "error";
  text: string;
}

export interface JobState {
  kind: JobKind;
  fraction: number;
}

interface Status {
  message: StatusMessage | null;
  job: JobState | null;
  notify: (kind: StatusMessage["kind"], text: string) => void;
  /** Report something that went wrong, whatever shape it arrived in. */
  fail: (error: unknown) => void;
  setJob: (job: JobState | null) => void;
}

export const useStatus = create<Status>((set) => ({
  message: null,
  job: null,
  notify: (kind, text) => set({ message: { kind, text } }),
  fail: (error) => set({ message: { kind: "error", text: errorMessage(error) } }),
  setJob: (job) => set({ job }),
}));

/** Report a failure from outside a component, which is where most of them happen. */
export const fail = (error: unknown) => useStatus.getState().fail(error);
export const notify = (kind: StatusMessage["kind"], text: string) =>
  useStatus.getState().notify(kind, text);
