// Documents for tests: `newScene` is `Scene::new` in TypeScript, and the other helpers
// build the small variations a test needs.

import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import type { Transform3 } from "../bindings/Transform3";
import { defaultTheme } from "../theme";
import type { FrameTheme } from "./protocol";

export const IDENTITY: Transform3 = {
  position: { x: 0, y: 0, z: 0 },
  rotation: { x: 0, y: 0, z: 0 },
  scale: { x: 1000, y: 1000, z: 1000 },
};

export function at(x: number, y = 0, z = 0): Transform3 {
  return { ...IDENTITY, position: { x, y, z } };
}

export function node(id: string, name: string, kind: SceneNode["kind"], transform: Transform3 = IDENTITY): SceneNode {
  return { id, name, kind, visible: true, transform, color: { r: 204, g: 204, b: 204 }, keyframes: [] };
}

export function newScene(script = ""): Scene {
  return {
    id: "scene-1",
    name: "Scene 1",
    nodes: [
      node("cube", "Cube", { type: "cube" }),
      node("camera", "Camera", { type: "camera", fov: 50_000 }, {
        position: { x: 4000, y: 3000, z: 6000 },
        rotation: { x: -26_565, y: 30_807, z: 14_363 },
        scale: IDENTITY.scale,
      }),
      node("sun", "Sun", { type: "light", light: "sun", intensity: 3000 }, at(3000, 5000, 4000)),
    ],
    script,
    background: null,
  };
}

/** The app theme's own values, as the host would send them. */
export const theme: FrameTheme = { ...defaultTheme.scene3d, selection: defaultTheme.color.selection };
