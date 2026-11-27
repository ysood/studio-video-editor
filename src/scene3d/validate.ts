// Guards for data that crossed a postMessage boundary. Both sides distrust the other:
// the frame runs a project's script, and the frame's own page can be sent a message by
// anything that holds a reference to its window. Each guard answers a typed value or
// null, never a partly checked one.

import type { Rgb } from "../bindings/Rgb";
import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import type { NodeKind } from "../bindings/NodeKind";
import type { NodeKeyframe } from "../bindings/NodeKeyframe";
import type { Transform3 } from "../bindings/Transform3";
import type { Vec3 } from "../bindings/Vec3";

export type Fields = Record<string, unknown>;

/** The bounds of the Rust document (`crates/studio-core/src/scene.rs`). */
export const LIMITS = {
  nodes: 512,
  script: 64 * 1024,
  keyframes: 1024,
  milli: 2 ** 31,
  minFov: 1000,
  maxFov: 179_000,
  maxIntensity: 100_000,
  text: 1024,
  /** Larger than any screen, and the most a WebGL drawing buffer is trusted to give. */
  picture: 16_384,
  message: 10_000,
} as const;

export function isRecord(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function isInt(value: unknown, min = -LIMITS.milli, max = LIMITS.milli - 1): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;
}

export function isText(value: unknown, max: number = LIMITS.text): value is string {
  return typeof value === "string" && value.length <= max;
}

/** An id or a name: present, and short. */
export function isLabel(value: unknown): value is string {
  return isText(value) && value.length > 0;
}

function vec3(value: unknown): Vec3 | null {
  if (!isRecord(value) || !isInt(value.x) || !isInt(value.y) || !isInt(value.z)) return null;
  return { x: value.x, y: value.y, z: value.z };
}

export function transform3(value: unknown): Transform3 | null {
  if (!isRecord(value)) return null;
  const position = vec3(value.position);
  const rotation = vec3(value.rotation);
  const scale = vec3(value.scale);
  if (!position || !rotation || !scale) return null;
  // A zero scale has no size and would give three.js a singular matrix.
  if (scale.x === 0 || scale.y === 0 || scale.z === 0) return null;
  return { position, rotation, scale };
}

function colour(value: unknown): Rgb | null {
  if (!isRecord(value) || !isInt(value.r, 0, 255) || !isInt(value.g, 0, 255) || !isInt(value.b, 0, 255)) {
    return null;
  }
  return { r: value.r, g: value.g, b: value.b };
}

function nodeKind(value: unknown): NodeKind | null {
  if (!isRecord(value)) return null;
  switch (value.type) {
    case "cube":
    case "sphere":
    case "plane":
    case "cylinder":
    case "cone":
    case "torus":
    case "empty":
      return { type: value.type };
    case "camera":
      return isInt(value.fov, LIMITS.minFov, LIMITS.maxFov) ? { type: "camera", fov: value.fov } : null;
    case "light":
      if ((value.light !== "sun" && value.light !== "point") || !isInt(value.intensity, 0, LIMITS.maxIntensity)) {
        return null;
      }
      return { type: "light", light: value.light, intensity: value.intensity };
    default:
      return null;
  }
}

function keyframes(value: unknown): NodeKeyframe[] | null {
  if (!Array.isArray(value) || value.length > LIMITS.keyframes) return null;
  const keys: NodeKeyframe[] = [];
  for (const item of value) {
    if (!isRecord(item) || !isInt(item.at, 0, Number.MAX_SAFE_INTEGER)) return null;
    const transform = transform3(item.transform);
    if (!transform) return null;
    const previous = keys[keys.length - 1];
    // Sorted, one to a frame: the interpolation searches on it.
    if (previous && previous.at >= item.at) return null;
    keys.push({ at: item.at, transform });
  }
  return keys;
}

function sceneNode(value: unknown): SceneNode | null {
  if (!isRecord(value) || !isLabel(value.id) || !isText(value.name) || typeof value.visible !== "boolean") {
    return null;
  }
  const kind = nodeKind(value.kind);
  const transform = transform3(value.transform);
  const color = colour(value.color);
  const keys = keyframes(value.keyframes);
  if (!kind || !transform || !color || !keys) return null;
  return { id: value.id, name: value.name, kind, visible: value.visible, transform, color, keyframes: keys };
}

export function scene(value: unknown): Scene | null {
  if (!isRecord(value) || !isLabel(value.id) || !isText(value.name)) return null;
  if (!isText(value.script, LIMITS.script)) return null;
  if (!Array.isArray(value.nodes) || value.nodes.length > LIMITS.nodes) return null;
  const nodes: SceneNode[] = [];
  const seen = new Set<string>();
  for (const item of value.nodes) {
    const node = sceneNode(item);
    if (!node || seen.has(node.id)) return null;
    seen.add(node.id);
    nodes.push(node);
  }
  // Null is a scene with no background, which is not the same as a colour that failed.
  const background = value.background === null ? null : colour(value.background);
  if (value.background !== null && !background) return null;
  return { id: value.id, name: value.name, nodes, script: value.script, background };
}

export function frameNumber(value: unknown): number | null {
  return isInt(value, 0, Number.MAX_SAFE_INTEGER) ? value : null;
}

export function pictureSize(value: unknown): value is number {
  return isInt(value, 1, LIMITS.picture);
}

/**
 * What a shape says about a value: a colour string, a finite number, or a nested shape.
 * Mapped from the type it describes, so a field added to that type fails to compile
 * until its rule is written here.
 */
export type Shape<T> = T extends string ? "color" : T extends number ? "number" : { [K in keyof T]: Shape<T[K]> };

const HEX = /^#[0-9a-fA-F]{6}$/;

export function matches<T>(shape: Shape<T>, value: unknown): value is T {
  if (shape === "color") return typeof value === "string" && HEX.test(value);
  if (shape === "number") return typeof value === "number" && Number.isFinite(value);
  if (!isRecord(value)) return false;
  const fields = shape as Record<string, Shape<unknown>>;
  return Object.keys(fields).every((key) => matches(fields[key] as Shape<unknown>, value[key]));
}
