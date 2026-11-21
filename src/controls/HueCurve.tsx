import { IconButton } from "../ui";
import "./color-controls.css";
import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { CurvePoint } from "../bindings/CurvePoint";

/** The middle of the plot: a point there changes nothing. */
const NEUTRAL = 500;
/** How far either side of a first point its neutral anchors go, as Lumetri places them. */
const ANCHOR = 125;
/** The most points a curve keeps, as the document allows. */
const MOST = 16;

/**
 * Where the hues fall along OpenColorIO's hue axis, which the curves are stored in:
 * red a sixth of the way round, then yellow, green, cyan, blue, and magenta at both
 * ends. The strip under a hue curve is drawn from these so it lines up with what moves.
 */
const hueStops = ["magenta", "red", "yellow", "green", "cyan", "blue", "magenta"] as const;

export type CurveAxis = "hue" | "luma" | "saturation";

/**
 * One of Lumetri's hue and saturation curves: a flat line that changes nothing, bent
 * by points. Across is hue, luma or saturation; up is more or less of what the curve
 * changes, the middle changing nothing. Around the hue circle the curve wraps.
 *
 * Hand-written because shadcn/ui has no curve editor; the RGB curve beside it is too.
 * The plot takes focus, and Delete removes the selected point.
 */
export function HueCurve({
  label,
  axis,
  points,
  disabled,
  commit,
}: {
  label: string;
  axis: CurveAxis;
  points: CurvePoint[];
  disabled: boolean;
  commit: (points: CurvePoint[]) => void;
}) {
  const periodic = axis === "hue";
  const [selected, select] = useState<number | null>(null);
  const [draft, setDraft] = useState<CurvePoint[] | null>(null);
  const drag = useRef<{ index: number; points: CurvePoint[]; id: number } | null>(null);
  const shown = draft ?? points;

  const position = (e: PointerEvent<SVGSVGElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const limit = (v: number) => Math.max(0, Math.min(1000, Math.round(v * 1000)));
    return {
      x: limit((e.clientX - rect.left) / rect.width),
      y: limit(1 - (e.clientY - rect.top) / rect.height),
    };
  };
  const sorted = (list: CurvePoint[]) => [...list].sort((a, b) => a.x - b.x);
  // A point moves up and down freely, and across only as far as its neighbours.
  function moved(list: CurvePoint[], i: number, p: CurvePoint) {
    const before = list[i - 1]?.x ?? -1;
    const after = list[i + 1]?.x ?? 1001;
    const x = Math.max(before + 1, Math.min(after - 1, p.x));
    return list.map((old, j) => (j === i ? { x, y: p.y } : old));
  }
  // The curve with a new point in it at the middle, and where it landed. A first
  // point brings neutral anchors either side, so a bend stays where it is put instead
  // of tilting the whole line, as Lumetri places them.
  function withPoint(x: number): { next: CurvePoint[]; index: number } | null {
    if (shown.length >= MOST - 2 || shown.some((p) => p.x === x)) return null;
    const anchors =
      shown.length === 0
        ? [x - ANCHOR, x + ANCHOR]
            .map((v) => (periodic ? (v + 1000) % 1000 : v))
            .filter((v) => v >= 0 && v <= 1000 && v !== x)
            .map((v) => ({ x: v, y: NEUTRAL }))
        : [];
    const next = sorted([...shown, ...anchors, { x, y: NEUTRAL }]);
    return { next, index: next.findIndex((p) => p.x === x) };
  }
  function remove(i: number) {
    const next = shown.filter((_, j) => j !== i);
    // Fewer than two points is no curve; what is left is the flat line.
    commit(next.length < 2 ? [] : next);
    select(null);
  }

  return (
    <div className="hue-curve" data-axis={axis}>
      <div className="curve-toolbar">
        <span className="hue-curve-label">{label}</span>
        <IconButton
          icon="reset"
          label={"Reset " + label}
          disabled={disabled || points.length === 0}
          onClick={() => {
            select(null);
            commit([]);
          }}
        />
      </div>
      <svg
        className="curve-plot hue-curve-plot"
        viewBox="0 0 1000 1000"
        preserveAspectRatio="none"
        role="img"
        tabIndex={disabled ? -1 : 0}
        aria-label={`${label} curve, ${points.length} points`}
        onKeyDown={(e: KeyboardEvent<SVGSVGElement>) => {
          if (disabled || selected === null) return;
          if (e.key === "Delete" || e.key === "Backspace") {
            e.preventDefault();
            remove(selected);
          }
        }}
        onPointerDown={(e) => {
          if (disabled || e.button !== 0 || drag.current) return;
          const p = position(e);
          const rect = e.currentTarget.getBoundingClientRect();
          let i = shown.findIndex(
            (k) => Math.hypot(((p.x - k.x) * rect.width) / 1000, ((p.y - k.y) * rect.height) / 1000) < 12,
          );
          let list = shown;
          if (i < 0) {
            const added = withPoint(p.x);
            if (!added) return;
            commit(added.next);
            ({ next: list, index: i } = added);
          }
          select(i);
          drag.current = { index: i, points: list, id: e.pointerId };
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          const d = drag.current;
          if (d?.id === e.pointerId) setDraft(moved(d.points, d.index, position(e)));
        }}
        onPointerUp={(e) => {
          const d = drag.current;
          if (d?.id === e.pointerId && !disabled) commit(moved(d.points, d.index, position(e)));
        }}
        onLostPointerCapture={() => {
          drag.current = null;
          setDraft(null);
        }}
        onDoubleClick={(e) => {
          if (disabled) return;
          const p = position(e as unknown as PointerEvent<SVGSVGElement>);
          const rect = e.currentTarget.getBoundingClientRect();
          const i = shown.findIndex(
            (k) => Math.hypot(((p.x - k.x) * rect.width) / 1000, ((p.y - k.y) * rect.height) / 1000) < 12,
          );
          if (i >= 0) remove(i);
        }}
      >
        <defs>
          <linearGradient id={`hue-curve-strip-${axis}`} x1="0" x2="1" y1="0" y2="0">
            {axis === "hue" ? (
              hueStops.map((name, i) => (
                <stop key={i} offset={i / (hueStops.length - 1)} className={`hue-stop hue-stop-${name}`} />
              ))
            ) : (
              <>
                <stop offset={0} className={`hue-stop hue-stop-${axis}-low`} />
                <stop offset={1} className={`hue-stop hue-stop-${axis}-high`} />
              </>
            )}
          </linearGradient>
        </defs>
        <rect className="hue-curve-strip" x={0} y={940} width={1000} height={60} fill={`url(#hue-curve-strip-${axis})`} />
        <path className="curve-grid" d="M250 0v1000M500 0v1000M750 0v1000M0 250h1000M0 750h1000" />
        <path className="hue-curve-neutral" d="M0 500H1000" />
        <path className="curve-line" d={curvePath(shown, periodic)} />
        {shown.map((p, i) => (
          <circle key={i} cx={p.x} cy={1000 - p.y} r={i === selected ? 12 : 9} />
        ))}
      </svg>
    </div>
  );
}

/**
 * The curve as drawn: a Catmull-Rom spline through the points, flat at the middle
 * with none, and wrapping round for hue. It shows the shape; the worker's
 * OpenColorIO spline is what grades, and between points the two differ by a little.
 */
function curvePath(points: CurvePoint[], periodic: boolean): string {
  if (points.length === 0) return "M0 500H1000";
  const list = periodic
    ? [...points.slice(-2).map((p) => ({ x: p.x - 1000, y: p.y })), ...points, ...points.slice(0, 2).map((p) => ({ x: p.x + 1000, y: p.y }))]
    : [{ x: 0, y: points[0]!.y }, ...points, { x: 1000, y: points[points.length - 1]!.y }];
  const at = (i: number) => list[Math.max(0, Math.min(list.length - 1, i))]!;
  let d = `M${list[0]!.x} ${1000 - list[0]!.y}`;
  for (let i = 0; i < list.length - 1; i += 1) {
    const [p0, p1, p2, p3] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    const c1 = { x: p1.x + (p2.x - p0.x) / 6, y: p1.y + (p2.y - p0.y) / 6 };
    const c2 = { x: p2.x - (p3.x - p1.x) / 6, y: p2.y - (p3.y - p1.y) / 6 };
    d += ` C${c1.x} ${1000 - c1.y} ${c2.x} ${1000 - c2.y} ${p2.x} ${1000 - p2.y}`;
  }
  return d;
}
