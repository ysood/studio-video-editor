import type { Rgb } from "../bindings/Rgb";
import type { Transform3 } from "../bindings/Transform3";

/**
 * The colour a background starts as when it is first switched on: the dark neutral grey
 * a 3D viewport is usually drawn on, which any object reads against.
 */
export const DEFAULT_BACKGROUND: Rgb = { r: 61, g: 61, b: 61 };

/** At the origin, unturned, at full size: `Transform3::IDENTITY`. */
export const IDENTITY_TRANSFORM: Transform3 = {
  position: { x: 0, y: 0, z: 0 },
  rotation: { x: 0, y: 0, z: 0 },
  scale: { x: 1000, y: 1000, z: 1000 },
};
