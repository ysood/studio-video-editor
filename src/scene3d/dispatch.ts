// How the workspace's controls reach the document: each one builds its command from the
// scene as it is when the control is used, never from the scene as it was when the
// control was drawn. A field committed after an undo must replace a node in the scene as
// it is now.

import type { EditCommand } from "../bindings/EditCommand";
import type { Scene } from "../bindings/Scene";
import { useDocument } from "../store";
import type { Transform3 } from "../bindings/Transform3";
import { keyNodeAt, nodeCommand, setNodesCommand, setTransformAt, unkeyNodeAt } from "./edits";

type Nodes = Scene["nodes"];

/** The scene with this id in the document now. */
export function currentScene(sceneId: string): Scene | null {
  return useDocument.getState().snapshot?.project.scenes.find((s) => s.id === sceneId) ?? null;
}

/**
 * Sends the command `build` makes from the scene as it is now, if it makes one. Whether
 * the document took it: a refused edit has already told the person why, in the status
 * line, so there is nothing more to say here.
 */
export async function editScene(sceneId: string, build: (scene: Scene) => EditCommand | null): Promise<boolean> {
  const scene = currentScene(sceneId);
  const command = scene && build(scene);
  if (!command) return false;
  return (await useDocument.getState().edit(command)) !== null;
}

/** The same for a change to the node list, which is most of them. */
export function editNodes(sceneId: string, change: (nodes: Nodes) => Nodes | null): Promise<boolean> {
  return editScene(sceneId, (scene) => {
    const nodes = change(scene.nodes);
    return nodes ? setNodesCommand(scene, nodes) : null;
  });
}

/** A transform edited at `frame`, which is a key there when the node is animated. */
export function writeTransform(sceneId: string, nodeId: string, frame: number, transform: Transform3) {
  return editScene(sceneId, (scene) => nodeCommand(scene, nodeId, (n) => setTransformAt(n, transform, frame)));
}

/** The node keyed at `frame` with the transform it has there. */
export function addKey(sceneId: string, nodeId: string, frame: number) {
  return editScene(sceneId, (scene) => nodeCommand(scene, nodeId, (n) => keyNodeAt(n, frame)));
}

/** The node's key at `frame` taken off. */
export function removeKey(sceneId: string, nodeId: string, frame: number) {
  return editScene(sceneId, (scene) => nodeCommand(scene, nodeId, (n) => unkeyNodeAt(n, frame)));
}
