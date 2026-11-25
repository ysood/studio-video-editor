// What the frame's shell (the page's main thread) and its worker say to each other. The
// host's protocol (../protocol.ts) is untouched: the shell relays a HostMessage to the
// worker as it is, and the worker's FrameMessages go to the host as they are.

import type { FrameMessage, HostMessage } from "../protocol";

/** The fields three.js's controls read off a pointer, wheel or key event. */
export interface WireInput {
  type: "pointerdown" | "pointermove" | "pointerup" | "pointercancel" | "wheel" | "contextmenu" | "keydown";
  /** Relative to the canvas's top left, which is what a bounding rect of zero origin implies. */
  clientX: number;
  clientY: number;
  pageX: number;
  pageY: number;
  button: number;
  pointerId: number;
  pointerType: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  deltaY: number;
  deltaMode: number;
  key: string;
  code: string;
  repeat: boolean;
}

/** The canvas's size in CSS pixels, and the screen's density. */
export interface CanvasSize {
  width: number;
  height: number;
  pixelRatio: number;
}

/** What the shell can ask of the worker: the host's messages and the shell's own. */
export type WorkerBody =
  | HostMessage
  /** Transferred: a canvas can be handed over once. */
  | { type: "surface"; canvas: OffscreenCanvas }
  | ({ type: "resize" } & CanvasSize)
  | { type: "input"; event: WireInput }
  /** The script text that hung a worker before, so a new worker does not run it again. */
  | { type: "block"; script: string; reason: string }
  | { type: "ping" };

export interface ToWorker {
  seq: number;
  body: WorkerBody;
}

/** Sent after each message is handled, however it ended. */
export interface Ack {
  type: "ack";
  seq: number;
}

export type FromWorker = FrameMessage | Ack;
