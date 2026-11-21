import { VideoScopes } from "../ui/VideoScopes";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import { ipc } from "../ipc";
import type { ColorSpace } from "../bindings/ColorSpace";
import type { Gamma } from "../bindings/Gamma";
import { Slider } from "../ui/Field";
import type { InputProfile } from "../bindings/InputProfile";
import { videoAt } from "../playback/resolve";
import { clearExactFrame, type FrameState } from "../playback/exactFrame";
import { playsGraded } from "../playback/nativeViewer";
import type { Clip } from "../bindings/Clip";
import type { MediaAsset } from "../bindings/MediaAsset";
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
  colorSpaces,
  defaultTimeline,
  gammas,
  newSerial,
  sourceOf,
  neutral,
  newCurves,
  operationNames,
} from "./grade";
import { DraftQueue } from "./drafts";
import { NodeInspector } from "./NodeInspector";
import "./color.css";

/** How long the playhead rests before its scopes are worked out, so a scrub is not a
 *  read of every frame it passes. */
const SCOPE_REST_MS = 120;

/** What each file's camera said it shot in, asked once per media and window. */
const cameraAnswers = new Map<string, Promise<InputProfile | null>>();

/**
 * What a clip's camera says it recorded, from metadata it wrote into the file: a Sony
 * S-Log3 clip names itself there and nowhere else. Null while asking and when silent.
 */
function useCameraProfile(media: MediaAsset | undefined): InputProfile | null {
  const [answer, setAnswer] = useState<{ id: string; profile: InputProfile | null } | null>(null);
  const id = media?.kind === "video" ? media.id : null;
  useEffect(() => {
    if (!id || isBrowserPreview) return;
    let asking = cameraAnswers.get(id);
    if (!asking) {
      asking = ipc.mediaCameraProfile(id).catch(() => null);
      cameraAnswers.set(id, asking);
    }
    let current = true;
    void asking.then((profile) => current && setAnswer({ id, profile }));
    return () => {
      current = false;
    };
  }, [id]);
  return answer?.id === id ? answer.profile : null;
}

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
  const managed = !!sequence?.timelineColor;
  const live = !isBrowserPreview && managed && playsGraded(sequence);
  // The scopes of the frame at rest, as the document grades it: read once from the
  // file, then a few milliseconds through the table, so they keep up with the playhead.
  useEffect(() => {
    if (!live || !sequence || playing) return;
    const sequenceId = sequence.id;
    let current = true;
    const timer = window.setTimeout(() => {
      void ipc
        .viewerScopes(sequenceId, playhead)
        .then((scopes) => current && setScope(scopes))
        .catch(() => {});
    }, SCOPE_REST_MS);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [live, sequence, playhead, playing, snapshot?.project]);
  const media = snapshot?.project.media.find(
    (asset) => asset.id === clip?.source.mediaId,
  );
  const camera = useCameraProfile(media);
  // What the clip was shot in: what was said of the media, else what its camera wrote
  // into the file, else Rec.709. It converts nothing; it is what a new chain's first
  // colour space transform starts from, and what the start of the graph is labelled.
  const source = sourceOf(
    media?.video?.color?.inputOverride ?? camera,
    media?.kind === "image",
  );
  const named = (list: { value: string; label: string }[], value: string) =>
    list.find((o) => o.value === value)?.label ?? value;
  const sourceLabel = `${named(colorSpaces, source.space)} · ${named(gammas, source.gamma)}`;
  // The space the sequence is graded in.
  const timeline = sequence?.timelineColor ?? defaultTimeline;
  const { select, setPlayhead, setPlaying, edit, fail } = useEditor.getState();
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
  // A grade being dragged is shown on the player from a table of its own, the newest
  // position only, and nothing still waiting once the value is set (see drafts.ts).
  // Each draft also brings back the scopes of the frame it was made at, from the same
  // table, so they move with the picture.
  const drafts = useRef(
    new DraftQueue(
      async (draft: { sequenceId: string; clipId: string; nodes: ColorNode[]; frame: number }) => {
        const scopes = await ipc.viewerDraftTable(draft.sequenceId, draft.clipId, draft.nodes, draft.frame);
        if (scopes) setScope(scopes);
      },
    ),
  );
  function update(next: ColorNode) {
    // The set value is shown at once, the same table the commit is about to make.
    preview(next);
    void write(nodes.map((n) => (n.id === next.id ? next : n)));
  }
  function preview(next: ColorNode) {
    if (!sequence || !clip || isBrowserPreview || !playsGraded(sequence)) return;
    const starts = drafts.current.push({
      sequenceId: sequence.id,
      clipId: clip.id,
      nodes: nodes.map((n) => (n.id === next.id ? next : n)),
      frame: useEditor.getState().playhead,
    });
    // The rendered still from before the drag would hide the drag's grade.
    if (starts) clearExactFrame();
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
      // A LUT node holds the file and what was in it; it maps whatever reaches it.
      if (replace && node?.operation.type === "look") {
        const file = { path, sha256: await ipc.lutDigest(path) };
        update({ ...node, operation: { ...node.operation, file } });
      } else if (managed) {
        const file = { path, sha256: await ipc.lutDigest(path) };
        insert({ type: "look", file, intensity: 1000 }, "LUT");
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
  // A clip's nodes as they are set up in an unmanaged DaVinci Resolve project: a
  // colour space transform from what was shot into the timeline's space, a corrector,
  // and a transform out to Rec.709 as a Mac shows it, with the highlights rolled off.
  async function setupChain() {
    if (!sequence || !clip || locked || nodes.length) return;
    if (
      !sequence.timelineColor &&
      !(await edit({
        type: "SetSequenceColor",
        sequenceId: sequence.id,
        configuration: defaultTimeline,
      }))
    )
      return;
    const make = (name: string, operation: ColorOperation) => ({
      id: crypto.randomUUID(),
      name,
      enabled: true,
      operation,
    });
    const corrector = make("Primary", newSerial());
    await write(
      [
        make("CST In", {
          type: "conversion",
          inputSpace: source.space,
          inputGamma: source.gamma,
          outputSpace: timeline.space,
          outputGamma: timeline.gamma,
          toneMapping: "none",
        }),
        corrector,
        make("CST Out", {
          type: "conversion",
          inputSpace: timeline.space,
          inputGamma: timeline.gamma,
          outputSpace: "rec709",
          outputGamma: "rec709A",
          toneMapping: "simple",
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
              // A LUT node goes in at once; its file is chosen in the inspector.
              { label: "LUT", onSelect: () => insert({ type: "look", file: null, intensity: 1000 }) },
              {
                // Starts as the way out of the timeline's space, the one a chain most
                // often still needs; both ends are set in the inspector.
                label: "Color Space Transform",
                onSelect: () =>
                  insert({
                    type: "conversion",
                    inputSpace: timeline.space,
                    inputGamma: timeline.gamma,
                    outputSpace: "rec709",
                    outputGamma: "rec709A",
                    toneMapping: "simple",
                  }),
              },
              ...(nodes.length
                ? []
                : [{ label: "CST In → Corrector → CST Out", onSelect: setupChain }]),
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
              // Where the player shows the grade itself the scopes are worked out live
              // (below); a rendered frame is only their source where it is not.
              onScopes={live ? undefined : setScope}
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
            {/* The timeline colour space, as a project has one in Resolve: nodes work
                on what reaches them, and exposure and white balance read what those
                numbers are from here. A sequence without one still renders its older
                colour effects, and is offered the switch. */}
            {sequence &&
              (sequence.timelineColor ? (
                <div className="grade-mode">
                  <Select
                    ariaLabel="Timeline color space"
                    disabled={playing || isBrowserPreview}
                    options={colorSpaces}
                    value={timeline.space}
                    onChange={(space) =>
                      void edit({
                        type: "SetSequenceColor",
                        sequenceId: sequence.id,
                        configuration: { ...timeline, space: space as ColorSpace },
                      })
                    }
                  />
                  <Select
                    ariaLabel="Timeline gamma"
                    disabled={playing || isBrowserPreview}
                    options={gammas}
                    value={timeline.gamma}
                    onChange={(gamma) =>
                      void edit({
                        type: "SetSequenceColor",
                        sequenceId: sequence.id,
                        configuration: { ...timeline, gamma: gamma as Gamma },
                      })
                    }
                  />
                </div>
              ) : (
                <div className="grade-mode">
                  <Button
                    size="small"
                    disabled={playing || isBrowserPreview}
                    onClick={() =>
                      void edit({
                        type: "SetSequenceColor",
                        sequenceId: sequence.id,
                        configuration: defaultTimeline,
                      })
                    }
                  >
                    Use color nodes
                  </Button>
                </div>
              ))}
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
                {/* What the file was shot in, where its camera says: a label, not a
                    setting. The clip's first colour space transform is what reads it. */}
                <span className="grade-target">{managed && media ? sourceLabel : "Input"}</span>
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
                  Output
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
                  : live && frameState === "source"
                    ? // The picture is the grade, live: there is nothing to say.
                      ""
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
