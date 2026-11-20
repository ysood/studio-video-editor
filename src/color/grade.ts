import type { ColorOperation } from "../bindings/ColorOperation";
import type { Tone } from "../bindings/Tone";

export const neutral = { brightness: 0, contrast: 1000, saturation: 1000, gamma: 1000 };
export const flat: Tone = { shadows: 0, midtones: 0, highlights: 0 };
export const bands = ["shadows", "midtones", "highlights"] as const;
export const channels = ["master", "red", "green", "blue"] as const;
export type Curves = Extract<ColorOperation, { type: "curves" }>;
export const newCurves = (): Curves => ({ type: "curves", master: flat, red: flat, green: flat, blue: flat });
export const operationNames = {
  balance: "Color wheels",
  correction: "Primaries",
  curves: "RGB curves",
  lut: "Lookup table",
};

// FFmpeg's five equally spaced knots and natural cubic interpolation. Derivatives
// solve the three interior equations with zero second derivatives at the ends.
export function curvePath(tone: Tone): string {
  const y = [100, ...bands.map((band, i) => 75 - i * 25 - tone[band] / 50), 0];
  const differences = [1, 2, 3].map((i) => 6 * (y[i - 1]! - 2 * y[i]! + y[i + 1]!));
  const middle = (4 * differences[1]! - differences[0]! - differences[2]!) / 14;
  const second = [0, (differences[0]! - middle) / 4, middle, (differences[2]! - middle) / 4, 0];
  let path = "M0 100";
  for (let i = 0; i < 4; i++) {
    const dy = y[i + 1]! - y[i]!;
    const start = dy - (2 * second[i]! + second[i + 1]!) / 6;
    const end = dy + (second[i]! + 2 * second[i + 1]!) / 6;
    path += ` C${25 * (i + 1 / 3)} ${y[i]! + start / 3} ${25 * (i + 2 / 3)} ${y[i + 1]! - end / 3} ${25 * (i + 1)} ${y[i + 1]!}`;
  }
  return path;
}
