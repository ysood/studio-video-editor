import { useEffect, useRef, useState } from "react";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import { Select } from "./Field";

export function VideoScopes({ data }: { data: ScopeTrace | null }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [mode, setMode] = useState("parade");
  useEffect(() => {
    const el = canvas.current;
    if (!el || !data) return;
    const context = el.getContext("2d");
    if (!context) return;
    const fields = mode === "parade" ? [0, 1, 2] : [3];
    const size = data.size;
    el.width = size * fields.length;
    el.height = size;
    const image = context.createImageData(el.width, size);
    fields.forEach((field, i) => {
      const values = data.traces[field]!;
      values.forEach((v, j) => {
        const row = Math.floor(j / size),
          x = j % size;
        const k = (row * el.width + i * size + x) * 4;
        image.data[k] = field === 0 || field === 3 ? v : 0;
        image.data[k + 1] = field === 1 || field === 3 ? v : 0;
        image.data[k + 2] = field === 2 || field === 3 ? v : 0;
        image.data[k + 3] = v ? 255 : 0;
      });
    });
    context.putImageData(image, 0, 0);
  }, [data, mode]);
  return (
    <section className="scope-panel" aria-label="Output video scopes">
      {/* Compact, as a field in a panel's header is everywhere else. */}
      <header className="rows-compact">
        <h2>Scopes</h2>
        <Select
          ariaLabel="Scope display"
          value={mode}
          options={[
            { value: "parade", label: "RGB parade" },
            { value: "waveform", label: "Luma waveform" },
          ]}
          onChange={setMode}
        />
      </header>
      <div className="scope-body">
        <div className="scope-scale">
          <span>1023</span>
          <span>512</span>
          <span>0</span>
        </div>
        <div className="scope-display">
          {data ? (
            <canvas
              ref={canvas}
              aria-label={mode + " normalized 10-bit display signal"}
            />
          ) : (
            <span>Awaiting graded frame</span>
          )}
        </div>
      </div>
    </section>
  );
}
