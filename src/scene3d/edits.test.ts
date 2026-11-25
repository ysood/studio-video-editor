import { describe, expect, it } from "vitest";
import type { SceneNode } from "../bindings/SceneNode";
import type { Transform3 } from "../bindings/Transform3";
import { sampleSnapshot } from "../preview/sampleProject";
import {
  clipRange,
  keyNodeAt,
  moveNodeAtCommand,
  moveNodeCommand,
  nextSceneName,
  nodeCommand,
  openScene,
  setTransformAt,
  unkeyNodeAt,
  withNodeTransform,
} from "./edits";
import { at, newScene, node } from "./fixtures";
import { transformAt } from "./keyframes";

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

describe("keyframe operations", () => {
  const still = () => node("n", "N", { type: "cube" }, at(100));
  const withKeys = (...frames: [number, number][]) =>
    ({ ...still(), transform: at(frames[0]![1]), keyframes: frames.map(([f, x]) => ({ at: f, transform: at(x) })) });
  const xs = (n: SceneNode) => n.keyframes.map((k) => [k.at, k.transform.position.x]);

  describe("setTransformAt", () => {
    it("replaces the one transform of a node with no keys, whatever the frame", () => {
      const next = setTransformAt(still(), at(500), 40);
      expect(next.transform).toEqual(at(500));
      expect(next.keyframes).toEqual([]);
    });

    it("writes the key at the frame for a node that has keys, creating it in order", () => {
      const next = setTransformAt(withKeys([10, 0], [30, 300]), at(999), 20);
      expect(xs(next)).toEqual([[10, 0], [20, 999], [30, 300]]);
    });

    it("replaces the key that is already at the frame", () => {
      const next = setTransformAt(withKeys([10, 0], [30, 300]), at(7), 30);
      expect(xs(next)).toEqual([[10, 0], [30, 7]]);
    });

    it("keeps the node's own transform equal to the first key's", () => {
      const before = setTransformAt(withKeys([10, 50], [30, 300]), at(1), 5);
      expect(before.transform).toEqual(at(1));
      expect(before.keyframes[0]!.at).toBe(5);
      const after = setTransformAt(withKeys([10, 50], [30, 300]), at(1), 40);
      expect(after.transform).toEqual(at(50));
    });

    it("leaves keys outside the clip's range alone", () => {
      const next = setTransformAt(withKeys([2, 0], [500, 300]), at(9), 20);
      expect(xs(next)).toEqual([[2, 0], [20, 9], [500, 300]]);
    });

    it("is the same node back when nothing changed, and leaves no key behind", () => {
      const animated = withKeys([10, 0], [30, 300]);
      expect(setTransformAt(animated, at(150), 20)).toBe(animated);
      const sitting = still();
      expect(setTransformAt(sitting, at(100), 3)).toBe(sitting);
    });
  });

  describe("keyNodeAt", () => {
    it("keys a still node with the transform it has, so it stays where it is", () => {
      const next = keyNodeAt(still(), 12);
      expect(next.keyframes).toEqual([{ at: 12, transform: at(100) }]);
      expect(next.transform).toEqual(at(100));
    });

    it("keys an animated node with the transform it is at between two keys, as the core would evaluate it", () => {
      const animated = withKeys([0, 0], [10, 1000]);
      const next = keyNodeAt(animated, 4);
      expect(next.keyframes.find((k) => k.at === 4)!.transform).toEqual(transformAt(animated, 4));
      expect(xs(next)).toEqual([[0, 0], [4, 400], [10, 1000]]);
    });

    it("keys before the first key and moves the node's transform to it", () => {
      const next = keyNodeAt(withKeys([10, 50], [20, 80]), 3);
      expect(next.transform).toEqual(at(50));
      expect(next.keyframes[0]!.at).toBe(3);
    });

    it("does not overwrite a key that is already there", () => {
      const animated = withKeys([10, 0], [20, 300]);
      expect(keyNodeAt(animated, 20)).toBe(animated);
    });
  });

  describe("unkeyNodeAt", () => {
    it("removes the key at the frame and keeps the others", () => {
      const next = unkeyNodeAt(withKeys([10, 0], [20, 5], [30, 300]), 20);
      expect(xs(next)).toEqual([[10, 0], [30, 300]]);
    });

    it("keeps the first key as the node's transform when the first is removed", () => {
      const next = unkeyNodeAt(withKeys([10, 0], [20, 5]), 10);
      expect(next.transform).toEqual(at(5));
    });

    it("leaves the node still, with the transform the last key held", () => {
      const next = unkeyNodeAt(withKeys([10, 777]), 10);
      expect(next.keyframes).toEqual([]);
      expect(next.transform).toEqual(at(777));
    });

    it("is the same node back where there is no key", () => {
      const animated = withKeys([10, 0]);
      expect(unkeyNodeAt(animated, 11)).toBe(animated);
      const sitting = still();
      expect(unkeyNodeAt(sitting, 0)).toBe(sitting);
    });
  });

  it("agrees with transformAt: a node keyed and then read gives the transform that was written", () => {
    const next = setTransformAt(keyNodeAt(still(), 0), at(900), 24);
    expect(transformAt(next, 24)).toEqual(at(900));
    expect(transformAt(next, 0)).toEqual(at(100));
    expect(transformAt(next, 12).position.x).toBe(500);
  });
});

describe("nodeCommand and moveNodeAtCommand", () => {
  it("makes a SetSceneNodes for one changed node, and nothing when unchanged or gone", () => {
    const scene = newScene();
    const cmd = nodeCommand(scene, "cube", (n) => ({ ...n, visible: false }));
    expect(cmd).toMatchObject({ type: "SetSceneNodes", sceneId: scene.id });
    expect(cmd?.type === "SetSceneNodes" && cmd.nodes[0]!.visible).toBe(false);
    expect(nodeCommand(scene, "cube", (n) => n)).toBeNull();
    expect(nodeCommand(scene, "gone", (n) => ({ ...n, visible: false }))).toBeNull();
  });

  it("writes a gizmo move at the frame for an animated node", () => {
    const scene = newScene();
    const animated = { ...scene, nodes: [keyNodeAt(scene.nodes[0]!, 0), ...scene.nodes.slice(1)] };
    const cmd = moveNodeAtCommand(animated, "cube", at(5000), 24);
    const nodes = cmd?.type === "SetSceneNodes" ? cmd.nodes : [];
    expect(nodes[0]!.keyframes.map((k) => k.at)).toEqual([0, 24]);
  });
});
