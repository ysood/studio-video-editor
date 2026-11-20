import type { ColorOperation } from "../bindings/ColorOperation";
import type { LutSpace } from "../bindings/LutSpace";
import { Field, Select } from "../ui";

const spaces: { id: LutSpace; gamut: string; transfer: string }[] = [
  { id: "acesCct", gamut: "ACES AP1", transfer: "ACEScct" },
  {
    id: "daVinciIntermediate",
    gamut: "DaVinci Wide Gamut",
    transfer: "DaVinci Intermediate",
  },
  { id: "daVinciLinear", gamut: "DaVinci Wide Gamut", transfer: "Linear" },
  { id: "acesCg", gamut: "ACES AP1", transfer: "Linear" },
  {
    id: "sonySLog3SGamut3Cine",
    gamut: "Sony S-Gamut3.Cine",
    transfer: "S-Log3",
  },
  { id: "sonySLog3SGamut3", gamut: "Sony S-Gamut3", transfer: "S-Log3" },
  { id: "arriLogC4", gamut: "ARRI Wide Gamut 4", transfer: "LogC4" },
  { id: "finishedRec709", gamut: "Rec. 709", transfer: "BT.1886 · 100 nit" },
  { id: "srgbGraphic", gamut: "Rec. 709", transfer: "sRGB · 100 nit" },
];
type Conversion = Extract<ColorOperation, { type: "conversion" }>;
export function ConversionInspector({
  op,
  disabled,
  commit,
  upstream,
}: {
  upstream: LutSpace | null;
  op: Conversion;
  disabled: boolean;
  commit: (op: Conversion) => void;
}) {
  return (
    <div className="conversion-controls">
      {(["input", "output"] as const).map((side) => {
        const inherited = spaces.find((s) => s.id === upstream);
        const space = spaces.find((s) => s.id === op[side]);
        const choices = [...new Set(spaces.map((s) => s.gamut))].map(
          (gamut) => ({ value: gamut, label: gamut }),
        );
        const change = (id: LutSpace | null) => commit({ ...op, [side]: id });
        return (
          <fieldset key={side}>
            <legend>{side === "input" ? "Input" : "Output"}</legend>
            <Field label="Color gamut">
              <Select
                ariaLabel={side + " gamut"}
                disabled={disabled}
                options={
                  side === "input"
                    ? [
                        {
                          value: "auto",
                          label: inherited
                            ? "Upstream · " + inherited.gamut
                            : "Follow upstream",
                        },
                        ...choices,
                      ]
                    : choices
                }
                value={space?.gamut ?? "auto"}
                onChange={(gamut) =>
                  change(spaces.find((s) => s.gamut === gamut)?.id ?? null)
                }
              />
            </Field>
            {side === "input" && !space && inherited && (
              <Field label="Transfer">
                <span>{inherited.transfer}</span>
              </Field>
            )}
            {space && (
              <Field label="Transfer">
                <Select
                  ariaLabel={side + " transfer"}
                  disabled={disabled}
                  options={spaces
                    .filter((s) => s.gamut === space.gamut)
                    .map((s) => ({ value: s.id, label: s.transfer }))}
                  value={space.id}
                  onChange={(v) => change(v as LutSpace)}
                />
              </Field>
            )}
          </fieldset>
        );
      })}
      {(op.output === "finishedRec709" || op.output === "srgbGraphic") && (
        <p>ACES 2 SDR rendering · 100 cd/m²</p>
      )}
    </div>
  );
}
