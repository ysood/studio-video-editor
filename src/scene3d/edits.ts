// Plain functions that turn what the 3D UI did into edits, and a few questions about the
// scenes in the document. No store and no React, so each is tested on its own.

import type { Clip } from "../bindings/Clip";
import type { EditCommand } from "../bindings/EditCommand";
import type { Project } from "../bindings/Project";
import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import type { Sequence } from "../bindings/Sequence";
import type { NodeKeyframe } from "../bindings/NodeKeyframe";
import type { Track } from "../bindings/Track";
import type { Transform3 } from "../bindings/Transform3";
import { sourceEnd } from "../clip";
import { transformAt } from "./keyframes";

/** What a new 3D layer is called, as the bin shows it. */
const DEFAULT_NAME = "3D layer";

/**
 * The name for the next 3D layer: "3D layer 1", then 2, taking the first number no
 * layer is using, so a layer that was removed leaves its number to be used again
 * rather than the bin counting up for ever. Compared as the core compares names it
 * would refuse, without regard to case or the spaces round them.
 */
export function nextSceneName(scenes: readonly Pick<Scene, "name">[]): string {
  const used = new Set(scenes.map((s) => s.name.trim().toLowerCase()));
  for (let n = 1; ; n += 1) {
    const name = `${DEFAULT_NAME} ${n}`;
    if (!used.has(name.toLowerCase())) return name;
  }
}

/**
 * Where a node is after a gizmo moved it: the scene's nodes with that one's transform
 * replaced and every other node, and every other field of this one, as it was. Null when
 * the scene has no such node, which is a drag that outlived an edit to the scene.
 *
 * The node's keyframes are left alone: this moves the base transform. The workspace
 * does not use it, because a node that is animated is moved at a frame
 * (`setTransformAt`); it is the move for a node that sits still, kept for callers that
 * have no frame to name.
 */
export function withNodeTransform(
  nodes: Scene["nodes"],
  nodeId: string,
  transform: Transform3,
): Scene["nodes"] | null {
  if (!nodes.some((n) => n.id === nodeId)) return null;
  return nodes.map((n) => (n.id === nodeId ? { ...n, transform } : n));
}

/** The command that records a gizmo's move, or null when the node is gone. */
export function moveNodeCommand(scene: Scene, nodeId: string, transform: Transform3): EditCommand | null {
  const nodes = withNodeTransform(scene.nodes, nodeId, transform);
  return nodes ? { type: "SetSceneNodes", sceneId: scene.id, nodes } : null;
}

/** A 3D layer's clip with the sequence and the scene it plays, as the document has them. */
export interface OpenScene {
  sequence: Sequence;
  /** The track the clip is on, whose lock makes the workspace read only. */
  track: Track;
  clip: Clip;
  scene: Scene;
}

/**
 * The clip the 3D workspace is open on, with its scene looked up in the project: the
 * one object the bin, the timeline and every other clip of the scene share. Null when
 * the clip is gone, is not a 3D layer, or names a scene the project does not have.
 */
export function openScene(project: Project, clipId: string | null): OpenScene | null {
  if (clipId === null) return null;
  for (const sequence of project.sequences) {
    for (const track of sequence.tracks) {
      const clip = track.clips.find((c) => c.id === clipId);
      if (!clip) continue;
      if (clip.source.type !== "scene") return null;
      const { sceneId } = clip.source;
      const scene = project.scenes.find((s) => s.id === sceneId);
      return scene ? { sequence, track, clip, scene } : null;
    }
  }
  return null;
}

/**
 * The scene frames a clip covers, inclusive, which is what the frame is loaded with:
 * the first it shows to the last, and nothing outside, so a key cannot be placed past
 * the clip (ADR-0011).
 */
export function clipRange(clip: Clip): { start: number; end: number } {
  const start = clip.source.sourceStart;
  return { start, end: Math.max(start, sourceEnd(clip) - 1) };
}

/** The command that replaces a scene's whole node list, which is how every node edit is made. */
export function setNodesCommand(scene: Scene, nodes: Scene["nodes"]): EditCommand {
  return { type: "SetSceneNodes", sceneId: scene.id, nodes };
}

/**
 * The command that changes one node, built from the scene as it is now. Null when the
 * node is gone or `change` leaves it as it was (the same object back), so a field
 * committed with the value it already had is not an edit to undo.
 */
export function nodeCommand(
  scene: Scene,
  nodeId: string,
  change: (node: SceneNode) => SceneNode,
): EditCommand | null {
  const current = scene.nodes.find((n) => n.id === nodeId);
  if (!current) return null;
  const next = change(current);
  if (next === current) return null;
  return setNodesCommand(
    scene,
    scene.nodes.map((n) => (n === current ? next : n)),
  );
}

/**
 * The document's two rules about keys, kept in one place: sorted by frame with one key
 * to a frame (the core refuses anything else), and, once there are keys, the node's own
 * `transform` is its first key's, so a reader that ignores the keys still sees where the
 * animation starts.
 */
function keyed(node: SceneNode, keyframes: NodeKeyframe[]): SceneNode {
  const first = keyframes[0];
  return { ...node, keyframes, transform: first ? first.transform : node.transform };
}

function equalTransform(a: Transform3, b: Transform3): boolean {
  const parts = ["position", "rotation", "scale"] as const;
  return parts.every((p) => a[p].x === b[p].x && a[p].y === b[p].y && a[p].z === b[p].z);
}

/** Whether the node has a key exactly at `frame`. */
export function hasKeyAt(node: Pick<SceneNode, "keyframes">, frame: number): boolean {
  return node.keyframes.some((k) => k.at === frame);
}

/** `keys` with `transform` written at `frame`: replaced if there is a key there, inserted in order if not. */
function writeKey(keys: readonly NodeKeyframe[], frame: number, transform: Transform3): NodeKeyframe[] {
  const key = { at: frame, transform };
  const without = keys.filter((k) => k.at !== frame);
  const index = without.findIndex((k) => k.at > frame);
  return index === -1 ? [...without, key] : [...without.slice(0, index), key, ...without.slice(index)];
}

/**
 * The node after its transform was edited while the playhead was at `frame`. A node
 * with no keys has one transform and it is replaced. A node with keys is animated, and
 * the edit is written as the key at this frame (made if there is none): the "auto key"
 * of most 3D tools. Keys at other frames, including ones outside the clip's range, are
 * untouched.
 */
export function setTransformAt(node: SceneNode, transform: Transform3, frame: number): SceneNode {
  // Nothing moved: a field committed with the value it showed is not an edit, and on an
  // animated node must not leave a key behind.
  if (equalTransform(transformAt(node, frame), transform)) return node;
  if (node.keyframes.length === 0) return { ...node, transform };
  return keyed(node, writeKey(node.keyframes, frame, transform));
}

/**
 * The node with a key at `frame` holding the transform it has there, which is how a
 * still node becomes an animated one without moving. The same node back when there is
 * already a key at that frame, since keying again must not overwrite it.
 */
export function keyNodeAt(node: SceneNode, frame: number): SceneNode {
  if (hasKeyAt(node, frame)) return node;
  return keyed(node, writeKey(node.keyframes, frame, transformAt(node, frame)));
}

/**
 * The node without its key at `frame`. Removing the last key leaves the node still,
 * with the transform that key held: it stays where it was, rather than snapping back to
 * a transform it was not at. The same node back when there is no key there.
 */
export function unkeyNodeAt(node: SceneNode, frame: number): SceneNode {
  const removed = node.keyframes.find((k) => k.at === frame);
  if (!removed) return node;
  const rest = node.keyframes.filter((k) => k.at !== frame);
  if (rest.length === 0) return { ...node, keyframes: [], transform: removed.transform };
  return keyed(node, rest);
}

/** The command for a gizmo's move of a node at `frame`, honouring the one keyframe rule. */
export function moveNodeAtCommand(
  scene: Scene,
  nodeId: string,
  transform: Transform3,
  frame: number,
): EditCommand | null {
  return nodeCommand(scene, nodeId, (n) => setTransformAt(n, transform, frame));
}
