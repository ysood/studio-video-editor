// Plain functions that turn what the 3D UI did into edits, and a few questions about the
// scenes in the document. No store and no React, so each is tested on its own.

import type { Clip } from "../bindings/Clip";
import type { EditCommand } from "../bindings/EditCommand";
import type { Project } from "../bindings/Project";
import type { Scene } from "../bindings/Scene";
import type { Sequence } from "../bindings/Sequence";
import type { Transform3 } from "../bindings/Transform3";
import { sourceEnd } from "../clip";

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
 * The node's keyframes are left alone. A node that is animated is moved at the base
 * transform and not at a frame: keyframing from the viewport is the time strip's job
 * (L7), and quietly writing a key here would change the animation behind the person's
 * back.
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
      return scene ? { sequence, clip, scene } : null;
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
