// The document's nodes as three.js objects, kept in step with the document by diffing.
// An update keeps the object of every node that survives (its id and its kind of object
// are the same), so a drag or a colour change never rebuilds the world; after any
// sequence of updates the graph holds what a fresh build of the last document would.

import { HemisphereLight, Object3D, PerspectiveCamera, Scene as ThreeScene } from "three";
import type { Scene } from "../../bindings/Scene";
import type { SceneNode } from "../../bindings/SceneNode";
import { transformAt } from "../keyframes";
import type { FrameTheme } from "../protocol";
import { degreesMilliToRadians, fromMilli, rgbToColor } from "../units";
import { NEAR, FAR, Resources, disposeTree, factoryFor, objectKey, releaseNode } from "./nodes";

/**
 * Where a scene with no camera node is looked at from, and with what lens: the same
 * place and field of view `Scene::new` gives a new scene's camera, so an emptied scene
 * still has a picture to show.
 */
const FALLBACK = { x: 4, y: 3, z: 6, fov: 50 };

interface Entry {
  node: SceneNode;
  object: Object3D;
  key: string;
}

export class SceneGraph {
  readonly scene = new ThreeScene();
  private readonly resources = new Resources();
  private readonly entries = new Map<string, Entry>();
  private readonly fallback = new PerspectiveCamera(FALLBACK.fov, 1, NEAR, FAR);
  private order: string[] = [];
  private ratio = 1;

  /**
   * The ambient light is a dim hemisphere in the theme's colours, so the sides the sun
   * does not reach are readable. It is part of the scene and therefore of every bake.
   */
  constructor(ambient: FrameTheme["ambient"]) {
    this.scene.add(
      new HemisphereLight(ambient.sky, ambient.ground, ambient.intensity),
    );
    this.fallback.position.set(FALLBACK.x, FALLBACK.y, FALLBACK.z);
    this.fallback.lookAt(0, 0, 0);
  }

  /** Brings the graph to `doc`: adds, re-kinds, updates and removes, in the list's order. */
  update(doc: Scene): void {
    const wanted = new Set(doc.nodes.map((node) => node.id));
    for (const [id, entry] of this.entries) {
      if (!wanted.has(id)) this.remove(id, entry);
    }
    for (const node of doc.nodes) this.place(node);
    // three.js clears to a scene's background at full alpha, so one colour here is the
    // viewport's backdrop and an opaque bake both. With none, each renderer's own clear
    // stands: the theme's in the viewport, nothing at all in a bake.
    this.scene.background = doc.background ? rgbToColor(doc.background) : null;
    this.arrange(doc.nodes.map((node) => node.id));
  }

  /** Sets every node's transform for `frame`, except the one a gizmo is holding. */
  pose(frame: number, held: string | null = null): void {
    for (const [id, entry] of this.entries) {
      if (id !== held) applyTransform(entry, frame);
    }
  }

  /** The node ids, in the document's order. */
  get ids(): readonly string[] {
    return this.order;
  }

  object(id: string): Object3D | undefined {
    return this.entries.get(id)?.object;
  }

  node(id: string): SceneNode | undefined {
    return this.entries.get(id)?.node;
  }

  /** What `ctx.nodes` is: objects by node name, the first of two equal names winning. */
  named(): Record<string, Object3D> {
    const byName: Record<string, Object3D> = {};
    for (const id of this.order) {
      const entry = this.entries.get(id);
      if (entry && !(entry.node.name in byName)) byName[entry.node.name] = entry.object;
    }
    return byName;
  }

  /** The first visible camera node in list order, or a default one when there is none. */
  get camera(): PerspectiveCamera {
    for (const id of this.order) {
      const entry = this.entries.get(id);
      if (entry?.node.kind.type === "camera" && entry.node.visible && entry.object instanceof PerspectiveCamera) {
        return entry.object;
      }
    }
    return this.fallback;
  }

  get aspect(): number {
    return this.ratio;
  }

  /** Width over height of the picture, applied to every camera the graph holds. */
  set aspect(value: number) {
    this.ratio = value;
    this.fallback.aspect = value;
    this.fallback.updateProjectionMatrix();
    for (const entry of this.entries.values()) this.fit(entry.object);
  }

  dispose(): void {
    disposeTree(this.scene);
    this.resources.dispose();
    this.scene.clear();
    this.entries.clear();
    this.order = [];
  }

  private place(node: SceneNode): void {
    const key = objectKey(node.kind);
    const existing = this.entries.get(node.id);
    if (existing && existing.key === key) {
      existing.node = node;
      existing.object.name = node.name;
      existing.object.visible = node.visible;
      factoryFor(node.kind).update(existing.object, node);
      this.fit(existing.object);
      return;
    }
    if (existing) this.remove(node.id, existing);
    const factory = factoryFor(node.kind);
    const object = factory.create(node, this.resources);
    object.name = node.name;
    object.visible = node.visible;
    object.userData.nodeId = node.id;
    factory.update(object, node);
    this.fit(object);
    this.entries.set(node.id, { node, object, key });
    this.scene.add(object);
  }

  private remove(id: string, entry: Entry): void {
    entry.object.removeFromParent();
    releaseNode(entry.object);
    this.entries.delete(id);
  }

  /** Puts the node objects in the list's order, which a fresh build would have. */
  private arrange(order: string[]): void {
    const same = order.length === this.order.length && order.every((id, i) => id === this.order[i]);
    this.order = order;
    if (same) return;
    for (const id of order) {
      const object = this.entries.get(id)?.object;
      if (object) this.scene.add(object);
    }
  }

  private fit(object: Object3D): void {
    if (object instanceof PerspectiveCamera) {
      object.aspect = this.ratio;
      object.updateProjectionMatrix();
    }
  }
}

function applyTransform(entry: Entry, frame: number): void {
  const t = transformAt(entry.node, frame);
  entry.object.position.set(fromMilli(t.position.x), fromMilli(t.position.y), fromMilli(t.position.z));
  entry.object.rotation.set(
    degreesMilliToRadians(t.rotation.x),
    degreesMilliToRadians(t.rotation.y),
    degreesMilliToRadians(t.rotation.z),
    "XYZ",
  );
  entry.object.scale.set(fromMilli(t.scale.x), fromMilli(t.scale.y), fromMilli(t.scale.z));
}
