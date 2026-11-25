// The transform a node has at a frame. This mirrors `SceneNode::transform_at` and
// `between` in the Rust core, because the editor, a bake and an export must all put a
// node in the same place, to the thousandth. Plain data in, plain data out: no three.js.

import type { NodeKeyframe } from "../bindings/NodeKeyframe";
import type { SceneNode } from "../bindings/SceneNode";
import type { Transform3 } from "../bindings/Transform3";
import type { Vec3 } from "../bindings/Vec3";

/**
 * A value part of the way from `a` to `b`, to the nearest whole thousandth, halves
 * away from zero. The product can pass 2^53 (a few million frames at a large swing),
 * and Rust does it in i128, so this does it in BigInt rather than lose the low digits.
 */
export function between(a: number, b: number, done: number, of: number): number {
  const travelled = BigInt(b - a) * BigInt(done);
  const magnitude = travelled < 0n ? -travelled : travelled;
  const denominator = BigInt(of);
  const step = ((2n * magnitude + denominator) / (2n * denominator)) * (travelled < 0n ? -1n : 1n);
  return Number(BigInt(a) + step);
}

function mixVec3(from: Vec3, to: Vec3, done: number, of: number): Vec3 {
  return {
    x: between(from.x, to.x, done, of),
    y: between(from.y, to.y, done, of),
    z: between(from.z, to.z, done, of),
  };
}

function mix(from: Transform3, to: Transform3, done: number, of: number): Transform3 {
  return {
    position: mixVec3(from.position, to.position, done, of),
    rotation: mixVec3(from.rotation, to.rotation, done, of),
    scale: mixVec3(from.scale, to.scale, done, of),
  };
}

/** How many leading keys sit at or before `frame`: Rust's `partition_point`. */
function keysUpTo(keys: readonly NodeKeyframe[], frame: number): number {
  let low = 0;
  let high = keys.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    if ((keys[middle] as NodeKeyframe).at <= frame) low = middle + 1;
    else high = middle;
  }
  return low;
}

/**
 * Held before the first key and after the last, linear between two, and the node's own
 * transform when it has none.
 */
export function transformAt(node: Pick<SceneNode, "transform" | "keyframes">, frame: number): Transform3 {
  const keys = node.keyframes;
  const first = keys[0];
  const last = keys[keys.length - 1];
  if (first === undefined || last === undefined) return node.transform;
  if (frame <= first.at) return first.transform;
  if (frame >= last.at) return last.transform;
  const next = keysUpTo(keys, frame);
  const a = keys[next - 1] as NodeKeyframe;
  const b = keys[next] as NodeKeyframe;
  return mix(a.transform, b.transform, frame - a.at, b.at - a.at);
}
