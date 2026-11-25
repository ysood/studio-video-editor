// One small factory per kind of node. Adding a `NodeKind` is adding an entry to
// `FACTORIES` (the type below makes the compiler ask for it), and nothing else in the
// runtime has to know. A factory builds the object and applies the parts of a node that
// are not its pose: colour, field of view, strength. The pose comes from
// `keyframes.transformAt`, for every kind alike.

import {
  BoxGeometry,
  BufferGeometry,
  ConeGeometry,
  CylinderGeometry,
  DirectionalLight,
  DoubleSide,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  PerspectiveCamera,
  PlaneGeometry,
  PointLight,
  SphereGeometry,
  TorusGeometry,
} from "three";
import type { NodeKind } from "../../bindings/NodeKind";
import type { SceneNode } from "../../bindings/SceneNode";
import { fromMilli, rgbToColor } from "../units";

/** The clip planes of every camera. They are what a render is, not how the editor looks. */
export const NEAR = 0.1;
export const FAR = 1000;

/** The workbench look: matte, and no textures. */
const ROUGHNESS = 0.85;
const METALNESS = 0;

/** A circle made of this many sides, and a sphere of this many by half as many. */
const SEGMENTS = 32;

type Primitive = "cube" | "sphere" | "plane" | "cylinder" | "cone" | "torus";

/** Unit sized: each fits a one unit box, so a scale of 1 is a size of 1. */
const GEOMETRY: Record<Primitive, () => BufferGeometry> = {
  cube: () => new BoxGeometry(1, 1, 1),
  sphere: () => new SphereGeometry(0.5, SEGMENTS, SEGMENTS / 2),
  plane: () => new PlaneGeometry(1, 1),
  cylinder: () => new CylinderGeometry(0.5, 0.5, 1, SEGMENTS),
  cone: () => new ConeGeometry(0.5, 1, SEGMENTS),
  // A ring 0.7 across with a tube 0.3 thick: the outside is one unit.
  torus: () => new TorusGeometry(0.35, 0.15, 16, 48),
};

/** Geometry shared by every node of a kind. The graph that holds it disposes it. */
export class Resources {
  private readonly geometries = new Map<Primitive, BufferGeometry>();

  geometry(kind: Primitive): BufferGeometry {
    let geometry = this.geometries.get(kind);
    if (!geometry) {
      geometry = GEOMETRY[kind]();
      this.geometries.set(kind, geometry);
    }
    return geometry;
  }

  dispose(): void {
    for (const geometry of this.geometries.values()) geometry.dispose();
    this.geometries.clear();
  }
}

export interface NodeFactory {
  create(node: SceneNode, resources: Resources): Object3D;
  /** Applies everything but the pose, and is cheap enough to run on every update. */
  update(object: Object3D, node: SceneNode): void;
}

function primitive(kind: Primitive): NodeFactory {
  return {
    create(_node, resources) {
      const material = new MeshStandardMaterial({
        roughness: ROUGHNESS,
        metalness: METALNESS,
        // A plane has one face, and a flat sheet that vanishes from behind is a surprise.
        side: kind === "plane" ? DoubleSide : undefined,
      });
      return new Mesh(resources.geometry(kind), material);
    },
    update(object, node) {
      if (object instanceof Mesh && object.material instanceof MeshStandardMaterial) {
        rgbToColor(node.color, object.material.color);
      }
    },
  };
}

const empty: NodeFactory = {
  create: () => new Object3D(),
  update: () => {},
};

const camera: NodeFactory = {
  create: () => new PerspectiveCamera(50, 1, NEAR, FAR),
  update(object, node) {
    if (object instanceof PerspectiveCamera && node.kind.type === "camera") {
      object.fov = fromMilli(node.kind.fov);
      object.updateProjectionMatrix();
    }
  },
};

function sun(): DirectionalLight {
  const light = new DirectionalLight();
  // A directional light shines from its position to its target. Parenting the target
  // one unit down the light's own -Z makes the light turn with the node, which is the
  // document's meaning of a sun's direction.
  light.target.position.set(0, 0, -1);
  light.add(light.target);
  return light;
}

const light: NodeFactory = {
  create: (node) => (node.kind.type === "light" && node.kind.light === "point" ? new PointLight() : sun()),
  update(object, node) {
    if ((object instanceof DirectionalLight || object instanceof PointLight) && node.kind.type === "light") {
      rgbToColor(node.color, object.color);
      object.intensity = fromMilli(node.kind.intensity);
    }
  },
};

const FACTORIES: { [K in NodeKind["type"]]: NodeFactory } = {
  cube: primitive("cube"),
  sphere: primitive("sphere"),
  plane: primitive("plane"),
  cylinder: primitive("cylinder"),
  cone: primitive("cone"),
  torus: primitive("torus"),
  empty,
  camera,
  light,
};

export function factoryFor(kind: NodeKind): NodeFactory {
  return FACTORIES[kind.type];
}

/**
 * What decides whether an object can be kept when its node changes. Most changes are
 * edits to the same object; a sun becoming a point light needs another class.
 */
export function objectKey(kind: NodeKind): string {
  return kind.type === "light" ? `light:${kind.light}` : kind.type;
}

/**
 * Frees what a node's object owns on the GPU. Its geometry is shared with other nodes
 * and goes with `Resources`, so only the material (and a light's shadow state) is its own.
 */
export function releaseNode(root: Object3D): void {
  root.traverse((object) => {
    if (object instanceof Mesh) {
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) material.dispose();
    }
    if (object instanceof DirectionalLight || object instanceof PointLight) object.dispose();
  });
}

/**
 * Frees a whole tree, including the geometry of meshes a script made. Freeing a
 * geometry that `Resources` also frees is harmless: three.js uploads it again if it is
 * ever drawn.
 */
export function disposeTree(root: Object3D): void {
  releaseNode(root);
  root.traverse((object) => {
    if (object instanceof Mesh) object.geometry.dispose();
  });
}
