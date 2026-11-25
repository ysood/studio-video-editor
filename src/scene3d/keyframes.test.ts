// The cases of `scene.rs`'s tests, with the same inputs and the same expected numbers:
// the TypeScript and the Rust must agree to the thousandth.

import { describe, expect, it } from "vitest";
import type { NodeKeyframe } from "../bindings/NodeKeyframe";
import { IDENTITY, at, node } from "./fixtures";
import { between, transformAt } from "./keyframes";

const key = (frame: number, x: number): NodeKeyframe => ({ at: frame, transform: at(x) });

function xAt(keys: NodeKeyframe[], frame: number, own = 0): number {
  return transformAt({ transform: at(own), keyframes: keys }, frame).position.x;
}

describe("transformAt", () => {
  it("a node without keys sits where its transform says", () => {
    expect(xAt([], 0, 7)).toBe(7);
    expect(xAt([], 1000, 7)).toBe(7);
  });

  it("holds before the first key and after the last", () => {
    const keys = [key(10, 100), key(20, 300)];
    expect(xAt(keys, -5)).toBe(100);
    expect(xAt(keys, 10)).toBe(100);
    expect(xAt(keys, 20)).toBe(300);
    expect(xAt(keys, 99)).toBe(300);
  });

  it("is on the key exactly on it and between two in a line", () => {
    const keys = [key(0, 0), key(10, 1000), key(20, 0)];
    expect(xAt(keys, 5)).toBe(500);
    expect(xAt(keys, 10)).toBe(1000);
    expect(xAt(keys, 15)).toBe(500);
  });

  it("rounds to the nearest thousandth, halves away from zero", () => {
    expect(xAt([key(0, 0), key(3, 1)], 1)).toBe(0);
    expect(xAt([key(0, 0), key(3, 1)], 2)).toBe(1);
    expect(xAt([key(0, 0), key(2, 1)], 1)).toBe(1);
    expect(xAt([key(0, 0), key(2, -1)], 1)).toBe(-1);
  });

  it("mixes every number of the transform", () => {
    const b = { ...IDENTITY, rotation: { x: 0, y: 0, z: 90_000 }, scale: { x: 1000, y: 3000, z: 1000 } };
    const n = node("n", "n", { type: "cube" });
    n.keyframes = [
      { at: 0, transform: IDENTITY },
      { at: 2, transform: b },
    ];
    const mid = transformAt(n, 1);
    expect(mid.rotation.z).toBe(45_000);
    expect(mid.scale.y).toBe(2000);
  });

  it("picks the right pair among many keys", () => {
    const keys = [key(0, 0), key(10, 100), key(20, 200), key(30, 900)];
    expect(xAt(keys, 25)).toBe(550);
    expect(xAt(keys, 19)).toBe(190);
  });
});

describe("between", () => {
  it("does not lose digits where a double would", () => {
    // The whole i32 range over 2^40 frames: the product is past 2^53, and one frame
    // short of the end is within half a thousandth of it.
    expect(between(-(2 ** 31), 2 ** 31 - 1, 2 ** 40 - 1, 2 ** 40)).toBe(2 ** 31 - 1);
  });

  it("goes the same way down as up", () => {
    expect(between(0, -1000, 1, 3)).toBe(-333);
    expect(between(0, 1000, 1, 3)).toBe(333);
    expect(between(0, -1000, 2, 3)).toBe(-667);
  });
});
