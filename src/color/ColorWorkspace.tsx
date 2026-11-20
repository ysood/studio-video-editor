import { VideoScopes } from "../ui/VideoScopes";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import { ipc } from "../ipc";
import type { LutSpace } from "../bindings/LutSpace";
import { Slider } from "../ui/Field";
import type { InputProfile } from "../bindings/InputProfile";
import { videoAt } from "../playback/resolve";
import { clearExactFrame, type FrameState } from "../playback/exactFrame";
import { playsGraded } from "../playback/nativeViewer";
import type { Clip } from "../bindings/Clip";
import { ShotStrip, ordinal } from "./ShotStrip";
import { open } from "@tauri-apps/plugin-dialog";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ColorNode } from "../bindings/ColorNode";
import type { ColorOperation } from "../bindings/ColorOperation";
import { PictureViewer } from "../panels/ViewerPanel";
import { isBrowserPreview } from "../preview/mode";
import { useActiveSequence, useEditor } from "../store";
import {
  Button,
  EmptyState,
  Icon,
  IconButton,
  Menu,
  PlainButton,
  Select,
} from "../ui";
import {
  cameraProfiles,
  newSerial,
  neutral,
  newCurves,
  operationNames,
} from "./grade";
import { NodeInspector } from "./NodeInspector";
import "./color.css";

export function ColorWorkspace() {
  const sequence = useActiveSequence();
  const snapshot = useEditor((s) => s.snapshot);
  const selection = useEditor((s) => s.selection);
  const playhead = useEditor((s) => s.playhead);
  const reviewState = useEditor((s) => s.reviewState);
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
    (snapshot && sequence
      ? videoAt(snapshot.project, sequence, playhead)
      : null);
  const clip = shot?.clip;
  const nodes = clip?.colorNodes ?? [];
  const [selected, setSelected] = useState<{ clip: string; id: string } | null>(
    null,
  );
  const selectedIndex = nodes.findIndex(
    (n) => selected?.clip === clip?.id && n.id === selected?.id,
  );
  const index =
    selectedIndex >= 0
      ? selectedIndex
      : Math.max(
          0,
          nodes.findIndex((n) => n.operation.type === "serial"),
        );
  const node = nodes[index];
  const [clipboard, setClipboard] = useState<ColorNode[] | null>(null);
  const [frameState, setFrameState] = useState<FrameState>("source");
  const [scope, setScope] = useState<ScopeTrace | null>(null);
  const [before, setBefore] = useState<string | null>(null);
  const locked = !clip || !!shot?.track.locked || playing;
  const managed = !!sequence?.managedColor;
  const media = snapshot?.project.media.find(
    (asset) => asset.id === clip?.source.mediaId,
  );
  const tags = media?.video?.color;
  const automatic =
    tags?.primaries === "bt709" && tags?.transfer === "bt709"
      ? "Detected · Rec. 709"
      : tags?.primaries === "bt709" && tags?.transfer === "srgb"
        ? "Detected · sRGB"
        : tags?.transfer || tags?.primaries
          ? "Choose an input profile"
          : media?.kind === "image"
            ? "Assumed · sRGB"
            : "Assumed · Rec. 709";
  const { select, setPlayhead, setPlaying, edit, fail } = useEditor.getState();

  const previousConversion = nodes
    .slice(0, index)
    .reverse()
    .find((n) => n.enabled && n.operation.type === "conversion");
  const sourceProfile =
    tags?.inputOverride ??
    (tags?.transfer === "srgb" || media?.kind === "image"
      ? "srgbGraphic"
      : automatic.includes("Rec. 709")
        ? "finishedRec709"
        : null);
  const upstream: LutSpace | null =
    previousConversion?.operation.type === "conversion"
      ? previousConversion.operation.output
      : index === 0
        ? sourceProfile
        : nodes.slice(0, index).some((n) => n.enabled)
          ? "acesCct"
          : sourceProfile;
  const end =
    sequence?.tracks.reduce(
      (last, track) =>
        track.clips.reduce((n, c) => Math.max(n, c.start + c.duration), last),
      0,
    ) ?? 0;
  useEffect(
    () => () => {
      useEditor.setState({ scrubbing: false });
    },
    [],
  );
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
    const report = await edit({
      type: "SetClipColorNodes",
      clipId: clip.id,
      expected: nodes,
      nodes: next,
    });
    if (report && focus) setSelected({ clip: clip.id, id: focus });
  }
  const drafting = useRef<{ busy: boolean; next: ColorNode[] | null }>({ busy: false, next: null });
  function update(next: ColorNode) {
    // The value is set: a drag position still waiting to be shown would be shown after
    // it, and could be a different value (a double click puts a slider back, past
    // where the drag left it).
    drafting.current.next = null;
    void write(nodes.map((n) => (n.id === next.id ? next : n)));
  }
  // A grade being dragged is shown on the player from a table of its own, one at a
  // time and always the latest: a table takes a fifth of a second, a drag reports
  // far more often than that, and the ones in between are not worth making.
  function preview(next: ColorNode) {
    if (!sequence || !clip || isBrowserPreview || !playsGraded(sequence)) return;
    const draft = drafting.current;
    if (!draft.busy && !draft.next) clearExactFrame();
    draft.next = nodes.map((n) => (n.id === next.id ? next : n));
    const [sequenceId, clipId] = [sequence.id, clip.id];
    const pump = async () => {
      if (draft.busy || !draft.next) return;
      draft.busy = true;
      const wanted = draft.next;
      draft.next = null;
      await ipc.viewerDraftTable(sequenceId, clipId, wanted).catch(() => {});
      draft.busy = false;
      void pump();
    };
    void pump();
  }
  function insert(
    operation: ColorOperation,
    name = operationNames[operation.type],
    enabled = true,
  ) {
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
      if (replace && node?.operation.type === "serial") {
        const op = node.operation;
        const look = {
          path,
          input: op.look?.input ?? "acesCct",
          output: op.look?.output ?? "acesCct",
          sha256: await ipc.lutDigest(path),
        };
        update({ ...node, operation: { ...op, look } });
      } else if (replace && node) {
        update({ ...node, operation: { type: "lut", path } });
      } else {
        insert({ type: "lut", path });
      }
    } catch (error) {
      fail(error);
    }
  }
  function move(from: number, target: number) {
    const next = [...nodes];
    if (
      locked ||
      from < 0 ||
      from === target ||
      target < 0 ||
      target >= next.length
    )
      return;
    const [moved] = next.splice(from, 1);
    if (!moved) return;
    next.splice(target, 0, moved);
    void write(next, moved.id);
  }
  async function setupChain() {
    if (!sequence || !clip || locked || nodes.length) return;
    if (
      !managed &&
      !(await edit({
        type: "SetSequenceColor",
        sequenceId: sequence.id,
        configuration: "aces20Rec709V1",
      }))
    )
      return;
    const make = (name: string, operation: ColorOperation) => ({
      id: crypto.randomUUID(),
      name,
      enabled: true,
      operation,
    });
    const corrector = make("Primary balance", newSerial());
    await write(
      [
        make("Input conversion", {
          type: "conversion",
          input: null,
          output: "acesCct",
        }),
        corrector,
        make("Output conversion", {
          type: "conversion",
          input: null,
          output: "finishedRec709",
        }),
      ],
      corrector.id,
    );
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
        ...(managed
          ? [
              {
                label: "Serial corrector",
                onSelect: () => insert(newSerial()),
              },
              {
                label: "Color space conversion",
                onSelect: () =>
                  insert({
                    type: "conversion",
                    input: null,
                    output: "acesCct",
                  }),
              },
              ...(nodes.length
                ? []
                : [{ label: "Input → Serial → Output", onSelect: setupChain }]),
            ]
          : [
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
              {
                label: "Primaries",
                onSelect: () => insert({ type: "correction", grade: neutral }),
              },
              { label: "RGB curves", onSelect: () => insert(newCurves()) },
              { label: "Lookup table…", onSelect: () => void pickLut(false) },
            ]),
      ]}
    />
  );
  return (
    <main
      className="color-page"
      data-surface="panel"
      aria-label="Color workspace"
    >
      <div className="color-top">
        <section className="color-view">
          <header className="color-heading">
            <h2>Viewer</h2>
            <Button
              size="small"
              variant="ghost"
              aria-pressed={!!clip && before === clip.id}
              disabled={!nodes.length || playing}
              onClick={() =>
                setBefore(before === clip?.id ? null : (clip?.id ?? null))
              }
            >
              Before grade
            </Button>
          </header>
          <div className="color-picture">
            <PictureViewer
              grading
              onScopes={setScope}
              onFrameState={setFrameState}
              bypassClip={before === clip?.id ? before : null}
            />
          </div>
          {end > 1 && (
            <div
              className="grade-scrub"
              onPointerDownCapture={() =>
                useEditor.setState({ playing: false, scrubbing: true })
              }
              onPointerUpCapture={() =>
                useEditor.setState({ scrubbing: false })
              }
              onPointerCancel={() => useEditor.setState({ scrubbing: false })}
              onLostPointerCapture={() =>
                useEditor.setState({ scrubbing: false })
              }
            >
              <Slider
                ariaLabel="Scrub grading timeline"
                min={0}
                max={end - 1}
                step={1}
                value={playhead}
                onChange={(frame) => {
                  setPlaying(false);
                  setPlayhead(frame);
                }}
              />
            </div>
          )}
        </section>
        <section className="color-inspector" aria-label="Node settings">
          {node && clip ? (
            <NodeInspector
              histogram={scope?.histograms[clip.id + "/" + node.id]}
              key={clip.id + node.id}
              upstream={upstream}
              node={node}
              disabled={locked}
              update={update}
              preview={preview}
              chooseLut={() => void pickLut(true)}
            />
          ) : (
            <EmptyState
              action={
                clip && !locked ? (
                  <Button icon="plus" onClick={() => void setupChain()}>
                    Set up managed grade
                  </Button>
                ) : undefined
              }
            >
              {clip
                ? "Add a node to start grading this shot."
                : "Select a shot to inspect its grade."}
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
      <div className="grade-bottom" data-managed={managed}>
        <section className="color-graph" aria-label="Serial nodes">
          <header className="color-heading">
            <h2>Nodes</h2>
            {sequence && (
              <div className="grade-mode">
                <Select
                  ariaLabel="Sequence color pipeline"
                  disabled={playing || isBrowserPreview}
                  value={managed ? "managed" : "legacy"}
                  options={[
                    { value: "legacy", label: "Legacy color" },
                    { value: "managed", label: "ACES 2 · Rec. 709 SDR" },
                  ]}
                  onChange={(mode) =>
                    void edit({
                      type: "SetSequenceColor",
                      sequenceId: sequence.id,
                      configuration:
                        mode === "managed" ? "aces20Rec709V1" : null,
                    })
                  }
                />
              </div>
            )}
            <span className="truncate">{clip?.name}</span>
            <div className="color-tools">
              {add}
              <Menu
                trigger={<IconButton icon="more" label="Grade actions" />}
                entries={[
                  {
                    label: "Duplicate node",
                    disabled: cannotAdd || !node,
                    onSelect: () =>
                      node && insert(node.operation, node.name, node.enabled),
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
                    onSelect: () =>
                      void write(nodes.filter((n) => n.id !== node?.id)),
                  },
                  { type: "separator" },
                  {
                    label: "Copy grade",
                    disabled: !nodes.length,
                    onSelect: () => setClipboard(nodes),
                  },
                  {
                    label: "Paste grade",
                    disabled: locked || !clipboard,
                    onSelect: () =>
                      clipboard &&
                      void write(
                        clipboard.map((n) => ({
                          ...n,
                          id: crypto.randomUUID(),
                        })),
                      ),
                  },
                ]}
              />
            </div>
          </header>
          <div className="color-chain">
            {clip && (
              <>
                {managed && media ? (
                  <div className="grade-source">
                    <Select
                      ariaLabel="Source input color profile"
                      disabled={locked}
                      options={[
                        { value: "auto", label: automatic },
                        ...cameraProfiles,
                      ]}
                      value={tags?.inputOverride ?? "auto"}
                      onChange={(profile) =>
                        void edit({
                          type: "SetMediaInputProfile",
                          mediaId: media.id,
                          profile:
                            profile === "auto"
                              ? null
                              : (profile as InputProfile),
                        })
                      }
                    />
                  </div>
                ) : (
                  <span>Input</span>
                )}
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
                        e.dataTransfer.setData(
                          "application/x-studio-color-node",
                          clip.id + "/" + n.id,
                        );
                        e.dataTransfer.effectAllowed = "move";
                      }}
                      onDragOver={(e) => {
                        if (
                          !locked &&
                          e.dataTransfer.types.includes(
                            "application/x-studio-color-node",
                          )
                        )
                          e.preventDefault();
                      }}
                      onDrop={(e) => {
                        const data = e.dataTransfer.getData(
                          "application/x-studio-color-node",
                        );
                        const from = nodes.findIndex(
                          (other) => clip.id + "/" + other.id === data,
                        );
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
                            : operationNames[n.operation.type]}
                      </small>
                    </PlainButton>
                    <i />
                  </Fragment>
                ))}
                <span className="grade-target">
                  {managed ? "Rec. 709 SDR" : "Output"}
                </span>
              </>
            )}
          </div>
          <footer>
            {isBrowserPreview
              ? "Browser preview · approximate color"
              : managed && reviewState === "building"
                ? "Preparing graded playback…"
                : playing
                  ? managed
                    ? "Graded playback"
                    : "Playback · pause to see the rendered grade"
                  : {
                      source: "Source preview",
                      rendering: "Rendering frame…",
                      unavailable: "Graded preview unavailable",
                      graded:
                        before === clip?.id ? "Before grade" : "Rendered frame",
                    }[frameState]}
          </footer>
        </section>
        {managed && <VideoScopes data={scope} />}
      </div>
    </main>
  );
}
