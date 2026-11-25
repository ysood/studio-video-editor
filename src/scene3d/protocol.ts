// The messages the host page and the scene frame exchange with `postMessage`, and the
// guards that turn an unknown `data` into one of them. The frame is sandboxed with an
// opaque origin, so the origin of a message says nothing: what is checked is the sender
// (`event.source`, by each side) and the shape (here, by both).

import type { Scene } from "../bindings/Scene";
import type { Transform3 } from "../bindings/Transform3";
import type { Scene3dTokens } from "../theme/types";
import {
  LIMITS,
  frameNumber,
  isInt,
  isLabel,
  isRecord,
  isText,
  matches,
  pictureSize,
  scene,
  transform3,
  type Fields,
  type Shape,
} from "./validate";

export type Tool = "select" | "translate" | "rotate" | "scale";
export type ViewMode = "editor" | "camera";

/** Every colour and size the frame draws with, so the frame itself hardcodes none. */
export interface FrameTheme extends Scene3dTokens {
  /** The outline of the selected node, and the gizmo's active handle. */
  selection: string;
}

export interface FrameRate {
  num: number;
  den: number;
}

/** Host to frame. */
export type HostMessage =
  | {
      type: "load";
      scene: Scene;
      fps: FrameRate;
      /** The sequence's picture size, which is the camera's aspect. */
      width: number;
      height: number;
      /** The scene frames the clip covers, inclusive. */
      range: { start: number; end: number };
      theme: FrameTheme;
    }
  | { type: "scene"; scene: Scene }
  | { type: "seek"; frame: number }
  | { type: "select"; nodeId: string | null }
  | { type: "tool"; tool: Tool }
  | { type: "view"; view: ViewMode }
  | { type: "render"; id: string; frame: number; width: number; height: number };

/** Frame to host. */
export type FrameMessage =
  | { type: "ready" }
  /** Null when a build succeeded; otherwise the script's error, with its line if known. */
  | { type: "status"; error: string | null }
  | { type: "picked"; nodeId: string | null }
  /** A key in the frame (G, R or S) changed the gizmo, so the toolbar can show it. */
  | { type: "tool"; tool: Tool }
  /** `final` is false while a gizmo drag is under way and true on release (or cancel). */
  | { type: "moved"; nodeId: string; transform: Transform3; final: boolean }
  /** RGBA, rows top to bottom, straight alpha, sRGB encoded. Transferred, not copied. */
  | { type: "rendered"; id: string; width: number; height: number; pixels: ArrayBuffer }
  | { type: "renderFailed"; id: string; error: string };

const THEME_SHAPE: Shape<FrameTheme> = {
  background: "color",
  surround: "color",
  ambient: { sky: "color", ground: "color", intensity: "number" },
  grid: { extent: "number", divisions: "number", line: "color", centre: "color" },
  axis: { x: "color", y: "color", z: "color" },
  helper: "color",
  marker: { size: "number", pick: "number" },
  gizmo: { size: "number" },
  clickSlop: "number",
  orbit: { x: "number", y: "number", z: "number", fov: "number", minDistance: "number", maxDistance: "number" },
  selection: "color",
};

const TOOLS: readonly string[] = ["select", "translate", "rotate", "scale"];
const VIEWS: readonly string[] = ["editor", "camera"];

function nodeIdOrNull(value: unknown): string | null | undefined {
  if (value === null) return null;
  return isLabel(value) ? value : undefined;
}

function load(data: Fields): HostMessage | null {
  const doc = scene(data.scene);
  const { fps, range, theme } = data;
  if (!doc || !isRecord(fps) || !isRecord(range)) return null;
  if (!isInt(fps.num, 1, 1_000_000) || !isInt(fps.den, 1, 1_000_000)) return null;
  if (!pictureSize(data.width) || !pictureSize(data.height)) return null;
  const start = frameNumber(range.start);
  const end = frameNumber(range.end);
  if (start === null || end === null || end < start) return null;
  if (!matches<FrameTheme>(THEME_SHAPE, theme)) return null;
  return {
    type: "load",
    scene: doc,
    fps: { num: fps.num, den: fps.den },
    width: data.width,
    height: data.height,
    range: { start, end },
    theme,
  };
}

/** The typed message, or null when `data` is not one the frame understands. */
export function parseHostMessage(data: unknown): HostMessage | null {
  if (!isRecord(data)) return null;
  switch (data.type) {
    case "load":
      return load(data);
    case "scene": {
      const doc = scene(data.scene);
      return doc ? { type: "scene", scene: doc } : null;
    }
    case "seek": {
      const frame = frameNumber(data.frame);
      return frame === null ? null : { type: "seek", frame };
    }
    case "select": {
      const nodeId = nodeIdOrNull(data.nodeId);
      return nodeId === undefined ? null : { type: "select", nodeId };
    }
    case "tool":
      return typeof data.tool === "string" && TOOLS.includes(data.tool)
        ? { type: "tool", tool: data.tool as Tool }
        : null;
    case "view":
      return typeof data.view === "string" && VIEWS.includes(data.view)
        ? { type: "view", view: data.view as ViewMode }
        : null;
    case "render": {
      const frame = frameNumber(data.frame);
      if (!isLabel(data.id) || frame === null) return null;
      if (!pictureSize(data.width) || !pictureSize(data.height)) return null;
      return { type: "render", id: data.id, frame, width: data.width, height: data.height };
    }
    default:
      return null;
  }
}

/** The typed message, or null when `data` is not one a frame is allowed to send. */
export function parseFrameMessage(data: unknown): FrameMessage | null {
  if (!isRecord(data)) return null;
  switch (data.type) {
    case "ready":
      return { type: "ready" };
    case "status":
      if (data.error === null) return { type: "status", error: null };
      return isText(data.error, LIMITS.message) ? { type: "status", error: data.error } : null;
    case "picked": {
      const nodeId = nodeIdOrNull(data.nodeId);
      return nodeId === undefined ? null : { type: "picked", nodeId };
    }
    case "tool":
      return typeof data.tool === "string" && TOOLS.includes(data.tool)
        ? { type: "tool", tool: data.tool as Tool }
        : null;
    case "moved": {
      const transform = transform3(data.transform);
      if (!isLabel(data.nodeId) || !transform || typeof data.final !== "boolean") return null;
      return { type: "moved", nodeId: data.nodeId, transform, final: data.final };
    }
    case "rendered": {
      if (!isLabel(data.id) || !pictureSize(data.width) || !pictureSize(data.height)) return null;
      const { pixels } = data;
      // The length is checked against the claimed size so the host never indexes past it.
      if (!(pixels instanceof ArrayBuffer) || pixels.byteLength !== data.width * data.height * 4) return null;
      return { type: "rendered", id: data.id, width: data.width, height: data.height, pixels };
    }
    case "renderFailed":
      return isLabel(data.id) && isText(data.error, LIMITS.message)
        ? { type: "renderFailed", id: data.id, error: data.error }
        : null;
    default:
      return null;
  }
}
