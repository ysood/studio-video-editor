import { useCallback, useEffect, useMemo, useState } from "react";
import type { Clip } from "../bindings/Clip";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import { PictureViewer } from "../panels/ViewerPanel";
import { type FrameState } from "../playback/exactFrame";
import { playsGraded } from "../playback/nativeViewer";
import { videoAt } from "../playback/resolve";
import { isBrowserPreview } from "../preview/mode";
import { useDocument, useViewport, useActiveSequence } from "../store";
import { Button, EmptyState, Stack } from "../ui";
import { Slider } from "../ui/Field";
import { VideoScopes } from "../controls";
import { colorSpaces, gammas, sourceOf } from "./grade";
import { useCameraProfile, useLiveScopes, useNodeThumbs } from "./live";
import { NodeGraph, useNodeKeys } from "./NodeGraph";
import { NodeInspector } from "./NodeInspector";
import { ShotStrip } from "./ShotStrip";
import { useChain } from "./useChain";
import "./color.css";

/**
 * The colour page: a viewer and the selected node's settings above, the shots of the
 * sequence under them, and the selected shot's nodes and scopes at the bottom.
 *
 * This is the page and nothing else: which shot is being graded, and where its parts
 * sit. Editing the grade is the chain's (useChain.ts, over the plain changes in
 * chain.ts), what is read back from the picture is live.ts, and the node graph, the
 * inspector, the shot strip and the scopes are each their own component.
 */
export function ColorWorkspace() {
  const sequence = useActiveSequence();
  const snapshot = useDocument((s) => s.snapshot);
  const selection = useViewport((s) => s.selection);
  const playhead = useViewport((s) => s.playhead);
  const reviewState = useViewport((s) => s.reviewState);
  const playing = useViewport((s) => s.playing);
  const { select, setPlayhead, setPlaying } = useViewport.getState();

  // The shot being graded: the selected one under the playhead, else whatever is.
  const shots = useMemo(
    () =>
      sequence?.tracks
        .filter((t) => t.kind === "video")
        .flatMap((track) => track.clips.map((clip) => ({ track, clip })))
        .sort((a, b) => a.clip.start - b.clip.start) ?? [],
    [sequence],
  );
  const covers = (c: Clip) => playhead >= c.start && playhead < c.start + c.duration;
  const shot =
    shots.find((s) => selection.includes(s.clip.id) && covers(s.clip)) ??
    (snapshot && sequence ? videoAt(snapshot.project, sequence, playhead) : null);
  const clip = shot?.clip;
  const media = snapshot?.project.media.find((asset) => asset.id === clip?.source.mediaId);
  const locked = !clip || !!shot?.track.locked || playing;
  const managed = !!sequence?.timelineColor;
  const live = !isBrowserPreview && managed && playsGraded(sequence);

  // What the clip was shot in: what was said of the media, else what its camera wrote
  // into the file, else Rec.709. It converts nothing; it is what a new chain's first
  // colour space transform starts from, and what the start of the graph is labelled.
  const camera = useCameraProfile(media);
  const source = sourceOf(media?.video?.color?.inputOverride ?? camera ?? null);
  const named = (list: { value: string; label: string }[], value: string) =>
    list.find((o) => o.value === value)?.label ?? value;
  const sourceLabel =
    managed && media ? `${named(colorSpaces, source.space)} · ${named(gammas, source.gamma)}` : "Input";

  const [frameState, setFrameState] = useState<FrameState>("source");
  const [scope, setScope] = useState<ScopeTrace | null>(null);
  const [before, setBefore] = useState<string | null>(null);

  const chain = useChain({
    sequence,
    clip,
    locked,
    source,
    detected: camera !== undefined,
    onScopes: setScope,
  });
  const { nodes, node } = chain;
  useNodeKeys(chain, !!clip && managed);

  // What is measured and drawn from the picture, each from the same small frame and
  // the same tables (see live.ts): the scopes of what is on screen, and a picture of
  // the clip after each node.
  useLiveScopes(live ? sequence?.id : undefined, playing ? null : playhead, setScope);
  const thumbs = useNodeThumbs(
    !isBrowserPreview && managed && !playing ? sequence?.id : undefined,
    clip?.id,
    playhead,
    snapshot?.project,
  );

  const end =
    sequence?.tracks.reduce(
      (last, track) => track.clips.reduce((n, c) => Math.max(n, c.start + c.duration), last),
      0,
    ) ?? 0;
  useEffect(
    () => () => {
      useViewport.setState({ scrubbing: false });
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
  return (
    <Stack as="main" className="color-page" data-surface="panel" aria-label="Color workspace">
      <Stack.Row className="color-top">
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
                useViewport.setState({ playing: false, scrubbing: true })
              }
              onPointerUpCapture={() =>
                useViewport.setState({ scrubbing: false })
              }
              onPointerCancel={() => useViewport.setState({ scrubbing: false })}
              onLostPointerCapture={() =>
                useViewport.setState({ scrubbing: false })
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
              update={chain.update}
              preview={chain.preview}
              chooseLut={() => void chain.chooseLut(true)}
              useLut={(path) => void chain.useLut(path, true)}
            />
          ) : (
            <EmptyState
              action={
                clip && !locked && !nodes.length ? (
                  <Button icon="plus" onClick={chain.restore}>
                    Add CST IN and CST OUT
                  </Button>
                ) : undefined
              }
            >
              {!clip
                ? "Select a shot to inspect its grade."
                : nodes.length
                  ? "Select a node to change it."
                  : "Add a node to start grading this shot."}
            </EmptyState>
          )}
        </section>
      </Stack.Row>
      <ShotStrip
        shots={shots}
        sequence={sequence}
        snapshot={snapshot}
        active={clip?.id}
        onChoose={chooseShot}
      />
      <Stack.Row className="grade-bottom" data-managed={managed}>
        <NodeGraph
          chain={chain}
          clip={clip}
          managed={managed}
          sourceLabel={sourceLabel}
          thumbs={thumbs}
        >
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
        </NodeGraph>
        {managed && <VideoScopes data={scope} />}
      </Stack.Row>
    </Stack>
  );
}
