import { Fragment, useCallback, useRef, type ReactNode } from "react";
import type { Clip } from "../bindings/Clip";
import type { NodeThumbs } from "../bindings/NodeThumbs";
import { useShortcut } from "../keyboard";
import { Button, IconButton, Menu, PlainButton } from "../ui";
import { emptyLut, passThrough } from "./chain";
import { neutral, newCurves, newSerial, operationNames } from "./grade";
import { Picture } from "./Picture";
import { ordinal } from "./ShotStrip";
import type { Chain } from "./useChain";

/** What a node being dragged to a new place carries. */
const DRAGGED = "application/x-studio-color-node";

/**
 * A clip's nodes in order, from what it was shot in to the output: each its name, a
 * picture of the clip after it, and its number and kind, as a node is in DaVinci
 * Resolve. With the menus that add to and rearrange the chain. It draws a chain and
 * calls it; everything it does to a grade is the chain's to do (useChain.ts).
 */
export function NodeGraph({
  chain,
  clip,
  managed,
  sourceLabel,
  thumbs,
  children,
}: {
  chain: Chain;
  clip: Clip | undefined;
  /** Whether the sequence is graded with colour nodes, or its older colour effects. */
  managed: boolean;
  /** What the clip was shot in, at the start of the graph. */
  sourceLabel: string;
  thumbs: { clip: string; data: NodeThumbs } | null;
  /** What the picture is showing, said under the graph. */
  children?: ReactNode;
}) {
  const { nodes, node, index, locked } = chain;
  const cannotAdd = locked || chain.full;
  return (
    <section className="color-graph" aria-label="Serial nodes">
      <header className="color-heading">
        <h2>Nodes</h2>
        <div className="color-tools">
          <Menu
            trigger={
              <Button size="small" icon="plus" disabled={cannotAdd}>
                Add node
              </Button>
            }
            entries={
              managed
                ? [
                    { label: "Serial", onSelect: () => chain.insert(newSerial()) },
                    // A LUT node goes in at once; its file is chosen in the inspector.
                    { label: "LUT", onSelect: () => chain.insert(emptyLut()) },
                    // Starts from what the numbers are where it goes, and changes
                    // nothing until its output is chosen in the inspector.
                    { label: "CST", onSelect: () => chain.insert(passThrough(chain.arriving)) },
                  ]
                : [
                    {
                      label: "Color wheels",
                      onSelect: () =>
                        chain.insert({
                          type: "balance",
                          shadows: { hue: 0, strength: 0 },
                          midtones: { hue: 0, strength: 0 },
                          highlights: { hue: 0, strength: 0 },
                        }),
                    },
                    { label: "Primaries", onSelect: () => chain.insert({ type: "correction", grade: neutral }) },
                    { label: "RGB curves", onSelect: () => chain.insert(newCurves()) },
                    { label: "Lookup table…", onSelect: () => void chain.chooseLut(false) },
                  ]
            }
          />
          <Menu
            trigger={<IconButton icon="more" label="Grade actions" />}
            entries={[
              { label: "Duplicate node", disabled: cannotAdd || !node, onSelect: chain.duplicate },
              { label: "Move earlier", disabled: locked || index === 0, onSelect: () => chain.move(index, index - 1) },
              {
                label: "Move later",
                disabled: locked || index >= nodes.length - 1,
                onSelect: () => chain.move(index, index + 1),
              },
              { label: "Delete node", disabled: locked || !node, onSelect: chain.remove },
              { type: "separator" },
              { label: "Copy grade", disabled: !nodes.length, onSelect: chain.copy },
              { label: "Paste grade", disabled: locked || !chain.canPaste, onSelect: chain.paste },
            ]}
          />
        </div>
      </header>
      <div className="color-chain">
        {clip && (
          <>
            {/* What the file was shot in, where its camera says: a label, not a
                setting. The clip's first colour space transform is what reads it. */}
            <span className="grade-target">{sourceLabel}</span>
            <i />
            {nodes.map((n, i) => (
              <Fragment key={n.id}>
                <PlainButton
                  className="color-node"
                  aria-pressed={node?.id === n.id}
                  data-bypass={!n.enabled}
                  data-kind={n.operation.type}
                  draggable={!locked}
                  onDragStart={(e) => {
                    e.dataTransfer.setData(DRAGGED, clip.id + "/" + n.id);
                    e.dataTransfer.effectAllowed = "move";
                  }}
                  onDragOver={(e) => {
                    if (!locked && e.dataTransfer.types.includes(DRAGGED)) e.preventDefault();
                  }}
                  onDrop={(e) => {
                    const data = e.dataTransfer.getData(DRAGGED);
                    const from = nodes.findIndex((other) => clip.id + "/" + other.id === data);
                    if (from >= 0) {
                      e.preventDefault();
                      chain.move(from, i);
                    }
                  }}
                  onClick={() => chain.select(n.id)}
                >
                  {/* Named above its picture and numbered below it. A node switched
                      off is dimmed and says no more. */}
                  <strong className="truncate">{n.name}</strong>
                  <Picture
                    className="color-node-picture"
                    picture={thumbs?.clip === clip.id ? thumbs.data.pictures[i] : undefined}
                    width={thumbs?.data.width ?? 128}
                    height={thumbs?.data.height ?? 64}
                  />
                  <span className="color-node-meta">
                    {ordinal(i)}
                    <small>{operationNames[n.operation.type]}</small>
                  </span>
                </PlainButton>
                <i />
              </Fragment>
            ))}
            <span className="grade-target">Output</span>
          </>
        )}
      </div>
      <footer>{children}</footer>
    </section>
  );
}

/**
 * DaVinci Resolve's keys for nodes: Option-S adds a serial node after the selected one
 * and Shift-S before it, Command-D switches the selected node on or off, and Delete
 * removes it. By the key's position where a modifier changes its character.
 */
export function useNodeKeys(chain: Chain, enabled: boolean) {
  const keys = useRef<(event: KeyboardEvent) => boolean>(() => false);
  keys.current = (event) => {
    if (!enabled || chain.locked) return false;
    const mod = event.metaKey || event.ctrlKey;
    if (event.code === "KeyS" && !mod && (event.altKey || event.shiftKey)) {
      chain.addSerial(event.altKey ? "after" : "before");
      return true;
    }
    if (!chain.node) return false;
    if (event.code === "KeyD" && mod && !event.shiftKey && !event.altKey) {
      chain.toggle();
      return true;
    }
    if ((event.key === "Delete" || event.key === "Backspace") && !mod) {
      chain.remove();
      return true;
    }
    return false;
  };
  useShortcut(useCallback((event: KeyboardEvent) => keys.current(event), []));
}
