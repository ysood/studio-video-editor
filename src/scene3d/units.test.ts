import { Color } from "three";
import { describe, expect, it } from "vitest";
import { IDENTITY } from "./fixtures";
import { colorToRgb, degreesMilliToRadians, fromMilli, radiansToDegreesMilli, rgbToColor, toMilli, transformOf } from "./units";

describe("thousandths", () => {
  it("convert to floats and back", () => {
    expect(fromMilli(1500)).toBe(1.5);
    expect(fromMilli(-250)).toBe(-0.25);
    expect(toMilli(1.5)).toBe(1500);
  });

  it("round halves away from zero, as the core does", () => {
    expect(toMilli(0.0005)).toBe(1);
    expect(toMilli(-0.0005)).toBe(-1);
    expect(toMilli(0.0004)).toBe(0);
  });

  it("never answer a negative zero", () => {
    expect(Object.is(toMilli(-0.0001), 0)).toBe(true);
  });
});

describe("angles", () => {
  it("turn thousandths of a degree into radians and back", () => {
    expect(degreesMilliToRadians(180_000)).toBeCloseTo(Math.PI, 12);
    expect(radiansToDegreesMilli(Math.PI / 2)).toBe(90_000);
    expect(radiansToDegreesMilli(degreesMilliToRadians(-26_565))).toBe(-26_565);
  });
});

describe("colour", () => {
  it("round trips an sRGB byte colour through three's linear one", () => {
    for (const rgb of [{ r: 0, g: 0, b: 0 }, { r: 204, g: 204, b: 204 }, { r: 255, g: 128, b: 1 }]) {
      expect(colorToRgb(rgbToColor(rgb))).toEqual(rgb);
    }
  });

  it("stores linear: sRGB 128 is about 0.216", () => {
    expect(rgbToColor({ r: 128, g: 128, b: 128 }, new Color()).r).toBeCloseTo(0.2158, 3);
  });
});

describe("transformOf", () => {
  it("reads an object's pose in document units", () => {
    const pose = {
      position: { x: 1.2345, y: -2, z: 0 },
      rotation: { x: 0, y: Math.PI / 2, z: 0 },
      scale: { x: 2, y: 1, z: 0.5 },
    };
    expect(transformOf(pose)).toEqual({
      position: { x: 1235, y: -2000, z: 0 },
      rotation: { x: 0, y: 90_000, z: 0 },
      scale: { x: 2000, y: 1000, z: 500 },
    });
    expect(transformOf({ position: { x: 0, y: 0, z: 0 }, rotation: { x: 0, y: 0, z: 0 }, scale: { x: 1, y: 1, z: 1 } })).toEqual(IDENTITY);
  });

  it("keeps a sliver of a scale from becoming the zero the core rejects", () => {
    const sliver = transformOf({
      position: { x: 0, y: 0, z: 0 },
      rotation: { x: 0, y: 0, z: 0 },
      scale: { x: 0.0001, y: -0.0001, z: 1 },
    });
    expect(sliver.scale).toEqual({ x: 1, y: -1, z: 1000 });
  });
});
