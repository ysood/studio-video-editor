import { useState } from "react";
import { Button, Field, Param, Section, Segmented, Select } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { CustomCurve } from "../ui/CustomCurve";
import { keeping, lutSpaces, type Serial } from "./grade";

/**
 * The corrector's numbers, in the order it applies them (`serial_correct` in the
 * worker), each defined by a published reference rather than by this app:
 *
 * - Balance, on scene-linear light. Exposure is 2^stops. Temperature and tint name the
 *   light the shot is corrected from, adapted to 6500 K by CAT02 (CIE 159:2004), with
 *   tint in Adobe's units, so they read as Lightroom's and Camera Raw's do.
 * - Tone, on the working space's log values as grading tools apply primaries: contrast
 *   about the pivot, the ASC CDL offset, then gamma with black and white held (Nuke's
 *   Grade).
 * - Saturation, last of the primaries as the ASC CDL v1.2 orders it, by its definition:
 *   Rec. 709 luma weights on the working space's values.
 *
 * `scale` is how many stored units make one shown: thousandths for most, whole kelvins
 * and tint units for the balance. `slider` is the useful part of a range that can be
 * typed far past.
 */
const groups = [
  {
    title: "Balance",
    rows: [
      { key: "exposure", label: "Exposure", unit: "stops", scale: 1000, step: 0.01, precision: 2, range: [-16, 16], slider: [-4, 4], rest: 0 },
      { key: "temperature", label: "Temperature", unit: "K", scale: 1, step: 50, precision: 0, range: [1000, 15000], slider: [2000, 11000], rest: 6500, ramp: "temperature" },
      { key: "tint", label: "Tint", scale: 1, step: 1, precision: 0, range: [-150, 150], slider: [-150, 150], rest: 0, ramp: "tint" },
    ],
  },
  {
    title: "Tone",
    rows: [
      { key: "contrast", label: "Contrast", scale: 1000, step: 0.01, precision: 2, range: [0, 3], slider: [0, 2], rest: 1 },
      { key: "pivot", label: "Pivot", scale: 1000, step: 0.001, precision: 3, range: [0, 1], slider: [0, 1], rest: 0.435 },
      { key: "brightness", label: "Offset", scale: 1000, step: 0.001, precision: 3, range: [-1, 1], slider: [-0.5, 0.5], rest: 0 },
      { key: "gamma", label: "Gamma", scale: 1000, step: 0.01, precision: 2, range: [0.1, 10], slider: [0.2, 3], rest: 1 },
    ],
  },
  {
    title: "Saturation",
    rows: [{ key: "saturation", label: "Saturation", scale: 1000, step: 0.01, precision: 2, range: [0, 3], slider: [0, 2], rest: 1, ramp: "saturation" }],
  },
] as const;

type Row = (typeof groups)[number]["rows"][number];

/** The corrector with one of its four wheels moved. */
function withWheel(op: Serial, index: number, wheel: Serial["wheels"][number]): Serial {
  const wheels: Serial["wheels"] = [...op.wheels];
  wheels[index] = wheel;
  return { ...op, wheels };
}

/** The corrector with one of its numbers set, from the unit shown to the stored one. */
function withValue(op: Serial, row: Row, shown: number): Serial {
  const n = Math.round(shown * row.scale);
  return inGrade(row.key) ? { ...op, grade: { ...op.grade, [row.key]: n } } : { ...op, [row.key]: n };
}

/** A row's number in the unit it is shown in. */
const shownValue = (op: Serial, row: Row) => (inGrade(row.key) ? op.grade[row.key] : op[row.key]) / row.scale;

const inGrade = (key: string): key is "brightness" | "contrast" | "gamma" | "saturation" =>
  key === "brightness" || key === "contrast" || key === "gamma" || key === "saturation";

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
  const [palette, setPalette] = useState("primaries");
  return (
    <>
      <Segmented
        label="Corrector palette"
        value={palette}
        options={[
          { value: "primaries", label: "Color" },
          { value: "curves", label: "Curves" },
          { value: "look", label: "Look" },
        ]}
        onChange={setPalette}
      />
      {palette === "look" ? (
        <div className="conversion-controls">
          <Field label="Lookup table">
            <Button disabled={disabled} onClick={chooseLut}>
              {op.look?.path.split("/").pop() ?? "Choose file…"}
            </Button>
          </Field>
          {op.look && (
            <>
              {(["input", "output"] as const).map((key) => (
                <Field
                  key={key}
                  label={key === "input" ? "LUT expects" : "LUT produces"}
                >
                  <Select
                    ariaLabel={"LUT " + key}
                    disabled={disabled}
                    options={keeping(lutSpaces, op.look![key])}
                    value={op.look![key]}
                    onChange={(v) =>
                      commit({ ...op, look: { ...op.look!, [key]: v } })
                    }
                  />
                </Field>
              ))}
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
      ) : palette === "curves" ? (
        <CustomCurve
          histogram={histogram}
          curves={op.curves}
          disabled={disabled}
          commit={(curves) => commit({ ...op, curves })}
        />
      ) : (
        <div className="grading-primaries">
          {groups.map((group) => (
            <Section key={group.title} title={group.title}>
              {group.rows.map((row) => (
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
              ))}
            </Section>
          ))}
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
        </div>
      )}
    </>
  );
}
