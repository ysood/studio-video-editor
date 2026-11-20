import { videoAt } from "../playback/resolve";
import type { FrameState } from "../playback/exactFrame";
import type { Clip } from "../bindings/Clip";
import { ShotStrip, ordinal } from "./ShotStrip";
import { open } from "@tauri-apps/plugin-dialog";
import { Fragment, useCallback, useMemo, useState } from "react";
import type { ColorNode } from "../bindings/ColorNode";
import type { ColorOperation } from "../bindings/ColorOperation";
import { PictureViewer } from "../panels/ViewerPanel";
import { isBrowserPreview } from "../preview/mode";
import { useActiveSequence, useEditor } from "../store";
import { Button, EmptyState, Icon, IconButton, Menu, PlainButton } from "../ui";
import { neutral, newCurves, operationNames } from "./grade";
import { NodeInspector } from "./NodeInspector";
import "./color.css";

export function ColorWorkspace() {
  const sequence = useActiveSequence();
  const snapshot = useEditor((s) => s.snapshot);
  const selection = useEditor((s) => s.selection);
  const playhead = useEditor((s) => s.playhead);
  const playing = useEditor((s) => s.playing);
  const shots = useMemo(
    () =>
      sequence?.tracks
        .filter((t) => t.kind === "video")
        .flatMap((track) => track.clips.map((clip) => ({ track, clip })))
        .sort((a, b) => a.clip.start - b.clip.start) ?? [],
    [sequence],
  );
  const covers = (c: (typeof shots)[number]["clip"]) =>
    playhead >= c.start && playhead < c.start + c.duration;
  const shot =
    shots.find((s) => selection.includes(s.clip.id) && covers(s.clip)) ??
    (snapshot && sequence ? videoAt(snapshot.project, sequence, playhead) : null);
  const clip = shot?.clip;
  const nodes = clip?.colorNodes ?? [];
  const [selected, setSelected] = useState<{ clip: string; id: string } | null>(null);
  const index = Math.max(
    0,
    nodes.findIndex((n) => selected?.clip === clip?.id && n.id === selected?.id),
  );
  const node = nodes[index];
  const [clipboard, setClipboard] = useState<ColorNode[] | null>(null);
  const [frameState, setFrameState] = useState<FrameState>("source");
  const [before, setBefore] = useState<string | null>(null);
  const locked = !clip || !!shot?.track.locked;
  const { select, setPlayhead, setPlaying, edit, fail } = useEditor.getState();

  const chooseShot = useCallback(
    (shot: Clip) => {
      setPlaying(false);
      select([shot.id]);
      setPlayhead(shot.start);
      setBefore(null);
    },
    [select, setPlaying, setPlayhead],
  );
  async function write(next: ColorNode[], focus?: string) {
    if (!clip || locked) return;
    const report = await edit({ type: "SetClipColorNodes", clipId: clip.id, expected: nodes, nodes: next });
    if (report && focus) setSelected({ clip: clip.id, id: focus });
  }
  function update(next: ColorNode) {
    void write(nodes.map((n) => (n.id === next.id ? next : n)));
  }
  function insert(operation: ColorOperation, name = operationNames[operation.type], enabled = true) {
    const next = { id: crypto.randomUUID(), name, enabled, operation };
    const at = node ? index + 1 : 0;
    void write([...nodes.slice(0, at), next, ...nodes.slice(at)], next.id);
  }
  async function pickLut(replace: boolean) {
    try {
      const path = await open({
        title: "Choose a lookup table",
        multiple: false,
        filters: [{ name: "Lookup table", extensions: ["cube", "3dl"] }],
      });
      if (typeof path !== "string") return;
      const operation = { type: "lut", path } as const;
      if (replace && node) update({ ...node, operation });
      else insert(operation);
    } catch (error) {
      fail(error);
    }
  }
  function move(from: number, target: number) {
    const next = [...nodes];
    if (locked || from < 0 || from === target || target < 0 || target >= next.length) return;
    const [moved] = next.splice(from, 1);
    if (!moved) return;
    next.splice(target, 0, moved);
    void write(next, moved.id);
  }
  const cannotAdd = locked || nodes.length >= 64;
  const add = (
    <Menu
      trigger={
        <Button size="small" icon="plus" disabled={cannotAdd}>
          Add node
        </Button>
      }
      entries={[
        {
          label: "Color wheels",
          onSelect: () =>
            insert({
              type: "balance",
              shadows: { hue: 0, strength: 0 },
              midtones: { hue: 0, strength: 0 },
              highlights: { hue: 0, strength: 0 },
            }),
        },
        { label: "Primaries", onSelect: () => insert({ type: "correction", grade: neutral }) },
        { label: "RGB curves", onSelect: () => insert(newCurves()) },
        { label: "Lookup table…", onSelect: () => void pickLut(false) },
      ]}
    />
  );
  return (
    <main className="color-page" data-surface="panel" aria-label="Color workspace">
      <div className="color-top">
        <section className="color-view">
          <header className="color-heading">
            <h2>Viewer</h2>
            <Button
              size="small"
              variant="ghost"
              aria-pressed={!!clip && before === clip.id}
              disabled={!nodes.length || playing}
              onClick={() => setBefore(before === clip?.id ? null : (clip?.id ?? null))}
            >
              Before grade
            </Button>
          </header>
          <div className="color-picture">
            <PictureViewer grading onFrameState={setFrameState} bypassClip={before === clip?.id ? before : null} />
          </div>
        </section>
        <section className="color-inspector" aria-label="Node settings">
          {node && clip ? (
            <NodeInspector
              key={clip.id + node.id}
              node={node}
              disabled={locked}
              update={update}
              chooseLut={() => void pickLut(true)}
            />
          ) : (
            <EmptyState action={clip && !locked ? add : undefined}>
              {clip ? "Add a node to start grading this shot." : "Select a shot to inspect its grade."}
            </EmptyState>
          )}
        </section>
      </div>
      <ShotStrip
        shots={shots}
        sequence={sequence}
        snapshot={snapshot}
        active={clip?.id}
        onChoose={chooseShot}
      />
      <section className="color-graph" aria-label="Serial nodes">
        <header className="color-heading">
          <h2>Nodes</h2>
          <span className="truncate">{clip?.name}</span>
          <div className="color-tools">
            {add}
            <Menu
              trigger={<IconButton icon="more" label="Grade actions" />}
              entries={[
                {
                  label: "Duplicate node",
                  disabled: cannotAdd || !node,
                  onSelect: () => node && insert(node.operation, node.name, node.enabled),
                },
                {
                  label: "Move earlier",
                  disabled: locked || index === 0,
                  onSelect: () => move(index, index - 1),
                },
                {
                  label: "Move later",
                  disabled: locked || index >= nodes.length - 1,
                  onSelect: () => move(index, index + 1),
                },
                {
                  label: "Delete node",
                  disabled: locked || !node,
                  onSelect: () => void write(nodes.filter((n) => n.id !== node?.id)),
                },
                { type: "separator" },
                { label: "Copy grade", disabled: !nodes.length, onSelect: () => setClipboard(nodes) },
                {
                  label: "Paste grade",
                  disabled: locked || !clipboard,
                  onSelect: () =>
                    clipboard && void write(clipboard.map((n) => ({ ...n, id: crypto.randomUUID() }))),
                },
              ]}
            />
          </div>
        </header>
        <div className="color-chain">
          {clip && (
            <>
              <span>Input</span>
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
                      e.dataTransfer.setData("application/x-studio-color-node", clip.id + "/" + n.id);
                      e.dataTransfer.effectAllowed = "move";
                    }}
                    onDragOver={(e) => {
                      if (!locked && e.dataTransfer.types.includes("application/x-studio-color-node"))
                        e.preventDefault();
                    }}
                    onDrop={(e) => {
                      const data = e.dataTransfer.getData("application/x-studio-color-node");
                      const from = nodes.findIndex((other) => clip.id + "/" + other.id === data);
                      if (from >= 0) {
                        e.preventDefault();
                        move(from, i);
                      }
                    }}
                    onClick={() => setSelected({ clip: clip.id, id: n.id })}
                  >
                    <span className="color-node-meta">
                      {ordinal(i)}
                      <Icon name={n.enabled ? "eye" : "eyeOff"} />
                    </span>
                    <strong className="truncate">{n.name}</strong>
                    <small>
                      {!n.enabled
                        ? "Bypassed"
                        : n.name !== operationNames[n.operation.type]
                          ? operationNames[n.operation.type]
                          : "Serial"}
                    </small>
                  </PlainButton>
                  <i />
                </Fragment>
              ))}
              <span>Output</span>
            </>
          )}
        </div>
        <footer>
          {isBrowserPreview
            ? "Browser preview · approximate color"
            : playing
              ? "Playback · pause to see the rendered grade"
              : {source:"Source preview", rendering:"Rendering frame…", unavailable:"Graded preview unavailable",graded:before === clip?.id ? "Before grade" : "Rendered frame"}[frameState]}
        </footer>
      </section>
    </main>
  );
}
