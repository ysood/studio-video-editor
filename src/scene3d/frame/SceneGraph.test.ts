// three.js's scene graph needs no WebGL, so the graph is tested for real in node.

import { Color, DirectionalLight, Mesh, MeshStandardMaterial, Object3D, PerspectiveCamera, PointLight, Vector3 } from "three";
import { describe, expect, it } from "vitest";
import type { Scene } from "../../bindings/Scene";
import { IDENTITY, at, newScene, node, theme } from "../fixtures";
import { SceneGraph } from "./SceneGraph";

const FRAME = 7;

function built(doc: Scene): SceneGraph {
  const graph = new SceneGraph(theme.ambient);
  graph.update(doc);
  return graph;
}

/** Everything about a graph that a fresh build must reproduce. */
function snapshot(graph: SceneGraph, frame = FRAME): unknown {
  graph.pose(frame);
  graph.scene.updateMatrixWorld(true);
  return {
    camera: graph.camera.uuid === graph.scene.uuid ? "" : graph.camera.userData.nodeId ?? "default",
    objects: graph.scene.children.map((o: Object3D) => ({
      type: o.type,
      name: o.name,
      id: o.userData.nodeId,
      visible: o.visible,
      position: o.position.toArray(),
      rotation: [o.rotation.x, o.rotation.y, o.rotation.z],
      scale: o.scale.toArray(),
      color:
        o instanceof Mesh && o.material instanceof MeshStandardMaterial
          ? o.material.color.getHex()
          : o instanceof DirectionalLight || o instanceof PointLight
            ? [o.color.getHex(), o.intensity]
            : null,
      fov: o instanceof PerspectiveCamera ? o.fov : null,
    })),
  };
}

describe("a build from a new scene", () => {
  const graph = built(newScene());
  graph.pose(0);

  it("holds an ambient light, then the nodes in list order, named and tagged by id", () => {
    const [ambient, ...rest] = graph.scene.children;
    expect(ambient?.type).toBe("HemisphereLight");
    expect(rest.map((o) => [o.type, o.name, o.userData.nodeId])).toEqual([
      ["Mesh", "Cube", "cube"],
      ["PerspectiveCamera", "Camera", "camera"],
      ["DirectionalLight", "Sun", "sun"],
    ]);
  });

  it("puts nodes where the document says, in units", () => {
    expect(graph.object("camera")?.position.toArray()).toEqual([4, 3, 6]);
    expect(graph.object("sun")?.position.toArray()).toEqual([3, 5, 4]);
    expect((graph.object("camera") as PerspectiveCamera).fov).toBe(50);
    expect((graph.object("sun") as DirectionalLight).intensity).toBe(3);
  });

  it("turns the new camera toward the origin, as the Rust constants intend", () => {
    graph.scene.updateMatrixWorld(true);
    const camera = graph.object("camera") as PerspectiveCamera;
    const forward = camera.getWorldDirection(new Vector3());
    const want = new Vector3(-4, -3, -6).normalize();
    expect(forward.distanceTo(want)).toBeLessThan(2e-3);
  });

  it("names objects for the script, by node name", () => {
    expect(Object.keys(graph.named())).toEqual(["Cube", "Camera", "Sun"]);
    expect(graph.named().Cube).toBe(graph.object("cube"));
  });
});

describe("lights", () => {
  it("shine along the node's own -Z: the target follows the rotation", () => {
    const doc = newScene();
    const sun = doc.nodes[2];
    if (!sun) throw new Error("fixture");
    sun.transform = { ...at(1000, 2000, 3000), rotation: { x: 0, y: 90_000, z: 0 } };
    const graph = built(doc);
    graph.pose(0);
    graph.scene.updateMatrixWorld(true);
    const light = graph.object("sun") as DirectionalLight;
    const target = light.target.getWorldPosition(new Vector3());
    // -Z turned a quarter turn about Y points down -X.
    expect(target.distanceTo(new Vector3(0, 2, 3))).toBeLessThan(1e-9);
  });

  it("becomes another class when a sun becomes a point light", () => {
    const graph = built(newScene());
    const before = graph.object("sun");
    const doc = newScene();
    doc.nodes[2] = node("sun", "Sun", { type: "light", light: "point", intensity: 5000 });
    graph.update(doc);
    expect(graph.object("sun")).not.toBe(before);
    expect(graph.object("sun")).toBeInstanceOf(PointLight);
  });
});

describe("the camera rule", () => {
  it("is the first visible camera node in list order", () => {
    const doc = newScene();
    doc.nodes.push(node("second", "Second", { type: "camera", fov: 30_000 }));
    expect(built(doc).camera.userData.nodeId).toBe("camera");
    const camera = doc.nodes[1];
    if (!camera) throw new Error("fixture");
    camera.visible = false;
    expect(built(doc).camera.userData.nodeId).toBe("second");
  });

  it("is a default at the new scene's place when no camera is visible", () => {
    const doc = newScene();
    doc.nodes = doc.nodes.filter((n) => n.kind.type !== "camera");
    const graph = built(doc);
    expect(graph.camera.userData.nodeId).toBeUndefined();
    expect(graph.camera.position.toArray()).toEqual([4, 3, 6]);
    expect(graph.camera.fov).toBe(50);
  });

  it("takes the picture's aspect, whichever camera it is", () => {
    const graph = built(newScene());
    graph.aspect = 16 / 9;
    expect((graph.camera as PerspectiveCamera).aspect).toBeCloseTo(16 / 9);
    const doc = newScene();
    doc.nodes.push(node("late", "Late", { type: "camera", fov: 30_000 }));
    graph.update(doc);
    expect((graph.object("late") as PerspectiveCamera).aspect).toBeCloseTo(16 / 9);
  });
});

describe("pose", () => {
  it("sets transforms from the keyframes at the frame", () => {
    const doc = newScene();
    const cube = doc.nodes[0];
    if (!cube) throw new Error("fixture");
    cube.keyframes = [
      { at: 0, transform: at(0) },
      { at: 10, transform: at(10_000) },
    ];
    const graph = built(doc);
    graph.pose(5);
    expect(graph.object("cube")?.position.x).toBe(5);
  });

  it("leaves the held node where it is", () => {
    const graph = built(newScene());
    graph.object("cube")?.position.set(9, 9, 9);
    graph.pose(0, "cube");
    expect(graph.object("cube")?.position.toArray()).toEqual([9, 9, 9]);
    graph.pose(0);
    expect(graph.object("cube")?.position.toArray()).toEqual([0, 0, 0]);
  });
});

describe("the background", () => {
  it("is the document's colour, and nothing when the document has none", () => {
    const doc = newScene();
    const graph = built(doc);
    expect(graph.scene.background).toBeNull();
    graph.update({ ...doc, background: { r: 255, g: 0, b: 0 } });
    expect((graph.scene.background as Color).getHexString()).toBe("ff0000");
    graph.update(doc);
    expect(graph.scene.background).toBeNull();
  });
});

describe("updating", () => {
  it("keeps the objects of nodes that survive, and recolours them in place", () => {
    const graph = built(newScene());
    const cube = graph.object("cube");
    const camera = graph.object("camera");
    const doc = newScene();
    const first = doc.nodes[0];
    if (!first) throw new Error("fixture");
    first.color = { r: 255, g: 0, b: 0 };
    first.transform = at(2000);
    doc.nodes.push(node("ball", "Ball", { type: "sphere" }));
    graph.update(doc);
    expect(graph.object("cube")).toBe(cube);
    expect(graph.object("camera")).toBe(camera);
    expect(graph.object("ball")).toBeInstanceOf(Mesh);
    const material = (cube as Mesh).material as MeshStandardMaterial;
    expect(material.color.r).toBeCloseTo(1);
    expect(material.color.g).toBe(0);
  });

  it("recreates a node whose kind changed, and removes a node that went", () => {
    const graph = built(newScene());
    const cube = graph.object("cube");
    const doc = newScene();
    doc.nodes[0] = node("cube", "Cube", { type: "torus" });
    doc.nodes = doc.nodes.filter((n) => n.id !== "sun");
    graph.update(doc);
    expect(graph.object("cube")).not.toBe(cube);
    expect(graph.object("sun")).toBeUndefined();
    expect(graph.scene.children.some((o) => o.name === "Sun")).toBe(false);
  });

  it("shares one geometry among nodes of a kind", () => {
    const doc = newScene();
    doc.nodes.push(node("c2", "Cube 2", { type: "cube" }, at(3000)));
    const graph = built(doc);
    expect((graph.object("cube") as Mesh).geometry).toBe((graph.object("c2") as Mesh).geometry);
  });

  it("matches a fresh build after any sequence of updates", () => {
    const steps: Scene[] = [];
    const base = () => newScene("// script");

    const swapped = base();
    swapped.nodes.reverse();
    steps.push(swapped);

    const grown = base();
    grown.nodes.push(node("a", "A", { type: "cone" }, at(1000)), node("b", "B", { type: "plane" }, at(2000)));
    steps.push(grown);

    const rekinded = base();
    rekinded.nodes = [node("a", "A", { type: "cylinder" }, at(1000)), ...rekinded.nodes.slice(0, 2)];
    steps.push(rekinded);

    const hidden = base();
    const camera = hidden.nodes[1];
    if (!camera) throw new Error("fixture");
    camera.visible = false;
    camera.kind = { type: "camera", fov: 80_000 };
    hidden.nodes.push(node("c", "C", { type: "camera", fov: 20_000 }, IDENTITY));
    steps.push(hidden);

    const emptied = base();
    emptied.nodes = [];
    steps.push(emptied, base());

    const graph = built(base());
    for (const doc of steps) {
      graph.update(doc);
      expect(snapshot(graph)).toEqual(snapshot(built(doc)));
    }
  });
});

describe("dispose", () => {
  it("frees the shared geometry and empties the scene", () => {
    const graph = built(newScene());
    const geometry = (graph.object("cube") as Mesh).geometry;
    let freed = 0;
    geometry.addEventListener("dispose", () => freed++);
    graph.dispose();
    expect(freed).toBeGreaterThan(0);
    expect(graph.scene.children).toHaveLength(0);
  });
});
