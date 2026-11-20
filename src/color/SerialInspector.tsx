import { useState } from "react";
import { Button, Field, Param, Section, Segmented, Select } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { CustomCurve } from "../ui/CustomCurve";
import { HueCurve, type CurveAxis } from "../ui/HueCurve";
import { keeping, lutSpaces, type Serial } from "./grade";

/**
 * The corrector laid out as Lumetri lays its own out, top down in the order it is
 * applied (`serial_correct` in the worker), every control from a published reference:
 *
 * - Basic Correction. White balance on scene-linear light: temperature and tint name
 *   the light the shot is corrected from, adapted to 6500 K by CAT02 (CIE 159:2004),
 *   tint in Adobe's units. Tone: exposure as 2^stops; contrast about the pivot on the
 *   working space's log values; highlights, shadows, whites and blacks as OpenColorIO's
 *   tone ranges. Saturation by the ASC CDL v1.2.
 * - Creative. The look and its intensity, faded film, vibrance, a second saturation,
 *   and shadow and highlight tints. Adobe publishes none of these; each is built from
 *   the parts here, as `docs/adr/0008-serial-color-nodes.md` sets out.
 * - Curves. RGB, then hue and saturation curves (OpenColorIO's).
 * - Color Wheels. Shadows, midtones and highlights (OpenColorIO's tone ranges per
 *   channel), then the log primaries Lumetri does not have: offset, gamma, and lift,
 *   gamma, gain and offset wheels.
 *
 * `scale` is how many stored units make one shown. `slider` is the useful part of a
 * range that can be typed far past.
 */
const basic = [
  {
    title: "White Balance",
    rows: [
      { key: "temperature", at: "op", label: "Temperature", unit: "K", scale: 1, step: 50, precision: 0, range: [1000, 15000], slider: [2000, 11000], rest: 6500, ramp: "temperature" },
      { key: "tint", at: "op", label: "Tint", scale: 1, step: 1, precision: 0, range: [-150, 150], slider: [-150, 150], rest: 0, ramp: "tint" },
    ],
  },
  {
    title: "Tone",
    rows: [
      { key: "exposure", at: "op", label: "Exposure", unit: "stops", scale: 1000, step: 0.01, precision: 2, range: [-16, 16], slider: [-4, 4], rest: 0 },
      { key: "contrast", at: "grade", label: "Contrast", scale: 1000, step: 0.01, precision: 2, range: [0, 3], slider: [0, 2], rest: 1 },
      { key: "pivot", at: "op", label: "Pivot", scale: 1000, step: 0.001, precision: 3, range: [0, 1], slider: [0, 1], rest: 0.435 },
      { key: "highlights", at: "tone", label: "Highlights", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0, ramp: "tone" },
      { key: "shadows", at: "tone", label: "Shadows", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0, ramp: "tone" },
      { key: "whites", at: "tone", label: "Whites", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0, ramp: "tone" },
      { key: "blacks", at: "tone", label: "Blacks", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0, ramp: "tone" },
    ],
  },
  {
    title: "Saturation",
    rows: [{ key: "saturation", at: "grade", label: "Saturation", scale: 1000, step: 0.01, precision: 2, range: [0, 3], slider: [0, 2], rest: 1, ramp: "saturation" }],
  },
] as const;

/** Lumetri's Creative adjustments, after the look. */
const creativeRows = [
  { key: "fadedFilm", at: "creative", label: "Faded Film", scale: 10, step: 0.1, precision: 1, range: [0, 100], slider: [0, 100], rest: 0, ramp: "tone" },
  { key: "vibrance", at: "creative", label: "Vibrance", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0, ramp: "saturation" },
  { key: "saturation", at: "creative", label: "Saturation", scale: 1000, step: 0.01, precision: 2, range: [0, 3], slider: [0, 2], rest: 1, ramp: "saturation" },
] as const;

/** How much of the look the picture takes, beside the look. */
const intensity = { key: "intensity", at: "creative", label: "Intensity", unit: "%", scale: 10, step: 1, precision: 0, range: [0, 100], slider: [0, 100], rest: 100 } as const;

/** Toward the highlights' tint or the shadows', under the two tint wheels. */
const tintBalance = { key: "tintBalance", at: "creative", label: "Tint Balance", scale: 10, step: 0.1, precision: 1, range: [-100, 100], slider: [-100, 100], rest: 0 } as const;

/** The log primaries, after the range wheels. */
const primaries = [
  { key: "brightness", at: "grade", label: "Offset", scale: 1000, step: 0.001, precision: 3, range: [-1, 1], slider: [-0.5, 0.5], rest: 0 },
  { key: "gamma", at: "grade", label: "Gamma", scale: 1000, step: 0.01, precision: 2, range: [0.1, 10], slider: [0.2, 3], rest: 1 },
] as const;

type Row =
  | (typeof basic)[number]["rows"][number]
  | (typeof primaries)[number]
  | (typeof creativeRows)[number]
  | typeof intensity
  | typeof tintBalance;

/** Lumetri's five hue and saturation curves, by its names. */
const hueCurves = [
  { key: "hueSat", label: "Hue vs Sat", axis: "hue" },
  { key: "hueHue", label: "Hue vs Hue", axis: "hue" },
  { key: "hueLum", label: "Hue vs Luma", axis: "hue" },
  { key: "lumSat", label: "Luma vs Sat", axis: "luma" },
  { key: "satSat", label: "Sat vs Sat", axis: "saturation" },
] as const satisfies readonly { key: keyof Serial["hueCurves"]; label: string; axis: CurveAxis }[];

/** Lumetri's three range wheels, darkest first. */
const ranges = ["Shadows", "Midtones", "Highlights"] as const;

/** The corrector with one of its four primaries wheels moved. */
function withWheel(op: Serial, index: number, wheel: Serial["wheels"][number]): Serial {
  const wheels: Serial["wheels"] = [...op.wheels];
  wheels[index] = wheel;
  return { ...op, wheels };
}

/** The corrector with one of its range wheels changed. */
function withRange(op: Serial, index: number, wheel: Serial["rangeWheels"][number]): Serial {
  const rangeWheels: Serial["rangeWheels"] = [...op.rangeWheels];
  rangeWheels[index] = wheel;
  return { ...op, rangeWheels };
}

/** The corrector with one of its numbers set, from the unit shown to the stored one. */
function withValue(op: Serial, row: Row, shown: number): Serial {
  const n = Math.round(shown * row.scale);
  if (row.at === "grade") return { ...op, grade: { ...op.grade, [row.key]: n } };
  if (row.at === "tone") return { ...op, tone: { ...op.tone, [row.key]: n } };
  if (row.at === "creative") return { ...op, creative: { ...op.creative, [row.key]: n } };
  return { ...op, [row.key]: n };
}

/** A row's number in the unit it is shown in. */
function shownValue(op: Serial, row: Row): number {
  const stored =
    row.at === "grade"
      ? op.grade[row.key as keyof Serial["grade"]]
      : row.at === "tone"
        ? op.tone[row.key as keyof Serial["tone"]]
        : row.at === "creative"
          ? op.creative[row.key as "intensity" | "fadedFilm" | "vibrance" | "saturation" | "tintBalance"]
          : op[row.key as "exposure" | "temperature" | "tint" | "pivot"];
  return stored / row.scale;
}

export function SerialInspector({
  op,
  histogram,
  disabled,
  commit,
  preview,
  chooseLut,
}: {
  op: Serial;
  /** Show what the corrector would do with these settings, before they are set. */
  preview?: (s: Serial) => void;
  histogram?: number[][];
  chooseLut: () => void;
  disabled: boolean;
  commit: (s: Serial) => void;
}) {
  const [palette, setPalette] = useState("basic");
  const [hueCurve, setHueCurve] = useState<(typeof hueCurves)[number]["key"]>("hueSat");
  const curve = hueCurves.find((c) => c.key === hueCurve)!;
  const param = (row: Row) => (
    <Param
      key={row.key}
      label={row.label}
      unit={"unit" in row ? row.unit : undefined}
      ramp={"ramp" in row ? row.ramp : undefined}
      disabled={disabled}
      value={shownValue(op, row)}
      min={row.range[0]}
      max={row.range[1]}
      sliderMin={row.slider[0]}
      sliderMax={row.slider[1]}
      step={row.step}
      precision={row.precision}
      resetTo={row.rest}
      onChange={(v) => preview?.(withValue(op, row, v))}
      onCommit={(v) => commit(withValue(op, row, v))}
    />
  );
  return (
    <>
      <Segmented
        label="Corrector section"
        value={palette}
        options={[
          { value: "basic", label: "Basic" },
          { value: "creative", label: "Creative" },
          { value: "curves", label: "Curves" },
          { value: "wheels", label: "Wheels" },
        ]}
        onChange={setPalette}
      />
      {palette === "basic" && (
        <div className="grading-primaries">
          {basic.map((group) => (
            <Section key={group.title} title={group.title}>
              {group.rows.map(param)}
            </Section>
          ))}
        </div>
      )}
      {palette === "curves" && (
        <div className="grading-primaries">
          <Section title="RGB Curves">
            <CustomCurve
              histogram={histogram}
              curves={op.curves}
              disabled={disabled}
              commit={(curves) => commit({ ...op, curves })}
            />
          </Section>
          <Section title="Hue Saturation Curves">
            <Select
              ariaLabel="Hue saturation curve"
              value={hueCurve}
              options={hueCurves.map((c) => ({
                value: c.key,
                label: c.label + (op.hueCurves[c.key].length ? " · edited" : ""),
              }))}
              onChange={(v) => setHueCurve(v as typeof hueCurve)}
            />
            <HueCurve
              key={curve.key}
              label={curve.label}
              axis={curve.axis}
              points={op.hueCurves[curve.key]}
              disabled={disabled}
              commit={(points) => commit({ ...op, hueCurves: { ...op.hueCurves, [curve.key]: points } })}
            />
          </Section>
        </div>
      )}
      {palette === "wheels" && (
        <div className="grading-primaries">
          <Section title="Color Wheels">
            <div className="balance-wheels">
              {ranges.map((label, i) => {
                const wheel = op.rangeWheels[i]!;
                return (
                  <BalanceWheel
                    key={label}
                    label={label}
                    value={{ hue: wheel.hue, strength: wheel.strength }}
                    disabled={disabled}
                    onChange={(w) => preview?.(withRange(op, i, { ...wheel, ...w }))}
                    onCommit={(w) => commit(withRange(op, i, { ...wheel, ...w }))}
                  />
                );
              })}
            </div>
            {/* Each wheel's brightness, as the slider beside each of Lumetri's: a row
                apiece, since three sliders side by side do not fit an inspector. */}
            {ranges.map((label, i) => {
              const wheel = op.rangeWheels[i]!;
              const level = (v: number) => withRange(op, i, { ...wheel, level: Math.round(v * 10) });
              return (
                <Param
                  key={label}
                  label={label}
                  ramp="tone"
                  disabled={disabled}
                  value={wheel.level / 10}
                  min={-100}
                  max={100}
                  step={0.1}
                  precision={1}
                  resetTo={0}
                  onChange={(v) => preview?.(level(v))}
                  onCommit={(v) => commit(level(v))}
                />
              );
            })}
          </Section>
          <Section title="Log Primaries">
            {primaries.map(param)}
            <div className="balance-wheels serial-wheels">
              {["Lift", "Gamma", "Gain", "Offset"].map((label, i) => (
                <BalanceWheel
                  key={label}
                  label={label}
                  value={op.wheels[i]!}
                  disabled={disabled}
                  onChange={(w) => preview?.(withWheel(op, i, w))}
                  onCommit={(w) => commit(withWheel(op, i, w))}
                />
              ))}
            </div>
          </Section>
        </div>
      )}
      {palette === "creative" && (
        <div className="grading-primaries">
          <Section title="Look">
            <div className="conversion-controls">
              <Field label="Lookup table">
                <Button disabled={disabled} onClick={chooseLut}>
                  {op.look?.path.split("/").pop() ?? "Choose file…"}
                </Button>
              </Field>
              {op.look && (
                <>
                  {(["input", "output"] as const).map((key) => (
                    <Field key={key} label={key === "input" ? "LUT expects" : "LUT produces"}>
                      <Select
                        ariaLabel={"LUT " + key}
                        disabled={disabled}
                        options={keeping(lutSpaces, op.look![key])}
                        value={op.look![key]}
                        onChange={(v) => commit({ ...op, look: { ...op.look!, [key]: v } })}
                      />
                    </Field>
                  ))}
                  {param(intensity)}
                  <Button
                    disabled={disabled}
                    onClick={() => {
                      const { look: _, ...rest } = op;
                      commit(rest);
                    }}
                  >
                    Remove LUT
                  </Button>
                </>
              )}
            </div>
          </Section>
          <Section title="Adjustments">
            {creativeRows.map(param)}
            <div className="balance-wheels serial-wheels">
              {(["shadowTint", "highlightTint"] as const).map((key) => (
                <BalanceWheel
                  key={key}
                  label={key === "shadowTint" ? "Shadow Tint" : "Highlight Tint"}
                  value={op.creative[key]}
                  disabled={disabled}
                  onChange={(w) => preview?.({ ...op, creative: { ...op.creative, [key]: w } })}
                  onCommit={(w) => commit({ ...op, creative: { ...op.creative, [key]: w } })}
                />
              ))}
            </div>
            {param(tintBalance)}
          </Section>
        </div>
      )}
    </>
  );
}
