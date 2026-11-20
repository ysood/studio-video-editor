import type { ColorOperation } from "../bindings/ColorOperation";
import type { LutSpace } from "../bindings/LutSpace";
import { Field, Select } from "../ui";

const spaces: { id: LutSpace; gamut: string; transfer: string }[] = [
  {
    id: "daVinciIntermediate",
    gamut: "DaVinci Wide Gamut",
    transfer: "DaVinci Intermediate",
  },
  { id: "acesCct", gamut: "ACES AP1", transfer: "ACEScct" },
  { id: "daVinciLinear", gamut: "DaVinci Wide Gamut", transfer: "Linear" },
  { id: "acesCg", gamut: "ACES AP1", transfer: "Linear" },
  {
    id: "sonySLog3SGamut3Cine",
    gamut: "Sony S-Gamut3.Cine",
    transfer: "S-Log3",
  },
  { id: "sonySLog3SGamut3", gamut: "Sony S-Gamut3", transfer: "S-Log3" },
  { id: "arriLogC4", gamut: "ARRI Wide Gamut 4", transfer: "LogC4" },
  { id: "rec709A", gamut: "Rec. 709", transfer: "Rec. 709-A" },
  { id: "finishedRec709", gamut: "Rec. 709", transfer: "BT.1886 · 100 nit" },
  { id: "srgbGraphic", gamut: "Rec. 709", transfer: "sRGB · 100 nit" },
];
const offered = new Set<LutSpace>([
  "daVinciIntermediate",
  "acesCct",
  "sonySLog3SGamut3Cine",
  "sonySLog3SGamut3",
  "rec709A",
]);
type Conversion = Extract<ColorOperation, { type: "conversion" }>;

/** Stands for "take what arrives", since a select cannot hold an empty value. */
const FOLLOW = "follow";

/**
 * A colour space transform, laid out as Resolve lays its own out: the input's colour
 * space and gamma, then the output's. The input can be left to follow what arrives,
 * the media's own profile or the node before, and says which and what it is; choosing
 * a value instead assigns it, reading what arrives as that.
 */
export function ConversionInspector({
  op,
  disabled,
  commit,
  upstream,
  upstreamFrom,
}: {
  upstream: LutSpace | null;
  upstreamFrom: "source" | "node";
  op: Conversion;
  disabled: boolean;
  commit: (op: Conversion) => void;
}) {
  // The two working spaces, Sony's two and Rec.709-A, plus whatever this
  // node or what arrives already is, so an older choice still reads as itself.
  const shown = spaces.filter(
    (s) =>
      offered.has(s.id) ||
      s.id === op.input ||
      s.id === op.output ||
      s.id === upstream,
  );
  const gamuts = [...new Set(shown.map((s) => s.gamut))];
  const inherited = spaces.find((s) => s.id === upstream);
  const from = upstreamFrom === "source" ? "From source" : "From previous node";
  const input = spaces.find((s) => s.id === op.input);
  const output = spaces.find((s) => s.id === op.output);
  const set = (side: "input" | "output", id: LutSpace | null) => commit({ ...op, [side]: id });
  // The first space of a gamut, for when only the gamut is chosen.
  const firstOf = (gamut: string) => shown.find((s) => s.gamut === gamut)?.id ?? null;
  const transfersOf = (gamut: string | undefined) =>
    shown.filter((s) => s.gamut === gamut).map((s) => ({ value: s.id, label: s.transfer }));

  return (
    <div className="conversion-controls">
      <Field label="Input Color Space">
        <Select
          ariaLabel="Input color space"
          disabled={disabled}
          options={[
            { value: FOLLOW, label: inherited ? `${from} · ${inherited.gamut}` : from },
            ...gamuts.map((gamut) => ({ value: gamut, label: gamut })),
          ]}
          value={input?.gamut ?? FOLLOW}
          onChange={(gamut) => set("input", gamut === FOLLOW ? null : firstOf(gamut))}
        />
      </Field>
      <Field label="Input Gamma">
        <Select
          ariaLabel="Input gamma"
          disabled={disabled}
          options={
            input
              ? transfersOf(input.gamut)
              : [
                  { value: FOLLOW, label: inherited ? `${from} · ${inherited.transfer}` : from },
                  ...transfersOf(inherited?.gamut),
                ]
          }
          value={input?.id ?? FOLLOW}
          onChange={(id) => set("input", id === FOLLOW ? null : (id as LutSpace))}
        />
      </Field>
      <Field label="Output Color Space">
        <Select
          ariaLabel="Output color space"
          disabled={disabled}
          options={gamuts.map((gamut) => ({ value: gamut, label: gamut }))}
          value={output?.gamut ?? gamuts[0]!}
          onChange={(gamut) => {
            const id = firstOf(gamut);
            if (id) set("output", id);
          }}
        />
      </Field>
      <Field label="Output Gamma">
        <Select
          ariaLabel="Output gamma"
          disabled={disabled}
          options={transfersOf(output?.gamut)}
          value={op.output}
          onChange={(id) => set("output", id as LutSpace)}
        />
      </Field>
      {(op.output === "rec709A" ||
        op.output === "finishedRec709" ||
        op.output === "srgbGraphic") && (
        <p>ACES 2 SDR rendering · 100 cd/m²</p>
      )}
    </div>
  );
}
