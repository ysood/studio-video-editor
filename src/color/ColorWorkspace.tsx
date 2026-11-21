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
  cameraProfiles,
  keeping,
  newSerial,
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
  const managed = !!sequence?.managedColor;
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
  const tags = media?.video?.color;
  const camera = useCameraProfile(media);
  const automatic = camera
    ? "Camera · " + (cameraProfiles.find((p) => p.value === camera)?.label ?? camera)
    : tags?.primaries === "bt709" && tags?.transfer === "bt709"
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
    camera ??
    (tags?.transfer === "srgb" || media?.kind === "image"
      ? "srgbGraphic"
      : automatic.includes("Rec. 709")
        ? "finishedRec709"
        : null);
  // Where a node's signal comes from: the media's own profile, or a node before it.
  const upstreamFrom: "source" | "node" =
    previousConversion?.operation.type === "conversion" ||
    (index > 0 && nodes.slice(0, index).some((n) => n.enabled))
      ? "node"
      : "source";
  const upstream: LutSpace | null =
    previousConversion?.operation.type === "conversion"
      ? previousConversion.operation.output
      : index === 0
        ? sourceProfile
        : nodes.slice(0, index).some((n) => n.enabled)
          ? "acesCct"
          : sourceProfile;
  // The space a node grades in, as the worker reads it: the last conversion's output,
  // or ACEScct when no conversion comes before.
  const gradedIn: LutSpace =
    previousConversion?.operation.type === "conversion"
      ? previousConversion.operation.output
      : "acesCct";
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
      // A managed sequence's LUT is a node that knows the encodings it sits between,
      // read as the space the chain is in where it is put until told otherwise.
      if (replace && node?.operation.type === "look") {
        const op = node.operation;
        // A first file reads as the space the chain is in here; a new file keeps the
        // spaces the last one was set to.
        const sha256 = await ipc.lutDigest(path);
        const file = op.file
          ? { ...op.file, path, sha256 }
          : { path, input: gradedIn, output: gradedIn, sha256 };
        update({ ...node, operation: { ...op, file } });
      } else if (managed) {
        // It goes after the selected node, so after a conversion it is in that space.
        const space = node?.operation.type === "conversion" ? node.operation.output : gradedIn;
        const file = { path, input: space, output: space, sha256: await ipc.lutDigest(path) };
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
  async function setupChain() {
    if (!sequence || !clip || locked || nodes.length) return;
    if (
      sequence.managedColor !== "aces20Rec709AV1" &&
      !(await edit({
        type: "SetSequenceColor",
        sequenceId: sequence.id,
        configuration: "aces20Rec709AV1",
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
          output: "daVinciIntermediate",
        }),
        corrector,
        make("Output conversion", {
          type: "conversion",
          input: null,
          output: "rec709A",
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
                label: "Color space conversion",
                onSelect: () =>
                  insert({
                    type: "conversion",
                    input: null,
                    output: "daVinciIntermediate",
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
              upstream={upstream}
              upstreamFrom={upstreamFrom}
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
            {/* Every graded sequence delivers Rec.709-A; one that does not yet is
                offered the switch, and nothing else. */}
            {sequence && sequence.managedColor !== "aces20Rec709AV1" && (
              <div className="grade-mode">
                <Button
                  size="small"
                  disabled={playing || isBrowserPreview}
                  onClick={() =>
                    void edit({
                      type: "SetSequenceColor",
                      sequenceId: sequence.id,
                      configuration: "aces20Rec709AV1",
                    })
                  }
                >
                  Use Rec. 709-A
                </Button>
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
                      options={keeping(
                        [{ value: "auto", label: automatic }, ...cameraProfiles],
                        tags?.inputOverride,
                      )}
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
                  {sequence?.managedColor === "aces20Rec709AV1"
                    ? "Rec. 709-A"
                    : managed
                      ? "Rec. 709 (BT.1886)"
                      : "Output"}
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
