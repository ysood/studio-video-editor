import { LookInspector } from "./LookInspector";
import { SerialInspector } from "./SerialInspector";
import { ConversionInspector } from "./ConversionInspector";
import type { ColorNode } from "../bindings/ColorNode";
import type { Grade } from "../bindings/Grade";
import { Button, Field, NumberInput, Switch, TextInput } from "../ui";
import { BalanceWheel } from "../ui/BalanceWheel";
import { bands } from "./grade";
import { CurveEditor } from "../ui/CurveEditor";
import { Slider } from "../ui/Field";
import { neutral, operationNames } from "./grade";

const limits: Record<keyof Grade, [number, number]> = {
  brightness: [-1, 1],
  contrast: [0, 3],
  saturation: [0, 3],
  gamma: [0.1, 10],
};
export function NodeInspector({
  node,
  histogram,
  disabled,
  update,
  preview,
  chooseLut,
  upstream,
  upstreamFrom,
}: {
  node: ColorNode;
  /** Show the node as it would be, without writing it: for a control being dragged. */
  preview?: (node: ColorNode) => void;
  histogram?: number[][];
  upstream: import("../bindings/LutSpace").LutSpace | null;
  /** Whether what reaches the node is the media itself or a node before it. */
  upstreamFrom: "source" | "node";
  disabled: boolean;
  update: (node: ColorNode) => void;
  chooseLut: () => void;
}) {
  const op = node.operation;
  return (
    <div className="color-inspector-body">
      <div className="color-heading">
        <h2>{operationNames[op.type]}</h2>
        <Switch
          checked={node.enabled}
          disabled={disabled}
          ariaLabel="Enable node"
          onChange={(enabled) => update({ ...node, enabled })}
        />
      </div>
      <Field label="Node name">
        <TextInput
          ariaLabel="Node name"
          value={node.name}
          disabled={disabled}
          onCommit={(v) => update({ ...node, name: v.trim() })}
        />
      </Field>
      {op.type === "serial" && (
        <SerialInspector
          histogram={histogram}
          op={op}
          disabled={disabled}
          commit={(operation) => update({ ...node, operation })}
          preview={preview && ((operation) => preview({ ...node, operation }))}
        />
      )}
      {op.type === "conversion" && (
        <ConversionInspector
          upstream={upstream}
          upstreamFrom={upstreamFrom}
          op={op}
          disabled={disabled}
          commit={(operation) => update({ ...node, operation })}
        />
      )}
      {op.type === "balance" && (
        <div className="balance-wheels">
          {bands.map((band) => (
            <BalanceWheel
              key={band}
              label={band}
              value={op[band]}
              disabled={disabled}
              onCommit={(wheel) =>
                update({ ...node, operation: { ...op, [band]: wheel } })
              }
            />
          ))}
        </div>
      )}
      {op.type === "curves" && (
        <CurveEditor
          value={op}
          disabled={disabled}
          onCommit={(operation) => update({ ...node, operation })}
        />
      )}
      {op.type === "correction" && (
        <div className="primary-controls">
          {(Object.keys(limits) as (keyof Grade)[]).map((key) => {
            const [min, max] = limits[key];
            const commit = (n: number) =>
              update({
                ...node,
                operation: {
                  ...op,
                  grade: { ...op.grade, [key]: Math.round(n * 1000) },
                },
              });
            return (
              <div className="primary-control" key={key}>
                <label>
                  {key}
                  <NumberInput
                    ariaLabel={key}
                    disabled={disabled}
                    value={op.grade[key] / 1000}
                    min={min}
                    max={max}
                    precision={3}
                    step={0.005}
                    onCommit={commit}
                  />
                </label>
                <Slider
                  ariaLabel={key + " adjustment"}
                  ramp={key === "saturation" ? "saturation" : "tone"}
                  value={op.grade[key] / 1000}
                  min={min}
                  max={max}
                  step={0.005}
                  disabled={disabled}
                  resetTo={neutral[key] / 1000}
                  onCommit={commit}
                />
              </div>
            );
          })}
        </div>
      )}
      {op.type === "look" && (
        <LookInspector
          op={op}
          disabled={disabled}
          chooseLut={chooseLut}
          commit={(operation) => update({ ...node, operation })}
          preview={preview && ((operation) => preview({ ...node, operation }))}
        />
      )}
      {op.type === "lut" && (
        <Field label="LUT file">
          <Button disabled={disabled} title={op.path} onClick={chooseLut}>
            <span className="truncate">{op.path.split("/").pop()}</span>
          </Button>
        </Field>
      )}
    </div>
  );
}
