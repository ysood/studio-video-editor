import type { ColorOperation } from "../bindings/ColorOperation";
import type { ColorSpace } from "../bindings/ColorSpace";
import type { Gamma } from "../bindings/Gamma";
import type { ToneMapping } from "../bindings/ToneMapping";
import { Field, Select } from "../ui";
import { colorSpaces, gammas, toneMappings } from "./grade";

type Conversion = Extract<ColorOperation, { type: "conversion" }>;

/**
 * A colour space transform, laid out as DaVinci Resolve lays its own out: what the
 * numbers reaching the node are (a colour space and a gamma), what they become, and
 * how light the output cannot hold is fitted into it. Nothing is inferred: the node
 * converts what it is told to and nothing else in the chain converts for it.
 */
export function ConversionInspector({
  op,
  disabled,
  commit,
}: {
  op: Conversion;
  disabled: boolean;
  commit: (op: Conversion) => void;
}) {
  return (
    <div className="conversion-controls rows-compact">
      <Field label="Input Color Space">
        <Select
          ariaLabel="Input color space"
          disabled={disabled}
          options={colorSpaces}
          value={op.inputSpace}
          onChange={(v) => commit({ ...op, inputSpace: v as ColorSpace })}
        />
      </Field>
      <Field label="Input Gamma">
        <Select
          ariaLabel="Input gamma"
          disabled={disabled}
          options={gammas}
          value={op.inputGamma}
          onChange={(v) => commit({ ...op, inputGamma: v as Gamma })}
        />
      </Field>
      <Field label="Output Color Space">
        <Select
          ariaLabel="Output color space"
          disabled={disabled}
          options={colorSpaces}
          value={op.outputSpace}
          onChange={(v) => commit({ ...op, outputSpace: v as ColorSpace })}
        />
      </Field>
      <Field label="Output Gamma">
        <Select
          ariaLabel="Output gamma"
          disabled={disabled}
          options={gammas}
          value={op.outputGamma}
          onChange={(v) => commit({ ...op, outputGamma: v as Gamma })}
        />
      </Field>
      <Field label="Tone Mapping Method">
        <Select
          ariaLabel="Tone mapping method"
          disabled={disabled}
          options={toneMappings}
          value={op.toneMapping}
          onChange={(v) => commit({ ...op, toneMapping: v as ToneMapping })}
        />
      </Field>
    </div>
  );
}
