import type { Transform3 } from "../bindings/Transform3";

/** At the origin, unturned, at full size: `Transform3::IDENTITY`. */
export const IDENTITY_TRANSFORM: Transform3 = {
  position: { x: 0, y: 0, z: 0 },
  rotation: { x: 0, y: 0, z: 0 },
  scale: { x: 1000, y: 1000, z: 1000 },
};
