import type { ColorOperation } from "../bindings/ColorOperation";
import { Button, Field, Param, Select } from "../ui";
import { keeping, lutSpaces } from "./grade";

type Look = Extract<ColorOperation, { type: "look" }>;

/**
 * A creative LUT as a node of its own: the file, the encodings it expects and
 * produces, and how much of it the picture takes. A node rather than part of a
 * corrector, so it can sit anywhere in the chain and be switched off on its own, as a
 * look is in a grading tool's node graph.
 */
export function LookInspector({
  op,
  disabled,
  commit,
  preview,
  chooseLut,
}: {
  op: Look;
  disabled: boolean;
  commit: (op: Look) => void;
  preview?: (op: Look) => void;
  chooseLut: () => void;
}) {
  const at = (intensity: number) => ({ ...op, intensity: Math.round(intensity * 10) });
  return (
    <div className="conversion-controls">
      <Field label="LUT file">
        <Button disabled={disabled} title={op.file.path} onClick={chooseLut}>
          <span className="truncate">{op.file.path.split("/").pop()}</span>
        </Button>
      </Field>
      {(["input", "output"] as const).map((key) => (
        <Field key={key} label={key === "input" ? "LUT expects" : "LUT produces"}>
          <Select
            ariaLabel={"LUT " + key}
            disabled={disabled}
            options={keeping(lutSpaces, op.file[key])}
            value={op.file[key]}
            onChange={(v) => commit({ ...op, file: { ...op.file, [key]: v as Look["file"]["input"] } })}
          />
        </Field>
      ))}
      <Param
        label="Intensity"
        unit="%"
        disabled={disabled}
        value={op.intensity / 10}
        min={0}
        max={100}
        step={1}
        precision={0}
        resetTo={100}
        onChange={(v) => preview?.(at(v))}
        onCommit={(v) => commit(at(v))}
      />
    </div>
  );
}
