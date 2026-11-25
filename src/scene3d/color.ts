// A node's colour as the system colour well spells it, `#rrggbb`, and as the document
// does, bytes.

import type { Rgb } from "../bindings/Rgb";

export const rgbToHex = (c: Rgb): string => `#${[c.r, c.g, c.b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;

/** The colour a well reports. Anything that is not `#rrggbb` is null rather than a guess. */
export function hexToRgb(text: string): Rgb | null {
  if (!/^#[0-9a-fA-F]{6}$/.test(text)) return null;
  return {
    r: Number.parseInt(text.slice(1, 3), 16),
    g: Number.parseInt(text.slice(3, 5), 16),
    b: Number.parseInt(text.slice(5, 7), 16),
  };
}
