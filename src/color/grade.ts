import type { ColorNode } from "../bindings/ColorNode";
import type { ColorOperation } from "../bindings/ColorOperation";
import type { ColorSpace } from "../bindings/ColorSpace";
import type { Gamma } from "../bindings/Gamma";
import type { InputProfile } from "../bindings/InputProfile";
import type { TimelineColor } from "../bindings/TimelineColor";
import type { ToneMapping } from "../bindings/ToneMapping";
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
  conversion: "Color Space Transform",
  balance: "Color wheels",
  correction: "Primaries",
  curves: "RGB curves",
  lut: "Lookup table",
  look: "LUT",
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

/**
 * Colour spaces and gammas, named as DaVinci Resolve names them and never as one
 * choice: a colour space is a gamut (a set of primaries), a gamma is the curve the
 * numbers are on. The lists are short on purpose: what is shot (Sony), what is graded
 * in (DaVinci Wide Gamut), what film LUTs expect (Cineon) and what is delivered.
 */
export const colorSpaces: { value: ColorSpace; label: string }[] = [
  { value: "sGamut3Cine", label: "Sony S-Gamut3.Cine" },
  { value: "sGamut3", label: "Sony S-Gamut3" },
  { value: "daVinciWideGamut", label: "DaVinci Wide Gamut" },
  { value: "rec709", label: "Rec.709" },
];
export const gammas: { value: Gamma; label: string }[] = [
  { value: "sLog3", label: "Sony S-Log3" },
  { value: "daVinciIntermediate", label: "DaVinci Intermediate" },
  { value: "cineonFilmLog", label: "Cineon Film Log" },
  { value: "rec709A", label: "Rec.709-A" },
  { value: "gamma24", label: "Gamma 2.4" },
  { value: "srgb", label: "sRGB" },
];
export const toneMappings: { value: ToneMapping; label: string }[] = [
  { value: "none", label: "None" },
  { value: "daVinci", label: "DaVinci" },
];

/** The space a sequence is graded in unless it is told otherwise, as in Resolve. */
export const defaultTimeline: TimelineColor = {
  space: "daVinciWideGamut",
  gamma: "daVinciIntermediate",
};

/**
 * What a source was shot in, as the colour space and gamma its CST IN starts from. A
 * Sony log clip says so in its file. Anything that says nothing (a phone clip, a
 * graphic) is taken as it will be delivered, Rec.709 as a Mac shows it, so its
 * transforms in and out change nothing and it is graded where it already is.
 */
export function sourceOf(profile: InputProfile | null): { space: ColorSpace; gamma: Gamma } {
  if (profile === "sonySLog3SGamut3Cine") return { space: "sGamut3Cine", gamma: "sLog3" };
  if (profile === "sonySLog3SGamut3") return { space: "sGamut3", gamma: "sLog3" };
  if (profile === "finishedRec709") return { space: "rec709", gamma: "gamma24" };
  if (profile === "srgbGraphic") return { space: "rec709", gamma: "srgb" };
  return delivery;
}

/** What everything is delivered as: Rec.709 as a Mac shows it. */
export const delivery: { space: ColorSpace; gamma: Gamma } = { space: "rec709", gamma: "rec709A" };

/**
 * The nodes a clip starts with, as a grade is laid out in DaVinci Resolve: CST IN from
 * what was shot to where it is graded, and CST OUT from there to the delivery. Log
 * footage is graded in DaVinci Wide Gamut / Intermediate and its highlights rolled off
 * on the way out; anything else is graded as it is, and both transforms change nothing.
 * Tone mapping is on for every transform, as it is on a new one in Resolve: it only
 * acts where the output cannot hold the input's light, which is the way out to Rec.709.
 */
export function startingChain(source: { space: ColorSpace; gamma: Gamma }): ColorNode[] {
  const log = source.gamma === "sLog3";
  const graded = log ? defaultTimeline : delivery;
  const node = (name: string, operation: ColorOperation): ColorNode => ({
    id: crypto.randomUUID(),
    name,
    enabled: true,
    operation,
  });
  return [
    node("CST IN", {
      type: "conversion",
      inputSpace: source.space,
      inputGamma: source.gamma,
      outputSpace: graded.space,
      outputGamma: graded.gamma,
      toneMapping: "daVinci",
    }),
    node("CST OUT", {
      type: "conversion",
      inputSpace: graded.space,
      inputGamma: graded.gamma,
      outputSpace: delivery.space,
      outputGamma: delivery.gamma,
      toneMapping: "daVinci",
    }),
  ];
}

export type Serial = Extract<ColorOperation, { type: "serial" }>;
export const identityCurve = () => [
  { x: 0, y: 0 },
  { x: 1000, y: 1000 },
];
export function newSerial(): Serial {
  const wheel = () => ({ hue: 0, strength: 0 });
  const range = () => ({ hue: 0, strength: 0, level: 0 });
  return {
    type: "serial",
    exposure: 0,
    // The reference white: a corrector that changes nothing.
    temperature: 6500,
    tint: 0,
    // Resolve's own default contrast pivot, and the inspector's reset value.
    pivot: 435,
    grade: { ...neutral },
    wheels: [wheel(), wheel(), wheel(), wheel()],
    tone: { highlights: 0, shadows: 0, whites: 0, blacks: 0, fadedFilm: 0 },
    hueCurves: { hueSat: [], hueHue: [], hueLum: [], lumSat: [], satSat: [] },
    rangeWheels: [range(), range(), range()],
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
