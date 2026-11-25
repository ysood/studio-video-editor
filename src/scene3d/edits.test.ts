import { describe, expect, it } from "vitest";
import type { Transform3 } from "../bindings/Transform3";
import { sampleSnapshot } from "../preview/sampleProject";
import { clipRange, moveNodeCommand, nextSceneName, openScene, withNodeTransform } from "./edits";

const project = () => sampleSnapshot().project;
const logo = () => project().scenes[0]!;
const moved: Transform3 = {
  position: { x: 1500, y: -250, z: 0 },
  rotation: { x: 0, y: 45_000, z: 0 },
  scale: { x: 2000, y: 2000, z: 2000 },
};

describe("nextSceneName", () => {
  it("starts at 1", () => {
    expect(nextSceneName([])).toBe("3D layer 1");
  });

  it("takes the first number nobody is using, so a removed layer's number comes back", () => {
    expect(nextSceneName([{ name: "3D layer 1" }, { name: "3D layer 3" }])).toBe("3D layer 2");
    expect(nextSceneName([{ name: "3D layer 1" }, { name: "3D layer 2" }])).toBe("3D layer 3");
  });

  it("ignores case and the spaces round a name, as the core does when it refuses one", () => {
    expect(nextSceneName([{ name: "  3d LAYER 1 " }])).toBe("3D layer 2");
  });

  it("is not thrown by names that merely look alike", () => {
    expect(nextSceneName([{ name: "My 3D layer 1" }, { name: "3D layer" }])).toBe("3D layer 1");
  });
});

describe("withNodeTransform", () => {
  it("replaces the transform of one node and leaves everything else as it was", () => {
    const scene = logo();
    const cube = scene.nodes[0]!;
    const next = withNodeTransform(scene.nodes, cube.id, moved)!;
    expect(next[0]).toEqual({ ...cube, transform: moved });
    expect(next.slice(1)).toEqual(scene.nodes.slice(1));
    // The scene in the document is not touched: it is replaced by an edit, not changed.
    expect(scene.nodes[0]!.transform).not.toEqual(moved);
  });

  it("keeps a node's keyframes, which a gizmo does not write", () => {
    const scene = logo();
    const keyed = [{ ...scene.nodes[0]!, keyframes: [{ at: 12, transform: moved }] }];
    expect(withNodeTransform(keyed, keyed[0]!.id, moved)![0]!.keyframes).toEqual(keyed[0]!.keyframes);
  });

  it("answers null for a node the scene no longer has", () => {
    expect(withNodeTransform(logo().nodes, "gone", moved)).toBeNull();
  });
});

describe("moveNodeCommand", () => {
  it("is a SetSceneNodes with the whole list, for the scene's own id", () => {
    const scene = logo();
    const command = moveNodeCommand(scene, scene.nodes[2]!.id, moved);
    expect(command).toMatchObject({ type: "SetSceneNodes", sceneId: scene.id });
    expect(command?.type === "SetSceneNodes" && command.nodes).toHaveLength(scene.nodes.length);
  });

  it("is nothing for a node that is gone", () => {
    expect(moveNodeCommand(logo(), "gone", moved)).toBeNull();
  });
});

describe("openScene", () => {
  const clipOf = () => project().sequences[0]!.tracks.flatMap((t) => t.clips).find((c) => c.source.type === "scene")!;

  it("finds the clip, its sequence and the one scene it plays", () => {
    const p = project();
    const clip = p.sequences[0]!.tracks.flatMap((t) => t.clips).find((c) => c.source.type === "scene")!;
    const open = openScene(p, clip.id)!;
    expect(open.clip).toBe(clip);
    expect(open.scene).toBe(p.scenes[0]);
    expect(open.sequence).toBe(p.sequences[0]);
  });

  it("is null for no clip, a clip that is gone, a clip of a file, and a clip of a missing scene", () => {
    const p = project();
    const footage = p.sequences[0]!.tracks[0]!.clips[0]!;
    expect(openScene(p, null)).toBeNull();
    expect(openScene(p, "gone")).toBeNull();
    expect(openScene(p, footage.id)).toBeNull();
    expect(openScene({ ...p, scenes: [] }, clipOf().id)).toBeNull();
  });
});

describe("clipRange", () => {
  const base = project().sequences[0]!.tracks[0]!.clips[0]!;

  it("runs from the first source frame to the last, inclusive", () => {
    const clip = { ...base, source: { type: "scene" as const, sceneId: "s", sourceStart: 10 }, duration: 24 };
    expect(clipRange(clip)).toEqual({ start: 10, end: 33 });
  });

  it("follows the clip's speed, since a faster clip reads more of the scene", () => {
    const clip = { ...base, source: { type: "scene" as const, sceneId: "s", sourceStart: 0 }, duration: 24, speed: 2000 };
    expect(clipRange(clip)).toEqual({ start: 0, end: 47 });
  });
});
