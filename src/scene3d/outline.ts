// What the outliner and the Add menu do to a scene's node list, as plain functions from
// one list to the next. They return a new list and never touch the one they are given,
// and null where there is nothing to do, so the caller sends an edit only for a change.

import type { Rgb } from "../bindings/Rgb";
import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import type { IconName } from "../ui";
import { IDENTITY_TRANSFORM } from "./defaults";

type Nodes = Scene["nodes"];

/** What the Add menu offers, in the order it lists them. */
export type Addable = "cube" | "sphere" | "plane" | "cylinder" | "cone" | "torus" | "empty" | "camera" | "sun" | "point";

export const ADDABLE: { id: Addable; label: string }[] = [
  { id: "cube", label: "Cube" },
  { id: "sphere", label: "Sphere" },
  { id: "plane", label: "Plane" },
  { id: "cylinder", label: "Cylinder" },
  { id: "cone", label: "Cone" },
  { id: "torus", label: "Torus" },
  { id: "empty", label: "Empty" },
  { id: "camera", label: "Camera" },
  { id: "sun", label: "Sun light" },
  { id: "point", label: "Point light" },
];

/** The neutral grey `SceneNode::new` gives a primitive. */
export const DEFAULT_COLOR: Rgb = { r: 204, g: 204, b: 204 };
/** As `Scene::new`: the camera's field of view and the sun's strength, in thousandths. */
export const DEFAULT_FOV = 50_000;
export const DEFAULT_INTENSITY = 3_000;

/** The kind of a node, in what the document has. */
function kindOf(add: Addable): SceneNode["kind"] {
  switch (add) {
    case "camera":
      return { type: "camera", fov: DEFAULT_FOV };
    case "sun":
      return { type: "light", light: "sun", intensity: DEFAULT_INTENSITY };
    case "point":
      return { type: "light", light: "point", intensity: DEFAULT_INTENSITY };
    default:
      return { type: add };
  }
}

/** The name a new node starts with, which is what the menu calls it. */
function baseName(add: Addable): string {
  return ADDABLE.find((a) => a.id === add)?.label ?? add;
}

const key = (name: string) => name.trim().toLowerCase();

/**
 * `base` if no node has it, otherwise "base 2", "base 3" and so on: the first number
 * nobody is using. Names are what a script reaches nodes by (`ctx.nodes`), so they must
 * not collide, and are compared without regard to case or the spaces round them.
 */
export function uniqueName(base: string, nodes: readonly Pick<SceneNode, "name">[]): string {
  const used = new Set(nodes.map((n) => key(n.name)));
  if (!used.has(key(base))) return base;
  for (let n = 2; ; n += 1) {
    const name = `${base} ${n}`;
    if (!used.has(key(name))) return name;
  }
}

/** The new id a node is given. A node left without one is given one by the core, but the
 *  workspace has to know it to select the node, so it is made here. */
export const freshId = () => crypto.randomUUID();

/** A new node of that kind at the origin, named so it does not collide. */
export function newNode(add: Addable, nodes: readonly SceneNode[], id: string = freshId()): SceneNode {
  return {
    id,
    name: uniqueName(baseName(add), nodes),
    kind: kindOf(add),
    visible: true,
    transform: IDENTITY_TRANSFORM,
    color: DEFAULT_COLOR,
    keyframes: [],
  };
}

/** The list with a new node at the end, and its id, which the caller selects. */
export function addNode(nodes: Nodes, add: Addable, id: string = freshId()): { nodes: Nodes; id: string } {
  const node = newNode(add, nodes, id);
  return { nodes: [...nodes, node], id };
}

/** A name without the " 2" a previous copy gave it, so copies of "Cube 2" are "Cube 3". */
function stem(name: string): string {
  return name.replace(/\s+\d+$/, "");
}

/**
 * The list with a copy of a node (keys and all) right after it, and the copy's id. Null
 * when the node is gone.
 */
export function duplicateNode(nodes: Nodes, nodeId: string, id: string = freshId()): { nodes: Nodes; id: string } | null {
  const index = nodes.findIndex((n) => n.id === nodeId);
  const original = nodes[index];
  if (!original) return null;
  const copy: SceneNode = { ...original, id, name: uniqueName(stem(original.name), nodes) };
  return { nodes: [...nodes.slice(0, index + 1), copy, ...nodes.slice(index + 1)], id };
}

/** The list without a node, or null when it is not there. */
export function deleteNode(nodes: Nodes, nodeId: string): Nodes | null {
  return nodes.some((n) => n.id === nodeId) ? nodes.filter((n) => n.id !== nodeId) : null;
}

/** The list with one node replaced by `change` of it, null when it is gone or unchanged. */
function changeNode(nodes: Nodes, nodeId: string, change: (node: SceneNode) => SceneNode): Nodes | null {
  const current = nodes.find((n) => n.id === nodeId);
  if (!current) return null;
  const next = change(current);
  return next === current ? null : nodes.map((n) => (n === current ? next : n));
}

/**
 * The list with a node renamed. The name is trimmed, and an empty one, one that is the
 * name already, or one another node has (which would make `ctx.nodes` ambiguous) is
 * nothing to do.
 */
export function renameNode(nodes: Nodes, nodeId: string, name: string): Nodes | null {
  const trimmed = name.trim();
  if (trimmed === "") return null;
  if (nodes.some((n) => n.id !== nodeId && key(n.name) === key(trimmed))) return null;
  return changeNode(nodes, nodeId, (n) => (n.name === trimmed ? n : { ...n, name: trimmed }));
}

export function setVisible(nodes: Nodes, nodeId: string, visible: boolean): Nodes | null {
  return changeNode(nodes, nodeId, (n) => (n.visible === visible ? n : { ...n, visible }));
}

export function setColor(nodes: Nodes, nodeId: string, color: Rgb): Nodes | null {
  return changeNode(nodes, nodeId, (n) =>
    n.color.r === color.r && n.color.g === color.g && n.color.b === color.b ? n : { ...n, color },
  );
}

/** The list with a node's kind replaced (its field of view, its light's strength). */
export function setKind(nodes: Nodes, nodeId: string, kind: SceneNode["kind"]): Nodes | null {
  return changeNode(nodes, nodeId, (n) => (JSON.stringify(n.kind) === JSON.stringify(kind) ? n : { ...n, kind }));
}

/** Which outliner icon draws a node: the four ways a node can be a thing. */
export function iconFor(kind: SceneNode["kind"]): IconName {
  switch (kind.type) {
    case "empty":
      return "empty";
    case "camera":
      return "camera";
    case "light":
      return "light";
    default:
      return "mesh";
  }
}

/** The selection after an edit: kept while the node is still there, gone with it. */
export function stillSelected(nodes: Nodes, nodeId: string | null): string | null {
  return nodeId !== null && nodes.some((n) => n.id === nodeId) ? nodeId : null;
}

/** The node with this id, or null: how the selection is read back, so a node that is gone is no selection. */
export function nodeById(nodes: Nodes, nodeId: string | null): SceneNode | null {
  return nodeId === null ? null : (nodes.find((n) => n.id === nodeId) ?? null);
}
