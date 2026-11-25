// The document counts in integers (thousandths of a unit, of a degree, of a factor)
// and three.js counts in floats. This is the one place the two meet.

import { Color, MathUtils, SRGBColorSpace } from "three";
import type { Rgb } from "../bindings/Rgb";
import type { Transform3 } from "../bindings/Transform3";
import type { Vec3 } from "../bindings/Vec3";

export const MILLI = 1000;

/** Thousandths to a float: `1500` is `1.5`. */
export function fromMilli(milli: number): number {
  return milli / MILLI;
}

/**
 * A float to whole thousandths, halves away from zero like the Rust core's rounding.
 * `Math.round` would send -0.5 up, and the `+ 0` turns a negative zero into a zero so a
 * round trip compares equal under `Object.is`.
 */
export function toMilli(value: number): number {
  return Math.sign(value) * Math.round(Math.abs(value) * MILLI) + 0;
}

/** Thousandths of a degree to radians. */
export function degreesMilliToRadians(milli: number): number {
  return MathUtils.degToRad(fromMilli(milli));
}

/** Radians to whole thousandths of a degree. */
export function radiansToDegreesMilli(radians: number): number {
  return toMilli(MathUtils.radToDeg(radians));
}

/** A colour in the document is sRGB bytes; three.js stores linear, and converts here. */
export function rgbToColor(rgb: Rgb, into: Color = new Color()): Color {
  return into.setRGB(rgb.r / 255, rgb.g / 255, rgb.b / 255, SRGBColorSpace);
}

export function colorToRgb(color: Color): Rgb {
  const { r, g, b } = color.getRGB({ r: 0, g: 0, b: 0 }, SRGBColorSpace);
  return { r: Math.round(r * 255), g: Math.round(g * 255), b: Math.round(b * 255) };
}

/** What the transform gizmo reads back off a dragged object, as the document spells it. */
export interface Posed {
  position: { x: number; y: number; z: number };
  rotation: { x: number; y: number; z: number };
  scale: { x: number; y: number; z: number };
}

/** A scale rounds to zero only for a sliver the core would reject, so it stays a thousandth. */
function scaleMilli(value: number): number {
  return toMilli(value) || Math.sign(value) || 1;
}

const vec3 = (map: (n: number) => number, v: { x: number; y: number; z: number }): Vec3 => ({
  x: map(v.x),
  y: map(v.y),
  z: map(v.z),
});

/** An object's local transform in document units. Rotation is read as XYZ Euler angles. */
export function transformOf(object: { position: Posed["position"]; rotation: Posed["rotation"]; scale: Posed["scale"] }): Transform3 {
  return {
    position: vec3(toMilli, object.position),
    rotation: vec3(radiansToDegreesMilli, object.rotation),
    scale: vec3(scaleMilli, object.scale),
  };
}
