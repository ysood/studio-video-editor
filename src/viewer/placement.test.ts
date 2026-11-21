// The TypeScript half of one agreement.
//
// Where a clip's picture lands is decided by `studio_core::compositing`, and the window
// cannot ask it: the handles are drawn here, in the webview, from `framing.ts`. So the
// core writes its answers down as a table and this reads the same file. A change to the
// convention fails here and in `crates/studio-core/tests/placement.rs` together, which
// is the only thing that keeps a drag in the window landing where the render puts it.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { Transform } from "../bindings/Transform";
import { clipQuad, placePoint, type Size } from "./framing";

interface Case {
  name: string;
  transform: Transform;
  source: Size;
  canvas: Size;
  centreOffset: { x: number; y: number };
  quad: { x: number; y: number }[];
}

const table = JSON.parse(
  readFileSync(
    new URL("../../crates/studio-core/tests/snapshots/placement.json", import.meta.url),
    "utf8",
  ),
) as { cases: Case[] };

/** Six decimals, matching what the core rounded to when it wrote the table. */
const PLACES = 6;

describe("the compositing convention", () => {
  it("has cases to check", () => {
    expect(table.cases.length).toBeGreaterThan(0);
  });

  for (const c of table.cases) {
    it(`agrees with the core: ${c.name}`, () => {
      const corners = clipQuad(c.transform, c.source, c.canvas);
      expect(corners).toHaveLength(c.quad.length);
      corners.forEach((corner, i) => {
        const want = c.quad[i];
        if (!want) throw new Error(`the table has no corner ${i}`);
        expect(corner.x).toBeCloseTo(want.x, PLACES);
        expect(corner.y).toBeCloseTo(want.y, PLACES);
      });

      const centre = { x: c.canvas.width / 2, y: c.canvas.height / 2 };
      const moved = placePoint(c.transform, c.canvas, centre);
      expect(moved.x - centre.x).toBeCloseTo(c.centreOffset.x, PLACES);
      expect(moved.y - centre.y).toBeCloseTo(c.centreOffset.y, PLACES);
    });
  }
});
