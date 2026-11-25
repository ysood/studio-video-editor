import type { Vec3 } from "../bindings/Vec3";
import { milli, units } from "../transform";
import { Field, NumberInput } from "../ui";

const AXES = ["x", "y", "z"] as const;

/**
 * Three numbers that are one value, as the clip's Position is two: labelled once, a
 * field for each axis. The document holds thousandths and the person reads units,
 * degrees or a factor, so the conversion is here and the caller sees the document's
 * own spelling both ways.
 *
 * Whatever is typed or scrubbed is held inside `min` and `max` before it is reported,
 * which is how a scale is kept from reaching zero: the document refuses a scale with no
 * size, and the field cannot offer one.
 */
export function VectorField({ label, value, onCommit, min, max, step, disabled }: {
  label: string;
  value: Vec3;
  onCommit: (value: Vec3) => void;
  min: number;
  max: number;
  /** How much one pixel of a drag changes a number, in the unit shown. */
  step: number;
  disabled?: boolean;
}) {
  return (
    <Field label={label}>
      <div className="scene-triple">
        {AXES.map((axis) => (
          <NumberInput
            key={axis}
            value={units(value[axis])}
            min={min}
            max={max}
            precision={3}
            step={step}
            disabled={disabled}
            ariaLabel={`${label} ${axis.toUpperCase()}`}
            onCommit={(next) => onCommit({ ...value, [axis]: milli(next) })}
          />
        ))}
      </div>
    </Field>
  );
}
