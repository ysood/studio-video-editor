import { useRef } from "react";
import { timecode } from "../format";
import { Button, IconButton, PanelToolbar, Spacer } from "../ui";
import { addKey, removeKey } from "./dispatch";
import { hasKeyAt } from "./edits";
import { useSession } from "./session";
import { frameAtFraction, fractionOf, keyFramesIn, nextKey, previousKey } from "./timing";
import { nodeById } from "./outline";

/**
 * Under the viewport: play, where the clip is, a bar that covers exactly the clip's
 * range with the selected node's keys on it, and the buttons that make and remove them.
 *
 * The clip owns time. The bar cannot be pulled past the clip, a key cannot be put
 * outside it, and nothing here lengthens the layer: that is the timeline's, and the
 * strip says so.
 */
export function TimeStrip() {
  const { open, rate, range, frame, offset, locked, selectedId, playing, togglePlay, seek } = useSession();
  const { clip, scene } = open;
  const node = nodeById(scene.nodes, selectedId);
  const keys = node ? keyFramesIn(node.keyframes, range) : [];
  const onKey = node ? hasKeyAt(node, frame) : false;
  const before = previousKey(keys, frame);
  const after = nextKey(keys, frame);
  return (
    <div className="scene-strip">
      <Scrub />
      <PanelToolbar placement="bottom">
        <IconButton
          icon={playing ? "pause" : "play"}
          shape="round"
          label={playing ? "Pause (Space)" : "Play (Space)"}
          onClick={togglePlay}
        />
        <span className="scene-readout numeric" aria-label="Frame in the layer">
          {timecode(offset, rate)}
        </span>
        <span className="scene-readout-faint numeric">Frame {frame - range.start + 1}</span>
        <IconButton
          icon="stepBack"
          label="Previous key"
          disabled={before === null}
          onClick={() => before !== null && seek(before)}
        />
        <IconButton icon="stepForward" label="Next key" disabled={after === null} onClick={() => after !== null && seek(after)} />
        <Button
          icon="keyframe"
          disabled={locked || !node || onKey}
          onClick={() => node && void addKey(scene.id, node.id, frame)}
        >
          Key
        </Button>
        <Button
          disabled={locked || !node || !onKey}
          onClick={() => node && void removeKey(scene.id, node.id, frame)}
        >
          Remove key
        </Button>
        <Spacer />
        <span className="scene-length" title="How long the layer is is set on the timeline: trim the clip there.">
          Length <span className="numeric">{timecode(clip.duration, rate)}</span>, set on the timeline
        </span>
      </PanelToolbar>
    </div>
  );
}

/** The bar: the clip's whole range, the selected node's keys, and the playhead on it. */
function Scrub() {
  const { open, range, frame, selectedId, seek } = useSession();
  const { scene } = open;
  const node = nodeById(scene.nodes, selectedId);
  const keys = node ? keyFramesIn(node.keyframes, range) : [];
  const bar = useRef<HTMLDivElement>(null);

  const at = (clientX: number) => {
    const box = bar.current?.getBoundingClientRect();
    if (!box || box.width === 0) return;
    seek(frameAtFraction((clientX - box.left) / box.width, range));
  };

  return (
    <div
      ref={bar}
      className="scene-scrub"
      role="slider"
      tabIndex={0}
      aria-label="Scrub the layer"
      aria-valuemin={range.start}
      aria-valuemax={range.end}
      aria-valuenow={frame}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        at(e.clientX);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && at(e.clientX)}
    >
      <span className="scene-scrub-rail" />
      {keys.map((key) => (
        <button
          key={key}
          type="button"
          className="scene-key"
          data-on={key === frame || undefined}
          style={{ left: `${fractionOf(key, range) * 100}%` }}
          aria-label={`Key at frame ${key - range.start + 1}`}
          // The bar's own press would put the playhead under the pointer, a hair off the key.
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => seek(key)}
        />
      ))}
      <span className="scene-playhead" style={{ left: `${fractionOf(frame, range) * 100}%` }} />
    </div>
  );
}
