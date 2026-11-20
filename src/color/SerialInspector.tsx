import { useState } from "react";
import { Button, Field, NumberInput, Segmented, Select } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { CustomCurve } from "../ui/CustomCurve";
import { lutSpaces, type Serial } from "./grade";

const basic = [
  ["exposure", "Exposure (stops)", -16, 16],
  ["warmth", "Warmth", -2, 2],
  ["tint", "Tint", -2, 2],
  ["brightness", "Brightness", -1, 1],
  ["contrast", "Contrast", 0, 3],
  ["pivot", "Pivot", 0, 1],
  ["gamma", "Gamma", 0.1, 10],
  ["saturation", "Saturation", 0, 3],
] as const;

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
          { value: "primaries", label: "Primaries" },
          { value: "curves", label: "Custom curves" },
          { value: "look", label: "Look LUT" },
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
          <div className="grade-dials">
            {basic.map(([key, label, min, max]) => {
              const isGrade =
                key === "brightness" ||
                key === "contrast" ||
                key === "gamma" ||
                key === "saturation";
              return (
                <label key={key}>
                  {label}
                  <NumberInput
                    ariaLabel={label}
                    disabled={disabled}
                    value={(isGrade ? op.grade[key] : op[key]) / 1000}
                    min={min}
                    max={max}
                    step={0.005}
                    precision={3}
                    onCommit={(v) => {
                      const n = Math.round(v * 1000);
                      commit(
                        isGrade
                          ? { ...op, grade: { ...op.grade, [key]: n } }
                          : { ...op, [key]: n },
                      );
                    }}
                  />
                </label>
              );
            })}
          </div>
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
