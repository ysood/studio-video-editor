import type { ColorOperation } from "../bindings/ColorOperation";
import { Button, Field, Param } from "../ui";

type Look = Extract<ColorOperation, { type: "look" }>;

/**
 * A LUT as a node of its own: the file, and how much of it the picture takes. It maps
 * whatever numbers reach it, as a LUT node does in DaVinci Resolve, so what it is fed is
 * decided by the node before it (a colour space transform to Cineon Film Log ahead of
 * a film print LUT, say). A node rather than part of a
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
  const file = op.file;
  return (
    <div className="conversion-controls rows-compact">
      <Field label="LUT file">
        <Button disabled={disabled} title={file?.path} onClick={chooseLut}>
          <span className="truncate">{file ? file.path.split("/").pop() : "Choose file…"}</span>
        </Button>
      </Field>
      {/* A LUT maps the numbers that reach it, so there is nothing to tell it about
          them; until a file is chosen the node passes the picture through. */}
      {file && (
        <>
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
        </>
      )}
    </div>
  );
}
