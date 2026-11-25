import { describe, expect, it } from "vitest";
import type { Transform3 } from "../bindings/Transform3";
import { dragged } from "./drag";

const t = (p: [number, number, number], r: [number, number, number], s: [number, number, number]): Transform3 => ({
  position: { x: p[0], y: p[1], z: p[2] },
  rotation: { x: r[0], y: r[1], z: r[2] },
  scale: { x: s[0], y: s[1], z: s[2] },
});

const pose = t([1000, 0, 0], [0, 10_000, 0], [1000, 1000, 1000]);

describe("dragged", () => {
  it("keeps the document's rotation when the script turned the object and the user translated", () => {
    // The script has added 8594 to the rotation; the drag moved x by 2000.
    const start = t([1000, 0, 0], [0, 18_594, 0], [1000, 1000, 1000]);
    const now = t([3000, 0, 0], [0, 18_594, 0], [1000, 1000, 1000]);
    const out = dragged("translate", pose, start, now);
    expect(out.rotation).toEqual(pose.rotation);
    expect(out.scale).toEqual(pose.scale);
    expect(out.position).toEqual({ x: 3000, y: 0, z: 0 });
  });

  it("saves only the drag's delta when the script offsets the dragged component", () => {
    const start = t([1000, 700, 0], [0, 10_000, 0], [1000, 1000, 1000]);
    const now = t([1500, 700, 0], [0, 10_000, 0], [1000, 1000, 1000]);
    expect(dragged("translate", pose, start, now).position).toEqual({ x: 1500, y: 0, z: 0 });
  });

  it("equals the object's transform when no script moved it", () => {
    const now = t([4000, 500, -200], [5000, 10_000, 0], [2000, 1000, 1000]);
    expect(dragged("translate", pose, pose, { ...now, position: now.position })).toEqual({
      ...pose,
      position: now.position,
    });
    expect(dragged("rotate", pose, pose, now).rotation).toEqual(now.rotation);
    expect(dragged("scale", pose, pose, now).scale).toEqual(now.scale);
  });

  it("scales by a ratio and leaves the script's own scale out", () => {
    const start = t([1000, 0, 0], [0, 10_000, 0], [2000, 1000, 1000]);
    const now = t([1000, 0, 0], [0, 10_000, 0], [4000, 1000, 1000]);
    expect(dragged("scale", pose, start, now).scale).toEqual({ x: 2000, y: 1000, z: 1000 });
  });

  it("does not divide by a zero start scale", () => {
    const start = t([1000, 0, 0], [0, 10_000, 0], [0, 1000, 1000]);
    const now = t([1000, 0, 0], [0, 10_000, 0], [500, 1000, 1000]);
    expect(dragged("scale", pose, start, now).scale.x).toBe(500);
  });

  it("reports the document's pose when a drag is cancelled", () => {
    const start = t([1000, 700, 0], [0, 18_594, 0], [3000, 1000, 1000]);
    for (const tool of ["translate", "rotate", "scale"] as const) {
      expect(dragged(tool, pose, start, start)).toEqual(pose);
    }
  });
});
