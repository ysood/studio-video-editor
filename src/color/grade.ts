import type { ColorOperation } from "../bindings/ColorOperation";
import type { Tone } from "../bindings/Tone";

export const neutral = {
  brightness: 0,
  contrast: 1000,
  saturation: 1000,
  gamma: 1000,
};
export const flat: Tone = { shadows: 0, midtones: 0, highlights: 0 };
export const bands = ["shadows", "midtones", "highlights"] as const;
export const channels = ["master", "red", "green", "blue"] as const;
export type Curves = Extract<ColorOperation, { type: "curves" }>;
export const newCurves = (): Curves => ({
  type: "curves",
  master: flat,
  red: flat,
  green: flat,
  blue: flat,
});
export const operationNames = {
  serial: "Serial",
  conversion: "Conversion",
  balance: "Color wheels",
  correction: "Primaries",
  curves: "RGB curves",
  lut: "Lookup table",
};

// FFmpeg's five equally spaced knots and natural cubic interpolation. Derivatives
// solve the three interior equations with zero second derivatives at the ends.
export function curvePath(tone: Tone): string {
  const y = [100, ...bands.map((band, i) => 75 - i * 25 - tone[band] / 50), 0];
  const differences = [1, 2, 3].map(
    (i) => 6 * (y[i - 1]! - 2 * y[i]! + y[i + 1]!),
  );
  const middle = (4 * differences[1]! - differences[0]! - differences[2]!) / 14;
  const second = [
    0,
    (differences[0]! - middle) / 4,
    middle,
    (differences[2]! - middle) / 4,
    0,
  ];
  let path = "M0 100";
  for (let i = 0; i < 4; i++) {
    const dy = y[i + 1]! - y[i]!;
    const start = dy - (2 * second[i]! + second[i + 1]!) / 6;
    const end = dy + (second[i]! + 2 * second[i + 1]!) / 6;
    path += ` C${25 * (i + 1 / 3)} ${y[i]! + start / 3} ${25 * (i + 2 / 3)} ${y[i + 1]! - end / 3} ${25 * (i + 1)} ${y[i + 1]!}`;
  }
  return path;
}

export const cameraProfiles = [
  { value: "finishedRec709", label: "Finished Rec. 709" },
  { value: "srgbGraphic", label: "sRGB graphic" },
  { value: "sonySLog3SGamut3Cine", label: "Sony S-Log3 / S-Gamut3.Cine" },
  { value: "sonySLog3SGamut3", label: "Sony S-Log3 / S-Gamut3" },
  { value: "arriLogC4", label: "ARRI LogC4 / Wide Gamut 4" },
];
export const lutSpaces = [
  { value: "acesCct", label: "ACES AP1 / ACEScct" },
  { value: "daVinciIntermediate", label: "DaVinci Wide Gamut / Intermediate" },
  { value: "daVinciLinear", label: "DaVinci Wide Gamut / Linear" },
  { value: "acesCg", label: "ACES AP1 / Linear" },
  ...cameraProfiles,
];

export type Serial = Extract<ColorOperation, { type: "serial" }>;
export const identityCurve = () => [
  { x: 0, y: 0 },
  { x: 1000, y: 1000 },
];
export function newSerial(): Serial {
  const wheel = () => ({ hue: 0, strength: 0 });
  return {
    type: "serial",
    exposure: 0,
    warmth: 0,
    tint: 0,
    pivot: 414,
    grade: { ...neutral },
    wheels: [wheel(), wheel(), wheel(), wheel()],
    curves: [
      identityCurve(),
      identityCurve(),
      identityCurve(),
      identityCurve(),
    ],
  };
}

// Cubic Hermite tangents match the renderer so a channel reversal cannot overshoot a knot.
export function customCurvePath(points: Serial["curves"][number]): string {
  const h = points.slice(1).map((p, i) => p.x - points[i]!.x);
  const d = h.map((width, i) => (points[i + 1]!.y - points[i]!.y) / width);
  const m = points.map((_, i) => {
    if (i === 0) return d[0]!;
    if (i === points.length - 1) return d[i - 1]!;
    if (d[i - 1]! * d[i]! <= 0) return 0;
    const a = 2 * h[i]! + h[i - 1]!,
      b = h[i]! + 2 * h[i - 1]!;
    return (a + b) / (a / d[i - 1]! + b / d[i]!);
  });
  return points.slice(1).reduce(
    (path, p, i) => {
      const a = points[i]!,
        dx = h[i]! / 3;
      return (
        path +
        ` C${a.x + dx} ${1000 - a.y - m[i]! * dx} ${p.x - dx} ${1000 - p.y + m[i + 1]! * dx} ${p.x} ${1000 - p.y}`
      );
    },
    `M0 ${1000 - points[0]!.y}`,
  );
}
