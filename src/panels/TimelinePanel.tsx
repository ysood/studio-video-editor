import type { IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ClipEdge } from "../bindings/ClipEdge";
import type { ClipId } from "../bindings/ClipId";
import type { Project } from "../bindings/Project";
import type { Track } from "../bindings/Track";
import type { TrackKind } from "../bindings/TrackKind";
import type { TrackChoice } from "../bindings/TrackChoice";
import type { TrackId } from "../bindings/TrackId";
import type { TransitionKind } from "../bindings/TransitionKind";
import { BIN_DRAG_TYPE, binDrag, insertBinItem, parseBinItem, setTransition, trackChoice, type BinItem } from "../edits";
import { cutNear, cutOf, TRANSITION_DRAG_TYPE, transitionDrag, transitionTitle } from "../transitions";
import { microsToFrames } from "../format";
import { chord, useShortcut } from "../keyboard";
import { useBake, useDocument, useViewport, useActiveSequence, unbaked, ZOOM_MIN, ZOOM_MAX } from "../store";
import { stillFrames } from "../clip";
import { surfaceColors, useTheme, useThemeRevision } from "../theme";
import { draw, type Ghost } from "../timeline/draw";
import { usePeaks } from "../timeline/peaks";
import {
  clipEnd,
  contentHeight,
  findClip,
  frameToX,
  hitTest,
  layoutRows,
  linkGroup,
  naturalHeight,
  previewMove,
  previewTrim,
  rowAt,
  xToFrame,
  type View,
  shownSpan,
} from "../timeline/geometry";
import { ContextMenu, IconButton, Menu, type MenuEntry, Panel, PanelBody, PanelToolbar, Slider, Spacer, ToolbarRule } from "../ui";
import { Timecode } from "../controls";
import "./timeline.css";
import type { Sequence } from "../bindings/Sequence";

/** How far one press of a zoom button goes: a quarter again, or back. */
const ZOOM_STEP = 1.25;

/** Pointer travel before a press on a clip becomes a drag, so clicks stay clicks. */
const DRAG_THRESHOLD_PX = 3;

type Drag =
  | { kind: "scrub" }
  | { kind: "move"; clipId: ClipId; grabOffset: number; startX: number; active: boolean; start: number; trackId: TrackId }
  | { kind: "trim"; clipId: ClipId; edge: ClipEdge; frame: number };

interface DropPreview {
  ghosts: Ghost[];
  start: number;
  video: TrackChoice;
  audio: TrackChoice;
}

/** How long a thing from the bin is on the timeline when dropped, and what the ghost is called. */
function binItemLength(project: Project, sequence: Sequence, item: BinItem): number {
  const rate = sequence.format.frameRate;
  // A 3D layer has no length of its own, like a still: the clip decides.
  if (item.kind === "scene") return stillFrames(rate);
  const media = project.media.find((m) => m.id === item.id);
  if (!media) return 0;
  if (media.durationUs === null) return stillFrames(rate);
  return microsToFrames(media.durationUs, rate);
}

export function TimelinePanel({ api }: IDockviewPanelProps) {
  const snapshot = useDocument((s) => s.snapshot);
  const selection = useViewport((s) => s.selection);
  const playhead = useViewport((s) => s.playhead);
  const zoom = useViewport((s) => s.zoom);
  const scrollX = useViewport((s) => s.scrollX);
  const { edit } = useDocument.getState();
  const { select, setPlayhead, setZoom, setScrollX, openScene } = useViewport.getState();

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const areaRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  // The drawing area's own height, which the rows are centred in.
  const [areaHeight, setAreaHeight] = useState(0);
  const [drag, setDrag] = useState<Drag | null>(null);
  useEffect(() => () => useViewport.setState({scrubbing: false}), []);
  const [drop, setDrop] = useState<DropPreview | null>(null);
  const [snap, setSnap] = useState(true);
  const [menuOnClip, setMenuOnClip] = useState(false);

  const theme = useTheme();
  const themeRevision = useThemeRevision();
  const metrics = theme.timeline;
  const project = snapshot?.project ?? null;
  const sequence = useActiveSequence();
  // Decoded off the main thread by the shell and cached there; `peaksRevision` is what
  // brings the canvas back once more of them have arrived.
  const { peaks, revision: peaksRevision } = usePeaks(project);
  const rows = useMemo(
    () => (sequence ? layoutRows(sequence, metrics, areaHeight) : []),
    [sequence, metrics, areaHeight],
  );
  // The grid is sized by what the rows need, so the panel body can stretch it; the canvas
  // is sized by what it ends up with, so the centred rows have a background either side.
  const gridHeight = sequence ? naturalHeight(sequence, metrics) : metrics.rulerHeight;
  const height = Math.max(areaHeight, contentHeight(rows, metrics));
  const view: View = useMemo(() => ({ zoom, scrollX }), [zoom, scrollX]);
  const rate = sequence?.format.frameRate ?? { num: 24, den: 1 };
  const selectionSet = useMemo(() => new Set(selection), [selection]);
  // The 3D layers on this timeline whose movie is not drawn yet, and how far along each is.
  const needed = useBake((s) => s.needed);
  const baking = useBake((s) => s.active);
  const bakes = useMemo(
    () => (sequence ? unbaked(needed, baking, sequence.id) : new Map<string, number>()),
    [needed, baking, sequence],
  );
  const pickedTransition = useViewport((s) => s.transition);
  const selectTransition = useViewport((s) => s.selectTransition);
  // The picked transition and its linked half: a picture and its sound share one.
  const pickedTransitions = useMemo(
    () => new Set<ClipId>(pickedTransition ? selection : []),
    [pickedTransition, selection],
  );

  // Keep the canvas sized to its container. The area only exists once a project has
  // loaded, so the observer attaches then.
  const hasProject = project !== null;
  useLayoutEffect(() => {
    const area = areaRef.current;
    if (!area) return;
    // ResizeObserver alone missed Dockview's initial layout in WebKitGTK, so panel
    // dimension events also trigger a measure.
    const measure = () => {
      setWidth(area.clientWidth);
      setAreaHeight(area.clientHeight);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(area);
    const dimensions = api.onDidDimensionsChange(() => requestAnimationFrame(measure));
    window.addEventListener("resize", measure);
    measure();
    return () => {
      observer.disconnect();
      dimensions.dispose();
      window.removeEventListener("resize", measure);
    };
  }, [hasProject, api]);

  // Page the view along with the playhead during playback.
  const playing = useViewport((s) => s.playing);
  useEffect(() => {
    if (!playing) return;
    const x = frameToX(playhead, view);
    const margin = theme.space[9];
    if (x > width - margin || x < 0) setScrollX(playhead * zoom - margin);
  }, [playing, playhead, view, width, zoom, setScrollX, theme]);

  // Ghosts for an in-progress move or trim.
  const { ghosts, lifted } = useMemo(() => {
    const ghosts: Ghost[] = [];
    const lifted = new Set<ClipId>();
    if (!project || !sequence || !drag || drag.kind === "scrub") return { ghosts, lifted };
    if (drag.kind === "move" && drag.active) {
      const dragged = findClip(sequence, drag.clipId);
      if (!dragged) return { ghosts, lifted };
      const delta = drag.start - dragged.clip.start;
      for (const id of linkGroup(sequence, drag.clipId)) {
        const found = findClip(sequence, id);
        if (!found) continue;
        lifted.add(id);
        ghosts.push({
          trackId: id === drag.clipId ? drag.trackId : found.track.id,
          start: found.clip.start + delta,
          duration: found.clip.duration,
          name: found.clip.name,
          kind: found.track.kind,
        });
      }
    }
    if (drag.kind === "trim") {
      for (const id of linkGroup(sequence, drag.clipId)) {
        const found = findClip(sequence, id);
        if (!found) continue;
        const { clip, track } = found;
        lifted.add(id);
        // Drawn as the clip is: to the cut a transition was put on.
        const shown = shownSpan(track.clips, clip);
        const start = drag.edge === "start" ? drag.frame + (shown.start - clip.start) : shown.start;
        const end = drag.edge === "end" ? drag.frame + (shown.end - clipEnd(clip)) : shown.end;
        ghosts.push({ trackId: track.id, start, duration: end - start, name: clip.name, kind: track.kind });
      }
    }
    return { ghosts, lifted };
  }, [project, drag]);

  // Paint.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !project || !sequence) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    draw(ctx, {
      theme,
      colors: surfaceColors(theme, "stage"),
      project,
      sequence,
      rows,
      view,
      width,
      height,
      playhead,
      selection: selectionSet,
      transitions: pickedTransitions,
      offline: new Set(snapshot?.offlineMedia ?? []),
      bakes,
      peaks,
      lifted,
      ghosts: [...ghosts, ...(drop?.ghosts ?? [])],
    });
  }, [theme, themeRevision, project, rows, view, width, height, playhead, selectionSet, pickedTransitions, ghosts, lifted, drop, snapshot, bakes, peaks, peaksRevision]);

  const pointer = (e: { clientX: number; clientY: number }) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  };

  const snapThreshold = metrics.snap / zoom;

  // The canvas is only as tall as the ruler plus the tracks, so a click in the dead
  // space below the last track lands on the area around it and never reaches the
  // handler above. Treat that space as "nothing selected", which brings the sequence
  // settings back in the inspector.
  const onAreaPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.target === e.currentTarget && e.button === 0) select([]);
  };

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!project || !sequence || e.button !== 0) return;
    const { x, y } = pointer(e);
    const hit = hitTest(rows, view, x, y, metrics);
    e.currentTarget.setPointerCapture(e.pointerId);
    if (hit.type === "ruler") {
      useViewport.setState({ playing: false, scrubbing: true });
      setPlayhead(xToFrame(x, view));
      setDrag({ kind: "scrub" });
      return;
    }
    if (hit.type !== "clip") {
      if (!e.shiftKey && !e.metaKey) select([]);
      return;
    }
    // Linked clips select together, as they move together. Alt selects one side only.
    const picked = e.altKey ? [hit.clip.id] : linkGroup(sequence, hit.clip.id);
    if (e.shiftKey || e.metaKey) select(picked, "toggle");
    else if (!selectionSet.has(hit.clip.id)) select(picked);
    // A click on a transition's plate picks the transition, not the clip under it.
    if (hit.zone === "transition" && !e.shiftKey && !e.metaKey) {
      selectTransition(hit.clip.id, linkGroup(sequence, hit.clip.id));
      return;
    }
    if (hit.track.locked) return;
    if (hit.zone === "body" || hit.zone === "transition") {
      setDrag({
        kind: "move",
        clipId: hit.clip.id,
        grabOffset: xToFrame(x, view) - hit.clip.start,
        startX: x,
        active: false,
        start: hit.clip.start,
        trackId: hit.track.id,
      });
    } else {
      const frame = hit.zone === "start" ? hit.clip.start : clipEnd(hit.clip);
      setDrag({ kind: "trim", clipId: hit.clip.id, edge: hit.zone, frame });
    }
  };

  // Runs before the context menu opens: a right click on a clip selects it (and its
  // link group) unless it is already part of the selection, like Finder and Resolve.
  const onContextMenu = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!project || !sequence) return;
    const { x, y } = pointer(e);
    const hit = hitTest(rows, view, x, y, metrics);
    setMenuOnClip(hit.type === "clip");
    if (hit.type === "clip" && !selectionSet.has(hit.clip.id)) select(linkGroup(sequence, hit.clip.id));
  };

  // A 3D layer opens in the 3D workspace. Nothing else on the timeline answered a double
  // click before, so nothing is taken over: the first click of the pair has already
  // selected the clip, which is what the workspace will be showing.
  const onDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!project || !sequence || e.button !== 0) return;
    const { x, y } = pointer(e);
    const hit = hitTest(rows, view, x, y, metrics);
    if (hit.type === "clip" && hit.clip.source.type === "scene") openScene(hit.clip.id);
  };

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!project || !sequence) return;
    const { x, y } = pointer(e);
    if (!drag) {
      const hit = hitTest(rows, view, x, y, metrics);
      e.currentTarget.style.cursor =
        hit.type === "clip" && !hit.track.locked
          ? hit.zone === "body"
            ? "grab"
            : hit.zone === "transition"
              ? "pointer"
              : "ew-resize"
          : hit.type === "ruler"
            ? "text"
            : "default";
      return;
    }
    if (drag.kind === "scrub") {
      setPlayhead(xToFrame(x, view));
    } else if (drag.kind === "move") {
      const active = drag.active || Math.abs(x - drag.startX) > DRAG_THRESHOLD_PX;
      if (!active) return;
      const over: Track | null = rowAt(rows, y)?.track ?? null;
      const preview = previewMove(sequence, drag.clipId, xToFrame(x, view) - drag.grabOffset, over, {
        enabled: snap,
        playhead,
        thresholdFrames: snapThreshold,
      });
      if (preview) setDrag({ ...drag, active: true, start: preview.start, trackId: preview.trackId });
    } else if (drag.kind === "trim") {
      let raw = xToFrame(x, view);
      if (snap && Math.abs(raw - playhead) <= snapThreshold) raw = playhead;
      // The edge in the hand is drawn at the cut a transition was put on, which is
      // that many frames from where the document has the edge it moves.
      const held = findClip(sequence, drag.clipId);
      if (held) {
        const shown = shownSpan(held.track.clips, held.clip);
        raw -= drag.edge === "start" ? shown.start - held.clip.start : shown.end - clipEnd(held.clip);
      }
      const frame = previewTrim(project, sequence, drag.clipId, drag.edge, raw);
      if (frame !== null) setDrag({ ...drag, frame });
    }
  };

  const onPointerUp = () => {
    if (!project || !sequence || !drag) return;
    setDrag(null);
    if (drag.kind === "scrub") useViewport.setState({scrubbing: false});
    if (drag.kind === "move" && drag.active) {
      const found = findClip(sequence, drag.clipId);
      if (found && (found.clip.start !== drag.start || found.track.id !== drag.trackId)) {
        void edit({
          type: "MoveClip",
          clipId: drag.clipId,
          start: drag.start,
          trackId: drag.trackId === found.track.id ? null : drag.trackId,
        });
      }
    } else if (drag.kind === "trim") {
      void edit({ type: "TrimClip", clipId: drag.clipId, edge: drag.edge, frame: drag.frame });
    }
  };

  const onWheel = (e: React.WheelEvent) => {
    if (e.ctrlKey || e.metaKey) {
      // Zoom around the pointer so the frame under it stays put.
      const { x } = pointer(e);
      const anchor = xToFrame(x, view);
      const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom * Math.exp(-e.deltaY * 0.01)));
      setZoom(next);
      setScrollX(anchor * next - x);
      return;
    }
    const dx = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.shiftKey ? e.deltaY : 0;
    if (dx !== 0) setScrollX(scrollX + dx);
  };

  // Bin drops.
  const dropTargets = (y: number, item: BinItem) => {
    if (!project || !sequence) return null;
    const over = rowAt(rows, y)?.track;
    // The track under the cursor claims its own kind; the other stream, and a locked
    // track under the cursor, fall back to the first free track of that kind.
    const usable = (t: Track | undefined) => (t && !t.locked ? t.id : null);
    const named = (kind: TrackKind) => (over?.kind === kind ? usable(over) : null);
    if (item.kind === "scene") {
      // Picture only: a 3D layer has no sound, so it never lands on an audio track.
      const scene = project.scenes.find((s) => s.id === item.id);
      if (!scene) return null;
      return { name: scene.name, video: trackChoice(sequence, "video", true, named("video")), audio: { type: "skip" } as TrackChoice };
    }
    const media = project.media.find((m) => m.id === item.id);
    if (!media) return null;
    return {
      name: media.name,
      video: trackChoice(sequence, "video", media.video !== null, named("video")),
      audio: trackChoice(sequence, "audio", media.audio !== null, named("audio")),
    };
  };

  // A transition from its panel, onto the cut nearest the pointer on the track under
  // it. The ghost is drawn where the transition will be: centred on the cut.
  const transitionTarget = (x: number, y: number) => {
    const track = rowAt(rows, y)?.track;
    if (!sequence || !track || track.locked) return null;
    const clip = cutNear(track.clips, xToFrame(x, view));
    if (!clip) return null;
    const rate = sequence.format.frameRate;
    const frames = clip.transitionIn ? clip.fadeIn : Math.max(1, Math.round(rate.num / rate.den));
    return { clip, track, frames };
  };

  const onDragOver = (e: React.DragEvent) => {
    if (transitionDrag.current && e.dataTransfer.types.includes(TRANSITION_DRAG_TYPE)) {
      const { x, y } = pointer(e);
      const target = transitionTarget(x, y);
      if (!target) {
        setDrop(null);
        return;
      }
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
      const { clip, track, frames } = target;
      setDrop({
        ghosts: [
          {
            trackId: track.id,
            start: cutOf(clip) - Math.floor(frames / 2),
            duration: frames,
            name: transitionTitle(transitionDrag.current),
            kind: track.kind,
          },
        ],
        start: clip.start,
        video: { type: "skip" },
        audio: { type: "skip" },
      });
      return;
    }
    const item = binDrag.current;
    if (!project || !sequence || !e.dataTransfer.types.includes(BIN_DRAG_TYPE) || !item) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    const { x, y } = pointer(e);
    const targets = dropTargets(y, item);
    if (!targets) return;
    const duration = binItemLength(project, sequence, item);
    let start = Math.max(0, Math.round(xToFrame(x, view)));
    if (snap) {
      const near = [0, playhead, ...sequence.tracks.flatMap((t) => t.clips.flatMap((c) => [c.start, clipEnd(c)]))];
      const hit = near.find((f) => Math.abs(f - start) <= snapThreshold);
      if (hit !== undefined) start = hit;
    }
    // A ghost for every stream being placed, including one on a track that does not
    // exist yet, so a drop that has to add a track shows the row it will add.
    const ghosts: Ghost[] = [];
    for (const [kind, choice] of [["video", targets.video], ["audio", targets.audio]] as const) {
      if (choice.type === "skip") continue;
      const trackId = choice.type === "track" ? choice.trackId : null;
      ghosts.push({ trackId, start, duration, name: targets.name, kind, scene: item.kind === "scene" });
    }
    setDrop({ ghosts, start, video: targets.video, audio: targets.audio });
  };

  const onDrop = (e: React.DragEvent) => {
    const kind = e.dataTransfer.getData(TRANSITION_DRAG_TYPE);
    if (kind) {
      e.preventDefault();
      setDrop(null);
      transitionDrag.current = null;
      const { x, y } = pointer(e);
      const target = transitionTarget(x, y);
      if (target) {
        void edit(setTransition([target.clip.id], target.frames, { kind: kind as TransitionKind }));
        if (sequence) select(linkGroup(sequence, target.clip.id));
      }
      return;
    }
    const item = parseBinItem(e.dataTransfer.getData(BIN_DRAG_TYPE));
    e.preventDefault();
    const pending = drop;
    setDrop(null);
    binDrag.current = null;
    if (!item || !pending) return;
    if (pending.video.type === "skip" && pending.audio.type === "skip") return;
    void insertBinItem(item, pending.start, { video: pending.video, audio: pending.audio });
  };

  // Commands
  const splitAtPlayhead = useCallback(() => {
    if (!project || !sequence) return;
    const under = sequence.tracks
      .filter((t) => !t.locked)
      .flatMap((t) => t.clips.filter((c) => c.start < playhead && playhead < clipEnd(c)).map((c) => c.id));
    const chosen = selection.length > 0 ? under.filter((id) => selectionSet.has(id)) : under;
    if (chosen.length > 0) void edit({ type: "SplitClips", clipIds: chosen, at: playhead });
  }, [project, playhead, selection, selectionSet, edit]);

  const deleteSelection = useCallback(() => {
    // With a transition picked, that is what goes, and the clips stay.
    if (pickedTransition) void edit(setTransition([pickedTransition], 0));
    else if (selection.length > 0) void edit({ type: "DeleteClips", clipIds: selection });
  }, [selection, pickedTransition, edit]);

  const zoomToFit = useCallback(() => {
    if (!project || !sequence) return;
    const total = Math.max(
      1,
      ...sequence.tracks.flatMap((t) => t.clips.map(clipEnd)),
    );
    setZoom((width - 2 * theme.space[8]) / total);
    setScrollX(0);
  }, [project, width, setZoom, setScrollX, theme]);

  useShortcut(
    useCallback(
      (e: KeyboardEvent) => {
        const mod = e.metaKey || e.ctrlKey;
        const fps = Math.round(rate.num / rate.den);
        switch (true) {
          case e.key === "s" && !mod:
          case e.key === "k" && mod:
            splitAtPlayhead();
            return true;
          case e.key === "Backspace" || e.key === "Delete":
            deleteSelection();
            return true;
          case e.key === "ArrowLeft":
            setPlayhead(useViewport.getState().playhead - (e.shiftKey ? fps : 1));
            return true;
          case e.key === "ArrowRight":
            setPlayhead(useViewport.getState().playhead + (e.shiftKey ? fps : 1));
            return true;
          case e.key === "Home":
            setPlayhead(0);
            return true;
          case e.key === "End":
            setPlayhead(sequence ? Math.max(0, ...sequence.tracks.flatMap((t) => t.clips.map(clipEnd))) : 0);
            return true;
          case e.key === "=" || e.key === "+":
            setZoom(useViewport.getState().zoom * 1.5);
            return true;
          case e.key === "-":
            setZoom(useViewport.getState().zoom / 1.5);
            return true;
          case e.key === "\\":
            zoomToFit();
            return true;
          case e.key === "n" && !mod:
            setSnap((v) => !v);
            return true;
          case e.key === "Escape":
            select([]);
            return true;
          case e.key === "a" && mod:
            select(sequence ? sequence.tracks.flatMap((t) => t.clips.map((c) => c.id)) : []);
            return true;
          default:
            return false;
        }
      },
      [rate, splitAtPlayhead, deleteSelection, setPlayhead, setZoom, zoomToFit, select, project],
    ),
  );

  if (!project || !sequence) return <Panel />;

  const selectedClips = sequence.tracks.flatMap((t) => t.clips.filter((c) => selectionSet.has(c.id)));
  const sequenceId = sequence.id;
  const addTrackEntries: MenuEntry[] = [
    { label: "Video track", icon: "video", onSelect: () => void edit({ type: "AddTrack", sequenceId, kind: "video" }) },
    { label: "Audio track", icon: "audio", onSelect: () => void edit({ type: "AddTrack", sequenceId, kind: "audio" }) },
  ];
  const contextEntries: MenuEntry[] =
    menuOnClip && selectedClips.length > 0
      ? clipMenu(selectedClips, playhead, {
          split: splitAtPlayhead,
          remove: deleteSelection,
          setEnabled: (enabled) => void edit({ type: "SetClipsEnabled", clipIds: selection, enabled }),
          unlink: () => void edit({ type: "UnlinkClips", clipIds: selection }),
          openScene: () => openScene(selectedClips[0]!.id),
        })
      : [
          { type: "label", label: "Add" },
          ...addTrackEntries,
          { type: "separator" },
          { label: snap ? "Turn snapping off" : "Turn snapping on", icon: "magnet", shortcut: "N", onSelect: () => setSnap(!snap) },
          { label: "Fit timeline", icon: "fit", shortcut: "\\", onSelect: zoomToFit },
          {
            label: "Select all",
            shortcut: chord("A"),
            onSelect: () => select(sequence.tracks.flatMap((t) => t.clips.map((c) => c.id))),
          },
        ];

  return (
    <Panel>
      <PanelToolbar>
        <Timecode frame={playhead} rate={rate} label="Playhead" />
        <ToolbarRule />
        <IconButton icon="scissors" label="Split at playhead" shortcut="S" onClick={splitAtPlayhead} />
        <IconButton
          icon="trash"
          label="Delete selection"
          shortcut="⌫"
          onClick={deleteSelection}
          disabled={selection.length === 0}
        />
        <Menu trigger={<IconButton icon="plus" label="Add track" />} entries={addTrackEntries} />
        <Spacer />
        <IconButton icon="magnet" label={snap ? "Snapping on" : "Snapping off"} shortcut="N" pressed={snap} onClick={() => setSnap(!snap)} />
        <IconButton icon="fit" label="Fit timeline" shortcut="\" onClick={zoomToFit} />
        {/* What the edit snaps to and fits to, then how far in it is zoomed: two jobs. */}
        <ToolbarRule />
        {/* A short slider between a minus and a plus, as in Resolve and Premiere: the
            buttons say which way is which and take a step at a time, and the slider is
            for getting somewhere far quickly. Double clicking it fits the timeline. */}
        <IconButton
          size="small"
          icon="minus"
          label="Zoom out"
          shortcut="-"
          disabled={zoom <= ZOOM_MIN}
          onClick={() => setZoom(zoom / ZOOM_STEP)}
        />
        <Slider
          className="timeline-zoom"
          min={Math.log(ZOOM_MIN)}
          max={Math.log(ZOOM_MAX)}
          step={0.01}
          value={Math.log(zoom)}
          onChange={(v) => setZoom(Math.exp(v))}
          ariaLabel="Zoom"
        />
        <IconButton
          size="small"
          icon="plus"
          label="Zoom in"
          shortcut="="
          disabled={zoom >= ZOOM_MAX}
          onClick={() => setZoom(zoom * ZOOM_STEP)}
        />
      </PanelToolbar>
      <PanelBody className="timeline-body">
        <div className="timeline-grid" style={{ height: gridHeight }}>
          <div className="timeline-headers">
            <div className="timeline-ruler-corner" />
            {rows.map((row) => (
              <TrackHeader key={row.track.id} track={row.track} height={row.height} top={row.y} />
            ))}
          </div>
          <div
            ref={areaRef}
            className="timeline-area"
            onWheel={onWheel}
            onPointerDown={onAreaPointerDown}
            onDragOver={onDragOver}
            onDragLeave={() => setDrop(null)}
            onDrop={onDrop}
          >
            <ContextMenu entries={contextEntries}>
              <canvas
                ref={canvasRef}
                onContextMenu={onContextMenu}
                onDoubleClick={onDoubleClick}
                onPointerDown={onPointerDown}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onLostPointerCapture={() => useViewport.setState({scrubbing: false})}
                onPointerCancel={() => { setDrag(null); useViewport.setState({scrubbing: false}); }}
              />
            </ContextMenu>
          </div>
        </div>
      </PanelBody>
    </Panel>
  );
}

type Clip = Project["sequences"][number]["tracks"][number]["clips"][number];

/** Right-click menu for the selected clips. Labels follow the selection's current state. */
function clipMenu(
  clips: Clip[],
  playhead: number,
  actions: {
    split: () => void;
    remove: () => void;
    setEnabled: (enabled: boolean) => void;
    unlink: () => void;
    openScene: () => void;
  },
): MenuEntry[] {
  const allEnabled = clips.every((c) => c.enabled);
  const plural = clips.length > 1 ? "clips" : "clip";
  // One 3D layer picked: the double click's twin, for whoever does not know the double click.
  const scene = clips.length === 1 && clips[0]!.source.type === "scene";
  return [
    ...(scene ? ([{ label: "Open in 3D", icon: "cube", onSelect: actions.openScene }, { type: "separator" }] as MenuEntry[]) : []),
    {
      label: "Split at playhead",
      icon: "scissors",
      shortcut: "S",
      disabled: !clips.some((c) => c.start < playhead && playhead < clipEnd(c)),
      onSelect: actions.split,
    },
    {
      label: allEnabled ? `Disable ${plural}` : `Enable ${plural}`,
      icon: allEnabled ? "eyeOff" : "eye",
      onSelect: () => actions.setEnabled(!allEnabled),
    },
    { label: "Unlink", icon: "unlink", disabled: !clips.some((c) => c.link !== null), onSelect: actions.unlink },
    { type: "separator" },
    { label: `Delete ${plural}`, icon: "trash", shortcut: "⌫", tone: "danger", onSelect: actions.remove },
  ];
}

function TrackHeader({ track, height, top }: { track: Track; height: number; top: number }) {
  const edit = useDocument((s) => s.edit);
  const setState = (patch: { enabled?: boolean; locked?: boolean }) =>
    void edit({
      type: "SetTrackState",
      trackId: track.id,
      enabled: patch.enabled ?? null,
      locked: patch.locked ?? null,
    });
  const isVideo = track.kind === "video";
  const entries: MenuEntry[] = [
    {
      label: isVideo ? (track.enabled ? "Hide track" : "Show track") : track.enabled ? "Mute track" : "Unmute track",
      icon: isVideo ? (track.enabled ? "eyeOff" : "eye") : track.enabled ? "mute" : "speaker",
      onSelect: () => setState({ enabled: !track.enabled }),
    },
    {
      label: track.locked ? "Unlock track" : "Lock track",
      icon: track.locked ? "unlock" : "lock",
      onSelect: () => setState({ locked: !track.locked }),
    },
    { type: "separator" },
    {
      label: "Remove track and its clips",
      icon: "trash",
      tone: "danger",
      disabled: track.locked,
      onSelect: () => void edit({ type: "RemoveTrack", trackId: track.id }),
    },
  ];
  return (
    <ContextMenu entries={entries}>
      <div className="track-header" data-kind={track.kind} style={{ height, top }}>
        <span className="track-name">{track.name}</span>
        <IconButton
          size="small"
          icon={isVideo ? (track.enabled ? "eye" : "eyeOff") : track.enabled ? "speaker" : "mute"}
          pressed={!track.enabled}
          label={isVideo ? (track.enabled ? "Hide track" : "Show track") : track.enabled ? "Mute track" : "Unmute track"}
          onClick={() => setState({ enabled: !track.enabled })}
        />
        <IconButton
          size="small"
          icon={track.locked ? "lock" : "unlock"}
          pressed={track.locked}
          label={track.locked ? "Unlock track" : "Lock track"}
          onClick={() => setState({ locked: !track.locked })}
        />
        <IconButton
          size="small"
          icon="close"
          className="track-remove"
          label="Remove track and its clips"
          onClick={() => void edit({ type: "RemoveTrack", trackId: track.id })}
          disabled={track.locked}
        />
      </div>
    </ContextMenu>
  );
}
