import { describe, expect, it } from "vitest";
import { hexToRgb, rgbToHex } from "./color";

describe("hex colours", () => {
  it("round trips and pads", () => {
    expect(rgbToHex({ r: 0, g: 177, b: 64 })).toBe("#00b140");
    expect(hexToRgb("#00b140")).toEqual({ r: 0, g: 177, b: 64 });
    expect(hexToRgb(rgbToHex({ r: 1, g: 2, b: 3 }))).toEqual({ r: 1, g: 2, b: 3 });
  });

  it("refuses text that is not #rrggbb", () => {
    for (const bad of ["", "#fff", "00b140", "#00b14", "#gggggg", "#00b1400"]) expect(hexToRgb(bad)).toBeNull();
  });
});
