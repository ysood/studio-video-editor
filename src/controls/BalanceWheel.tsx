import { IconButton, NumberInput } from "../ui";
import "./color-controls.css";
import { useRef, useState, type PointerEvent } from "react";
import type { ColorWheel } from "../bindings/ColorWheel";

/** A number that reads as text until it is pointed at or typed in. */
const READOUT = "border-transparent px-1 text-center hover:border-edge-strong focus:border-edge-strong";

export function BalanceWheel({
  label,
  value,
  onCommit,
  onChange,
  disabled,
}: {
  label: string;
  value: ColorWheel;
  onCommit: (wheel: ColorWheel) => void;
  /** Hears every position while the puck is dragged, for showing it before it is set. */
  onChange?: (wheel: ColorWheel) => void;
  disabled: boolean;
}) {
  const [draft, setDraft] = useState<ColorWheel | null>(null);
  const pointer = useRef<number | null>(null);
  const shown = draft ?? value;
  const radians = (shown.hue * Math.PI) / 180;
  function read(e: PointerEvent<HTMLDivElement>) {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = (2 * (e.clientX - rect.left)) / rect.width - 1;
    const y = 1 - (2 * (e.clientY - rect.top)) / rect.height;
    return {
      hue: (Math.round((Math.atan2(x, y) * 180) / Math.PI) + 360) % 360,
      strength: Math.min(1000, Math.round(Math.hypot(x, y) * 1000)),
    };
  }
  return (
    <div className="balance-control">
      {/* The name over the middle of its wheel, as Resolve sets it, with the reset to
          one side; the empty cell balances the reset so the name is truly centred. */}
      <div className="wheel-title">
        <span aria-hidden="true" />
        <span>{label}</span>
        <IconButton
          size="small"
          label={"Reset " + label}
          icon="reset"
          disabled={disabled || !value.strength}
          onClick={() => onCommit({ hue: 0, strength: 0 })}
        />
      </div>
      <div
        className="balance-wheel"
        aria-hidden="true"
        onPointerDown={(e) => {
          if (disabled || e.button !== 0 || pointer.current !== null) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          pointer.current = e.pointerId;
          setDraft(read(e));
          if (!disabled) onChange?.(read(e));
        }}
        onPointerMove={(e) => {
          if (pointer.current !== e.pointerId) return;
          setDraft(read(e));
          if (!disabled) onChange?.(read(e));
        }}
        onPointerUp={(e) => {
          if (pointer.current === e.pointerId && !disabled) onCommit(read(e));
        }}
        onLostPointerCapture={() => {
          pointer.current = null;
          setDraft(null);
        }}
      >
        <i
          style={{
            left: 50 + 0.05 * shown.strength * Math.sin(radians) + "%",
            top: 50 - 0.05 * shown.strength * Math.cos(radians) + "%",
          }}
        />
      </div>
      {/* The two numbers under the wheel, side by side and unboxed until they are
          pointed at, as the slider rows' numbers are: the wheel is what is read, and
          these are for the exact value. Units are said on hover, not in the name. */}
      <div className="wheel-readout">
        <label title="Hue, in degrees">
          Hue
          <NumberInput
            ariaLabel={label + " hue, in degrees"}
            className={READOUT}
            value={shown.hue}
            disabled={disabled}
            min={0}
            max={359}
            step={1}
            onCommit={(hue) => onCommit({ ...value, hue })}
          />
        </label>
        <label title="Amount, in percent">
          Amount
          <NumberInput
            ariaLabel={label + " amount, in percent"}
            className={READOUT}
            value={shown.strength / 10}
            disabled={disabled}
            min={0}
            max={100}
            step={0.5}
            precision={1}
            onCommit={(n) => onCommit({ ...value, strength: Math.round(n * 10) })}
          />
        </label>
      </div>
    </div>
  );
}
