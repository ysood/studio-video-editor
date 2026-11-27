import { describe, expect, it } from "vitest";
import { IDENTITY, newScene, theme } from "./fixtures";
import { parseFrameMessage, parseHostMessage } from "./protocol";

const load = () => ({
  type: "load",
  scene: newScene(),
  fps: { num: 24, den: 1 },
  width: 1920,
  height: 1080,
  range: { start: 0, end: 119 },
  theme,
});

describe("host to frame", () => {
  it("parses every valid message", () => {
    const valid = [
      load(),
      { type: "scene", scene: newScene("// hi") },
      { type: "scene", scene: { ...newScene(), background: { r: 61, g: 61, b: 61 } } },
      { type: "seek", frame: 12 },
      { type: "select", nodeId: "cube" },
      { type: "select", nodeId: null },
      { type: "tool", tool: "rotate" },
      { type: "view", view: "camera" },
      { type: "render", id: "r1", frame: 3, width: 640, height: 360 },
    ];
    for (const message of valid) expect(parseHostMessage(message)).toEqual(message);
  });

  it("rejects what is not a message", () => {
    for (const bad of [null, undefined, 3, "load", [], {}, { type: "nope" }, { type: 4 }]) {
      expect(parseHostMessage(bad)).toBeNull();
    }
  });

  it("rejects malformed fields", () => {
    const bad = [
      { type: "seek", frame: 1.5 },
      { type: "seek", frame: -1 },
      { type: "seek", frame: "3" },
      { type: "seek", frame: Number.NaN },
      { type: "select", nodeId: 5 },
      { type: "select" },
      { type: "tool", tool: "lasso" },
      { type: "view", view: "top" },
      { type: "render", id: "", frame: 0, width: 10, height: 10 },
      { type: "render", id: "a", frame: 0, width: 0, height: 10 },
      { type: "render", id: "a", frame: 0, width: 10, height: 1e9 },
      { type: "render", id: "a", frame: 0, width: 10.5, height: 10 },
    ];
    for (const message of bad) expect(parseHostMessage(message)).toBeNull();
  });

  it("rejects a load with a bad scene, rate, size, range or theme", () => {
    const withField = (patch: Record<string, unknown>) => ({ ...load(), ...patch });
    const bad = [
      withField({ scene: { ...newScene(), nodes: "all of them" } }),
      withField({ fps: { num: 24, den: 0 } }),
      withField({ fps: { num: 1.5, den: 1 } }),
      withField({ width: 0 }),
      withField({ height: 100_000 }),
      withField({ range: { start: 10, end: 5 } }),
      withField({ range: { start: -1, end: 5 } }),
      withField({ theme: { ...theme, background: "red" } }),
      withField({ theme: { ...theme, grid: { ...theme.grid, extent: Number.POSITIVE_INFINITY } } }),
      withField({ theme: { ...theme, orbit: undefined } }),
    ];
    for (const message of bad) expect(parseHostMessage(message)).toBeNull();
  });

  it("rejects a scene whose background is neither a colour nor null", () => {
    for (const background of [undefined, "#3d3d3d", { r: 256, g: 0, b: 0 }, { r: 1, g: 2 }]) {
      expect(parseHostMessage({ type: "scene", scene: { ...newScene(), background } })).toBeNull();
    }
  });

  it("rejects a scene that breaks the document's rules", () => {
    const first = newScene().nodes[0];
    if (!first) throw new Error("fixture has no nodes");
    const sceneWith = (nodes: unknown[], script = "") => ({ type: "scene", scene: { ...newScene(), nodes, script } });
    const bad = [
      sceneWith([first, first]),
      sceneWith([{ ...first, kind: { type: "teapot" } }]),
      sceneWith([{ ...first, kind: { type: "camera", fov: 0 } }]),
      sceneWith([{ ...first, kind: { type: "camera", fov: 180_000 } }]),
      sceneWith([{ ...first, kind: { type: "light", light: "spot", intensity: 1 } }]),
      sceneWith([{ ...first, kind: { type: "light", light: "sun", intensity: 100_001 } }]),
      sceneWith([{ ...first, transform: { ...IDENTITY, position: { x: 2 ** 31, y: 0, z: 0 } } }]),
      sceneWith([{ ...first, transform: { ...IDENTITY, scale: { x: 0, y: 1000, z: 1000 } } }]),
      sceneWith([{ ...first, color: { r: 256, g: 0, b: 0 } }]),
      sceneWith([{ ...first, visible: "yes" }]),
      sceneWith([{ ...first, keyframes: [{ at: 5, transform: IDENTITY }, { at: 5, transform: IDENTITY }] }]),
      sceneWith([{ ...first, keyframes: [{ at: -1, transform: IDENTITY }] }]),
      sceneWith(Array.from({ length: 513 }, (_, i) => ({ ...first, id: `n${i}` }))),
      sceneWith([first], "x".repeat(64 * 1024 + 1)),
    ];
    for (const message of bad) expect(parseHostMessage(message)).toBeNull();
  });
});

describe("frame to host", () => {
  const pixels = new ArrayBuffer(2 * 2 * 4);

  it("parses every valid message", () => {
    const valid = [
      { type: "ready" },
      { type: "status", error: null },
      { type: "status", error: "ReferenceError: x is not defined (line 2)" },
      { type: "picked", nodeId: null },
      { type: "picked", nodeId: "cube" },
      { type: "tool", tool: "rotate" },
      { type: "moved", nodeId: "cube", transform: IDENTITY, final: false },
      { type: "rendered", id: "r1", width: 2, height: 2, pixels },
      { type: "renderFailed", id: "r1", error: "no scene is loaded" },
    ];
    for (const message of valid) expect(parseFrameMessage(message)).toEqual(message);
  });

  it("rejects malformed, mistyped, oversized and unknown messages", () => {
    const bad = [
      null,
      "ready",
      { type: "load" },
      { type: "status" },
      { type: "status", error: 4 },
      { type: "status", error: "x".repeat(10_001) },
      { type: "picked", nodeId: 3 },
      { type: "tool", tool: "lasso" },
      { type: "tool" },
      { type: "moved", nodeId: "cube", transform: IDENTITY },
      { type: "moved", nodeId: "cube", transform: { ...IDENTITY, position: { x: 1e12, y: 0, z: 0 } }, final: true },
      { type: "moved", nodeId: "cube", transform: { ...IDENTITY, scale: { x: 0, y: 1, z: 1 } }, final: true },
      { type: "rendered", id: "r1", width: 2, height: 2, pixels: new ArrayBuffer(3) },
      { type: "rendered", id: "r1", width: 2, height: 2, pixels: new Uint8Array(16) },
      { type: "rendered", id: "r1", width: 100_000, height: 1, pixels: new ArrayBuffer(4) },
      { type: "renderFailed", id: "r1" },
    ];
    for (const message of bad) expect(parseFrameMessage(message)).toBeNull();
  });
});
