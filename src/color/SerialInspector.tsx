import { useState } from "react";
import { Button, Field, Param, Section, Segmented, Select } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { CustomCurve } from "../ui/CustomCurve";
import { lutSpaces, type Serial } from "./grade";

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
      { key: "warmth", label: "Temperature", range: [-2, 2], slider: [-1, 1], rest: 0 },
      { key: "tint", label: "Tint", range: [-2, 2], slider: [-1, 1], rest: 0 },
    ],
  },
  {
    title: "Saturation",
    rows: [{ key: "saturation", label: "Saturation", range: [0, 3], slider: [0, 2], rest: 1 }],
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

const inGrade = (key: string): key is "brightness" | "contrast" | "gamma" | "saturation" =>
  key === "brightness" || key === "contrast" || key === "gamma" || key === "saturation";

export function SerialInspector({
  op,
  histogram,
  disabled,
  commit,
  chooseLut,
}: {
  op: Serial;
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
                    options={lutSpaces}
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
                  disabled={disabled}
                  value={(inGrade(row.key) ? op.grade[row.key] : op[row.key]) / 1000}
                  min={row.range[0]}
                  max={row.range[1]}
                  sliderMin={row.slider[0]}
                  sliderMax={row.slider[1]}
                  step={0.01}
                  precision={2}
                  resetTo={row.rest}
                  onCommit={(v) => {
                    const n = Math.round(v * 1000);
                    commit(
                      inGrade(row.key)
                        ? { ...op, grade: { ...op.grade, [row.key]: n } }
                        : { ...op, [row.key]: n },
                    );
                  }}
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
                onCommit={(w) => {
                  const wheels: Serial["wheels"] = [...op.wheels];
                  wheels[i] = w;
                  commit({ ...op, wheels });
                }}
              />
            ))}
          </div>
        </div>
      )}
    </>
  );
}
