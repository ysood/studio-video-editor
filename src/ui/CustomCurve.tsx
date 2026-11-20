import { useRef, useState, type PointerEvent } from "react";
import type { CurvePoint } from "../bindings/CurvePoint";
import { Button, IconButton } from "./Button";
import { NumberInput } from "./Field";
import { Segmented } from "./Tabs";
import {
  channels,
  customCurvePath,
  identityCurve,
  type Serial,
} from "../color/grade";

export function CustomCurve({
  curves,
  histogram,
  disabled,
  commit,
}: {
  curves: Serial["curves"];
  histogram?: number[][];
  disabled: boolean;
  commit: (curves: Serial["curves"]) => void;
}) {
  const [channel, setChannel] = useState(0);
  const [selected, select] = useState(0);
  const [draft, setDraft] = useState<CurvePoint[] | null>(null);
  const drag = useRef<{
    index: number;
    points: CurvePoint[];
    id: number;
  } | null>(null);
  const points = draft ?? curves[channel]!;
  const index = Math.min(selected, points.length - 1);
  const point = points[index]!;
  const position = (e: PointerEvent<SVGSVGElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const limit = (v: number) =>
      Math.max(0, Math.min(1000, Math.round(v * 1000)));
    return {
      x: limit((e.clientX - rect.left) / rect.width),
      y: limit(1 - (e.clientY - rect.top) / rect.height),
    };
  };
  function save(next: CurvePoint[]) {
    const result: Serial["curves"] = [...curves];
    result[channel] = next;
    commit(result);
  }
  function moved(list: CurvePoint[], i: number, p: CurvePoint) {
    const x =
      i === 0
        ? 0
        : i === list.length - 1
          ? 1000
          : Math.max(list[i - 1]!.x + 1, Math.min(list[i + 1]!.x - 1, p.x));
    return list.map((old, j) => (j === i ? { ...p, x } : old));
  }
  function add(x: number, y: number) {
    if (points.length >= 32 || points.some((p) => p.x === x)) return;
    const next = [...points, { x, y }].sort((a, b) => a.x - b.x);
    select(next.findIndex((p) => p.x === x));
    save(next);
  }
  function bisect() {
    const gaps = points.slice(1).map((p, i) => p.x - points[i]!.x);
    const i = gaps.indexOf(Math.max(...gaps));
    const a = points[i]!,
      b = points[i + 1]!;
    add(Math.round((a.x + b.x) / 2), Math.round((a.y + b.y) / 2));
  }
  return (
    <div className="curve-editor" data-channel={channels[channel]}>
      <div className="curve-toolbar">
        <Segmented
          label="Curve channel"
          value={String(channel)}
          options={["Master", "R", "G", "B"].map((label, i) => ({
            value: String(i),
            label,
          }))}
          onChange={(v) => {
            setChannel(Number(v));
            select(0);
          }}
        />
        <IconButton
          icon="reset"
          label="Reset channel curve"
          disabled={disabled}
          onClick={() => save(identityCurve())}
        />
      </div>
      <svg
        className="curve-plot custom-plot"
        viewBox="0 0 1000 1000"
        preserveAspectRatio="none"
        role="img"
        aria-label={channels[channel] + " custom curve"}
        onPointerDown={(e) => {
          if (disabled || e.button !== 0 || drag.current) return;
          const p = position(e);
          const rect = e.currentTarget.getBoundingClientRect();
          const i = points.findIndex(
            (k) =>
              Math.hypot(
                ((p.x - k.x) * rect.width) / 1000,
                ((p.y - k.y) * rect.height) / 1000,
              ) < 12,
          );
          if (i < 0) {
            add(p.x, p.y);
            return;
          }
          select(i);
          drag.current = { index: i, points, id: e.pointerId };
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          const d = drag.current;
          if (d?.id === e.pointerId)
            setDraft(moved(d.points, d.index, position(e)));
        }}
        onPointerUp={(e) => {
          const d = drag.current;
          if (d?.id === e.pointerId && !disabled)
            save(moved(d.points, d.index, position(e)));
        }}
        onLostPointerCapture={() => {
          drag.current = null;
          setDraft(null);
        }}
      >
        {histogram?.map((bins, i) => (
          <path
            key={i}
            className="curve-histogram"
            data-channel={channels[i + 1]}
            d={
              "M0 1000 " +
              bins
                .map(
                  (v, j) =>
                    `L${(j * 1000) / (bins.length - 1)} ${1000 - (v * 1000) / 255}`,
                )
                .join(" ") +
              " L1000 1000 Z"
            }
          />
        ))}
        <path
          className="curve-grid"
          d="M250 0v1000M500 0v1000M750 0v1000M0 250h1000M0 500h1000M0 750h1000M0 1000L1000 0"
        />
        {channels.map((name, i) => (
          <path
            key={name}
            className={i === channel ? "curve-line" : "curve-other"}
            data-channel={name}
            d={customCurvePath(i === channel ? points : curves[i]!)}
          />
        ))}
        {points.map((p, i) => (
          <circle key={i} cx={p.x} cy={1000 - p.y} r={i === index ? 12 : 9} />
        ))}
      </svg>
      <div className="curve-toolbar">
        <Button
          size="small"
          disabled={disabled || points.length >= 32}
          onClick={bisect}
        >
          Add point
        </Button>
        <Button
          size="small"
          disabled={disabled || index === 0 || index === points.length - 1}
          onClick={() => {
            select(index - 1);
            save(points.filter((_, i) => i !== index));
          }}
        >
          Remove
        </Button>
      </div>
      <div className="color-values">
        <label>
          Point
          <NumberInput
            ariaLabel="Selected point"
            min={1}
            max={points.length}
            value={index + 1}
            step={1}
            onCommit={(n) => select(n - 1)}
          />
        </label>
        {(["x", "y"] as const).map((axis) => (
          <label key={axis}>
            {axis === "x" ? "Input" : "Output"}
            <NumberInput
              ariaLabel={"Curve " + axis}
              disabled={
                disabled ||
                (axis === "x" && (index === 0 || index === points.length - 1))
              }
              value={point[axis] / 1000}
              min={0}
              max={1}
              step={0.001}
              precision={3}
              onCommit={(n) =>
                save(
                  moved(points, index, {
                    ...point,
                    [axis]: Math.round(n * 1000),
                  }),
                )
              }
            />
          </label>
        ))}
      </div>
    </div>
  );
}
