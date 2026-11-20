import { useState } from "react";
import { Button, Field, Param, Section, Segmented, Select } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { CustomCurve } from "../ui/CustomCurve";
import { keeping, lutSpaces, type Serial } from "./grade";

/**
 * The corrector's numbers, in the order it applies them (`serial_correct` in the
 * worker): the balance of the light first, then its saturation, then its tone. A panel
 * read from the top is then the picture's path through the node, which is how
 * Resolve's manual lays out the inside of one of its own.
 *
 * `slider` is the useful part of a range that can be typed far past: sixteen stops is
 * allowed, and a slider that long has every ordinary exposure in its middle tenth.
 */
const groups = [
  {
    title: "Balance",
    rows: [
      { key: "exposure", label: "Exposure", unit: "stops", range: [-16, 16], slider: [-4, 4], rest: 0 },
      { key: "warmth", label: "Temperature", range: [-2, 2], slider: [-1, 1], rest: 0, ramp: "temperature" },
      { key: "tint", label: "Tint", range: [-2, 2], slider: [-1, 1], rest: 0, ramp: "tint" },
    ],
  },
  {
    title: "Saturation",
    rows: [{ key: "saturation", label: "Saturation", range: [0, 3], slider: [0, 2], rest: 1, ramp: "saturation" }],
  },
  {
    title: "Tone",
    rows: [
      { key: "contrast", label: "Contrast", range: [0, 3], slider: [0, 2], rest: 1 },
      { key: "pivot", label: "Pivot", range: [0, 1], slider: [0, 1], rest: 0.435 },
      { key: "brightness", label: "Brightness", range: [-1, 1], slider: [-0.5, 0.5], rest: 0 },
      { key: "gamma", label: "Gamma", range: [0.1, 10], slider: [0.2, 3], rest: 1 },
    ],
  },
] as const;

/** The corrector with one of its four wheels moved. */
function withWheel(op: Serial, index: number, wheel: Serial["wheels"][number]): Serial {
  const wheels: Serial["wheels"] = [...op.wheels];
  wheels[index] = wheel;
  return { ...op, wheels };
}

/** The corrector with one of its numbers set, from the unit shown to thousandths. */
function withValue(op: Serial, key: (typeof groups)[number]["rows"][number]["key"], shown: number): Serial {
  const n = Math.round(shown * 1000);
  return inGrade(key) ? { ...op, grade: { ...op.grade, [key]: n } } : { ...op, [key]: n };
}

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
                  value={(inGrade(row.key) ? op.grade[row.key] : op[row.key]) / 1000}
                  min={row.range[0]}
                  max={row.range[1]}
                  sliderMin={row.slider[0]}
                  sliderMax={row.slider[1]}
                  step={0.01}
                  precision={2}
                  resetTo={row.rest}
                  onChange={(v) => preview?.(withValue(op, row.key, v))}
                  onCommit={(v) => commit(withValue(op, row.key, v))}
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
