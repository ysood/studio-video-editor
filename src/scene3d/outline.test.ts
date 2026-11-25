import { describe, expect, it } from "vitest";
import { newScene, node } from "./fixtures";
import {
  ADDABLE,
  addNode,
  deleteNode,
  duplicateNode,
  iconFor,
  newNode,
  nodeById,
  renameNode,
  setColor,
  setKind,
  setVisible,
  stillSelected,
  uniqueName,
} from "./outline";

const nodes = () => newScene().nodes;

describe("uniqueName", () => {
  it("is the name itself while nobody has it", () => {
    expect(uniqueName("Sphere", nodes())).toBe("Sphere");
  });

  it("takes the first free number from 2, ignoring case and surrounding space", () => {
    const list = [node("a", "Sphere", { type: "sphere" }), node("b", "  sphere 2 ", { type: "sphere" })];
    expect(uniqueName("Sphere", list)).toBe("Sphere 3");
    expect(uniqueName("Sphere", [list[0]!])).toBe("Sphere 2");
  });
});

describe("addNode", () => {
  it("appends a node of each kind at the origin with the defaults Scene::new uses", () => {
    for (const { id: kind, label } of ADDABLE) {
      const { nodes: next, id } = addNode([], kind, `id-${kind}`);
      const added = next[0]!;
      expect(added).toMatchObject({ id, name: label, visible: true, keyframes: [] });
      expect(added.transform.position).toEqual({ x: 0, y: 0, z: 0 });
      expect(added.transform.scale).toEqual({ x: 1000, y: 1000, z: 1000 });
      expect(added.color).toEqual({ r: 204, g: 204, b: 204 });
    }
  });

  it("defaults a camera to 50 degrees and a sun to 3 units, and a light's kind to what was asked", () => {
    expect(newNode("camera", []).kind).toEqual({ type: "camera", fov: 50_000 });
    expect(newNode("sun", []).kind).toEqual({ type: "light", light: "sun", intensity: 3000 });
    expect(newNode("point", []).kind).toEqual({ type: "light", light: "point", intensity: 3000 });
  });

  it("names the second of a kind with a number, and puts the new node last, leaving the rest alone", () => {
    const list = nodes();
    const once = addNode(list, "cube", "x");
    expect(once.nodes.at(-1)!.name).toBe("Cube 2");
    expect(once.nodes.slice(0, -1)).toEqual(list);
    expect(addNode(once.nodes, "cube", "y").nodes.at(-1)!.name).toBe("Cube 3");
  });

  it("gives each new node its own id", () => {
    expect(newNode("cube", []).id).not.toBe(newNode("cube", []).id);
  });
});

describe("duplicateNode", () => {
  it("puts a copy right after the original, with its own id, a free name and the same keys", () => {
    const keyed = { ...nodes()[0]!, keyframes: [{ at: 4, transform: nodes()[0]!.transform }] };
    const list = [keyed, ...nodes().slice(1)];
    const result = duplicateNode(list, "cube", "copy")!;
    expect(result.nodes.map((n) => n.id)).toEqual(["cube", "copy", "camera", "sun"]);
    expect(result.nodes[1]).toMatchObject({ name: "Cube 2", keyframes: keyed.keyframes });
    expect(result.id).toBe("copy");
  });

  it("numbers copies of a copy from the stem, not as 'Cube 2 2'", () => {
    const first = duplicateNode(nodes(), "cube", "c2")!;
    const second = duplicateNode(first.nodes, "c2", "c3")!;
    expect(second.nodes.find((n) => n.id === "c3")!.name).toBe("Cube 3");
  });

  it("is null for a node that is gone", () => {
    expect(duplicateNode(nodes(), "gone")).toBeNull();
  });
});

describe("deleteNode", () => {
  it("removes one node and keeps the order of the others", () => {
    expect(deleteNode(nodes(), "camera")!.map((n) => n.id)).toEqual(["cube", "sun"]);
  });

  it("allows deleting the last camera, the runtime has a default", () => {
    expect(deleteNode(deleteNode(nodes(), "sun")!, "camera")!.map((n) => n.id)).toEqual(["cube"]);
  });

  it("is null for a node that is gone", () => {
    expect(deleteNode(nodes(), "gone")).toBeNull();
  });
});

describe("renameNode", () => {
  it("trims and renames", () => {
    expect(renameNode(nodes(), "cube", "  Crate ")![0]!.name).toBe("Crate");
  });

  it("is nothing for an empty name, the same name, a name another node has, or a node that is gone", () => {
    expect(renameNode(nodes(), "cube", "   ")).toBeNull();
    expect(renameNode(nodes(), "cube", "Cube")).toBeNull();
    expect(renameNode(nodes(), "cube", " camera ")).toBeNull();
    expect(renameNode(nodes(), "gone", "X")).toBeNull();
  });
});

describe("field changes", () => {
  it("sets visibility, colour and kind on one node and nothing else", () => {
    const list = nodes();
    expect(setVisible(list, "cube", false)![0]!.visible).toBe(false);
    expect(setVisible(list, "cube", false)!.slice(1)).toEqual(list.slice(1));
    expect(setColor(list, "cube", { r: 1, g: 2, b: 3 })![0]!.color).toEqual({ r: 1, g: 2, b: 3 });
    expect(setKind(list, "camera", { type: "camera", fov: 90_000 })![1]!.kind).toEqual({ type: "camera", fov: 90_000 });
  });

  it("is nothing when the value is the one it already has", () => {
    const list = nodes();
    expect(setVisible(list, "cube", true)).toBeNull();
    expect(setColor(list, "cube", { r: 204, g: 204, b: 204 })).toBeNull();
    expect(setKind(list, "camera", { type: "camera", fov: 50_000 })).toBeNull();
    expect(setVisible(list, "gone", false)).toBeNull();
  });
});

describe("iconFor and stillSelected", () => {
  it("draws a mesh, a light, a camera and an empty", () => {
    expect(iconFor({ type: "torus" })).toBe("mesh");
    expect(iconFor({ type: "light", light: "sun", intensity: 1 })).toBe("light");
    expect(iconFor({ type: "camera", fov: 50_000 })).toBe("camera");
    expect(iconFor({ type: "empty" })).toBe("empty");
  });

  it("keeps a selection while its node is there and clears it when it goes", () => {
    expect(stillSelected(nodes(), "cube")).toBe("cube");
    expect(stillSelected(nodes(), "gone")).toBeNull();
    expect(stillSelected(nodes(), null)).toBeNull();
  });

  it("reads the selected node back from the scene, null when it is gone", () => {
    expect(nodeById(nodes(), "sun")?.name).toBe("Sun");
    expect(nodeById(nodes(), "gone")).toBeNull();
    expect(nodeById(nodes(), null)).toBeNull();
  });
});
