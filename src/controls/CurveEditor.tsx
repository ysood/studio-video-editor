import { NumberInput, Segmented } from "../ui";
import "./color-controls.css";
import { useRef, useState, type PointerEvent } from "react";
import type { Tone } from "../bindings/Tone";
import { bands, channels, curvePath, type Curves } from "../color/grade";

export function CurveEditor({
  value,
  onCommit,
  disabled,
}: {
  value: Curves;
  onCommit: (value: Curves) => void;
  disabled: boolean;
}) {
  const [channel, setChannel] = useState<(typeof channels)[number]>("master");
  const [draft, setDraft] = useState<Tone | null>(null);
  const drag = useRef<{ band: keyof Tone; initial: Curves; pointer: number } | null>(null);
  const tone = draft ?? value[channel];
  function update(e: PointerEvent<SVGSVGElement>, finish: boolean) {
    const active = drag.current;
    if (!active || active.pointer !== e.pointerId) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const base = (bands.indexOf(active.band) + 1) / 4;
    const offset = Math.round((1 - (e.clientY - rect.top) / rect.height - base) * 5000);
    const next = { ...active.initial[channel], [active.band]: Math.max(-1000, Math.min(1000, offset)) };
    if (!finish) return setDraft(next);
    drag.current = null;
    setDraft(null);
    if (!disabled && active.initial === value) onCommit({ ...value, [channel]: next });
  }
  return (
    <div className="curve-editor" data-channel={channel}>
      <Segmented
        label="Curve channel"
        value={channel}
        options={channels.map((c) => ({
          value: c,
          label: c === "master" ? "Master" : c.charAt(0).toUpperCase(),
        }))}
        onChange={(c) => setChannel(c as typeof channel)}
      />
      <svg
        className="curve-plot"
        viewBox="0 0 100 100"
        preserveAspectRatio="none"
        role="img"
        aria-label={channel + " tone curve"}
        onPointerDown={(e) => {
          if (disabled || e.button !== 0 || drag.current) return;
          const rect = e.currentTarget.getBoundingClientRect();
          const index = Math.max(0, Math.min(2, Math.round((4 * (e.clientX - rect.left)) / rect.width) - 1));
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { band: bands[index]!, initial: value, pointer: e.pointerId };
          update(e, false);
        }}
        onPointerMove={(e) => update(e, false)}
        onPointerUp={(e) => update(e, true)}
        onLostPointerCapture={() => {
          drag.current = null;
          setDraft(null);
        }}
      >
        <path className="curve-grid" d="M25 0v100M50 0v100M75 0v100M0 25h100M0 50h100M0 75h100M0 100L100 0" />
        {channels
          .filter((c) => c !== channel)
          .map((c) => (
            <path className="curve-other" key={c} data-channel={c} d={curvePath(value[c])} />
          ))}
        <path className="curve-line" d={curvePath(tone)} />
        {bands.map((b, i) => (
          <circle key={b} cx={25 * (i + 1)} cy={75 - i * 25 - tone[b] / 50} r="1.7" />
        ))}
      </svg>
      <div className="color-values">
        {bands.map((b) => (
          <label key={b}>
            {b}
            <NumberInput
              ariaLabel={channel + " " + b}
              value={tone[b] / 10}
              min={-100}
              max={100}
              precision={1}
              step={0.5}
              disabled={disabled}
              onCommit={(n) => onCommit({ ...value, [channel]: { ...tone, [b]: Math.round(n * 10) } })}
            />
          </label>
        ))}
      </div>
    </div>
  );
}
