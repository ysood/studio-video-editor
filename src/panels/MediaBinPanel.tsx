import { useEffect, useMemo, useState } from "react";
import { importMedia } from "../actions";
import type { MediaAsset } from "../bindings/MediaAsset";
import type { MediaId } from "../bindings/MediaId";
import { addScene, BIN_DRAG_TYPE, binDrag, binItemData, insertMedia } from "../edits";
import { chord } from "../keyboard";
import { formatDuration, formatRate } from "../format";
import { ipc } from "../ipc";
import { useDocument, useViewport, useShell, useStatus, fail, notify } from "../store";
import { useTheme } from "../theme";
import { cn } from "../lib/cn";
import { ContextMenu, EmptyState, Icon, IconButton, List, Menu, Panel, PanelToolbar, PlainButton, Row, SearchInput, Segmented, Slider, TextInput, type MenuEntry } from "../ui";
import { activeSequence } from "../sequences";
import {
  defaultDirection,
  filterByName,
  nextSort,
  SCENES_BIN,
  sceneUses,
  scenesInAll,
  smartBins,
  sortLabels,
  TIMELINES_BIN,
  TRANSITIONS_BIN,
  type BinId,
  type SortDirection,
  type SortKey,
} from "./bins";
import { MediaTile } from "./MediaTile";
import { SceneBin } from "./SceneBin";
import { TransitionList } from "./TransitionList";
import "./media-bin.css";
import type { Sequence } from "../bindings/Sequence";
import { NewSequenceDialog } from "../workspace/NewSequenceDialog";
import { mediaIdOf } from "../clip";

type ViewMode = "grid" | "list";

const PREFS_KEY = "studio.mediaBin";

interface Prefs {
  bin: BinId;
  view: ViewMode;
  sort: SortKey;
  direction: SortDirection;
  /** How large a tile is drawn, as a percentage of the theme's thumbnail. */
  tileSize?: number;
}

/** A third of the full thumbnail is as small as a tile still shows which shot it is. */
const TILE_SIZES = { min: 35, max: 100 } as const;
/** The tile size below which a tile's caption is its name alone. */
const COMPACT_BELOW = 70;

function loadPrefs(): Prefs {
  try {
    const parsed = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as Partial<Prefs>;
    const sort = parsed.sort && parsed.sort in sortLabels ? parsed.sort : "name";
    return {
      bin: parsed.bin ?? "all",
      view: parsed.view ?? "grid",
      sort,
      // Preferences saved before there was a direction have none; the key's own
      // default reproduces the order they were already seeing.
      direction: parsed.direction ?? defaultDirection(sort),
      tileSize: typeof parsed.tileSize === "number" ? parsed.tileSize : undefined,
    };
  } catch {
    return { bin: "all", view: "grid", sort: "name", direction: "asc" };
  }
}

/**
 * A sequence's length in microseconds, so it reads like a clip's duration. Zero rather
 * than null for an empty timeline: null means "a still" to formatDuration, which is
 * not what an empty sequence is.
 */
function sequenceMicros(sequence: Sequence): number {
  const end = Math.max(0, ...sequence.tracks.flatMap((t) => t.clips.map((c) => c.start + c.duration)));
  const { num, den } = sequence.format.frameRate;
  return Math.round((end * den * 1_000_000) / num);
}

function describe(media: MediaAsset): string {
  if (media.video && media.kind === "video") {
    return `${media.video.width}×${media.video.height}, ${formatRate(media.video.frameRate)} fps`;
  }
  if (media.video) return `${media.video.width}×${media.video.height}`;
  if (media.audio) {
    const channels =
      media.audio.channels === 1 ? "mono" : media.audio.channels === 2 ? "stereo" : `${media.audio.channels} ch`;
    return `${media.audio.sampleRate / 1000} kHz, ${channels}`;
  }
  return "";
}

/**
 * One sortable column heading. The cell carries `aria-sort` and holds a real button, so
 * a screen reader hears the order and the keyboard can change it. The arrow shows only
 * on the active column: every column drawing one would say nothing about which is in use.
 */
function SortHeading({ column, prefs, onSort, className }: {
  column: SortKey;
  className?: string;
  prefs: Prefs;
  onSort: (key: SortKey) => void;
}) {
  const active = prefs.sort === column;
  return (
    <div
      role="columnheader"
      className={className}
      aria-sort={active ? (prefs.direction === "asc" ? "ascending" : "descending") : "none"}
    >
      <PlainButton className="bin-sort" aria-pressed={active} onClick={() => onSort(column)}>
        {sortLabels[column]}
        {active && <Icon name="chevronDown" className={cn("size-6", prefs.direction === "asc" && "rotate-180")} />}
      </PlainButton>
    </div>
  );
}

export function MediaBinPanel() {
  const theme = useTheme();
  const snapshot = useDocument((s) => s.snapshot);
  const playhead = useViewport((s) => s.playhead);
  const edit = useDocument((s) => s.edit);
  const setExportOpen = useShell((s) => s.setExportOpen);
  const [selected, setSelected] = useState<MediaId | null>(null);
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  const [newSequence, setNewSequence] = useState(false);
  // Deliberately not in Prefs: a filter is something you are doing now, and reopening
  // the app to find half the bin hidden would read as lost media.
  const [query, setQuery] = useState("");

  useEffect(() => {
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch {
      // Preferences are a convenience; ignore storage failures.
    }
  }, [prefs]);

  const media = useMemo(() => snapshot?.project.media ?? [], [snapshot]);
  const offline = useMemo(() => new Set(snapshot?.offlineMedia ?? []), [snapshot]);
  const bins = useMemo(() => smartBins(media, offline, prefs.sort, prefs.direction), [media, offline, prefs.sort, prefs.direction]);

  // A check against the active key rather than a separate radio control: the menu is
  // only ever a few mutually exclusive choices. Direction is its own pair so the grid,
  // which has no column headers to click, can still reverse the order.
  const sortEntries: MenuEntry[] = [
    { type: "label", label: "Sort by" },
    ...(Object.keys(sortLabels) as SortKey[]).map((key) => ({
      label: sortLabels[key],
      icon: key === prefs.sort ? ("check" as const) : undefined,
      onSelect: () =>
        setPrefs({
          ...prefs,
          sort: key,
          direction: key === prefs.sort ? prefs.direction : defaultDirection(key),
        }),
    })),
    { type: "separator" },
    ...(["asc", "desc"] as const).map((direction) => ({
      label: direction === "asc" ? "Ascending" : "Descending",
      icon: direction === prefs.direction ? ("check" as const) : undefined,
      onSelect: () => setPrefs({ ...prefs, direction }),
    })),
  ];
  const sortBy = (key: SortKey) => setPrefs({ ...prefs, ...nextSort(prefs, key) });
  const sequences = snapshot?.project.sequences ?? [];
  // Which timeline is being renamed in place, the way the Finder and both reference
  // editors do it: the row's own name turns into the field, so there is no dialog to
  // explain what is being renamed.
  const [renaming, setRenaming] = useState<string | null>(null);
  const activeId = useViewport((st) => st.activeSequenceId);
  const setActiveSequence = useViewport((st) => st.setActiveSequence);
  const openSequenceId = snapshot ? activeSequence(snapshot.project, activeId).id : null;
  const showingTimelines = prefs.bin === TIMELINES_BIN;
  const showingTransitions = prefs.bin === TRANSITIONS_BIN;
  const showingScenes = prefs.bin === SCENES_BIN;
  const scenes = snapshot?.project.scenes ?? [];
  const uses = useMemo(() => (snapshot ? sceneUses(snapshot.project) : new Map()), [snapshot]);
  const bin = bins.find((b) => b.id === prefs.bin) ?? bins[0]!;
  const usedIds = new Set(
    snapshot ? snapshot.project.sequences.flatMap((q) => q.tracks.flatMap((t) => t.clips.flatMap((c) => mediaIdOf(c.source) ?? []))) : [],
  );
  const thumbnail = theme.size.thumbnail;
  // A share of the theme's thumbnail, never a size of its own.
  const tileSize = Math.min(TILE_SIZES.max, Math.max(TILE_SIZES.min, prefs.tileSize ?? TILE_SIZES.max));
  const searching = query.trim() !== "";
  const shownSequences = filterByName(sequences, query);
  const shownMedia = filterByName(bin.media, query);
  const noMatches = (
    <EmptyState>{`Nothing in ${showingTimelines ? "timelines" : bin.name.toLowerCase()} matches “${query.trim()}”.`}</EmptyState>
  );

  // Smart bins plus the timelines, as one row of choices. Names only: five of these
  // with an icon each needs more width than the panel has, and the names are already
  // the whole of what a bin is.
  const binOptions = [
    ...bins.map((b) => ({ value: b.id, label: b.name })),
    { value: TIMELINES_BIN, label: "Timelines" },
    // By its mark alone: a sixth name is wider than the panel has room for, and the
    // mark is the one the timeline draws on a clip that has one.
    { value: TRANSITIONS_BIN, label: "Transitions", icon: "dissolve" as const, iconOnly: true },
    // A mark alone for the same reason, and the one the timeline and the page switch use.
    { value: SCENES_BIN, label: "3D layers", icon: "cube" as const, iconOnly: true },
  ];

  // The new layer is named in place straight away: "3D layer 1" is a placeholder, and the
  // field is where the person was always going to go next.
  const createScene = async () => {
    const id = await addScene();
    if (!id) return;
    setSelected(id);
    setRenaming(id);
  };

  const removeMedia = (id: MediaId) =>
    void edit({ type: "RemoveMedia", mediaId: id }).then(() => setSelected((s) => (s === id ? null : s)));

  const sequenceMenu = (q: Sequence): MenuEntry[] => [
    { label: "Open", icon: "timeline", onSelect: () => setActiveSequence(q.id) },
    { label: "Export…", icon: "export", onSelect: () => { setActiveSequence(q.id); setExportOpen(true); } },
    { label: "Rename", icon: "pencil", onSelect: () => setRenaming(q.id) },
    { type: "separator" },
    {
      label: sequences.length === 1 ? "Delete (the only timeline)" : "Delete",
      icon: "trash",
      tone: "danger",
      disabled: sequences.length === 1,
      onSelect: () => void edit({ type: "RemoveSequence", sequenceId: q.id }),
    },
  ];

  // Beside the original, under a name that says what it is: a proxy somewhere else
  // is one more thing to lose track of, and a folder that can hold the footage can
  // hold a copy a fraction of its size.
  const makeProxy = async (m: MediaAsset) => {
    const status = useStatus.getState();
    const doc = useDocument.getState();
    try {
      const path = m.path.replace(/(\.[^./]+)?$/, ".proxy.mp4");
      doc.setSnapshot(await ipc.mediaMakeProxy(m.id, path));
      status.setJob({ kind: "render", fraction: 0 });
      notify("info", `Making a proxy of ${m.name}`);
    } catch (error) {
      fail(error);
    }
  };
  // The file is left where it is: it is the document that stops naming it.
  const removeProxy = (m: MediaAsset) => useDocument.getState().edit({ type: "SetMediaProxy", mediaId: m.id, path: null });

  const menuFor = (m: MediaAsset): MenuEntry[] => {
    const used = usedIds.has(m.id);
    return [
      { label: "Add to timeline", icon: "plus", onSelect: () => void insertMedia(m.id, playhead) },
      // Only footage has a proxy: a still or a sound is light enough to play as it is.
      ...(m.kind === "video"
        ? [
            m.proxy
              ? ({ label: "Remove proxy", icon: "close", onSelect: () => void removeProxy(m) } satisfies MenuEntry)
              : ({ label: "Make proxy for the viewer", icon: "video", onSelect: () => void makeProxy(m) } satisfies MenuEntry),
          ]
        : []),
      { type: "separator" },
      {
        label: used ? "Remove (used on the timeline)" : "Remove from project",
        icon: "trash",
        tone: "danger",
        disabled: used,
        onSelect: () => removeMedia(m.id),
      },
    ];
  };

  const dragProps = (m: MediaAsset) => ({
    onDragStart: (e: React.DragEvent) => {
      const item = { kind: "media", id: m.id } as const;
      e.dataTransfer.setData(BIN_DRAG_TYPE, binItemData(item));
      e.dataTransfer.effectAllowed = "copy";
      binDrag.current = item;
      setSelected(m.id);
    },
    onDragEnd: () => {
      binDrag.current = null;
    },
  });

  const sceneBin = (
    <SceneBin
      scenes={scenes}
      uses={uses}
      query={query}
      view={prefs.view}
      grid={{
        columns: `repeat(auto-fill, minmax(${Math.round((thumbnail * tileSize) / 100)}px, 1fr))`,
        compact: tileSize < COMPACT_BELOW,
      }}
      selected={selected}
      onSelect={setSelected}
      renaming={renaming}
      onRename={setRenaming}
      playhead={playhead}
      onCreate={() => void createScene()}
    />
  );
  // The layers listed after the media in All, which is the place to find everything.
  const allScenes = scenesInAll(prefs.bin, scenes, query);

  return (
    <Panel>
      {/* How the media is shown on the left, which media on the right: the view is a
          setting you make once, the bin is the choice you keep making. */}
      <PanelToolbar>
        <Segmented
          align="center"
          label="Bin"
          value={prefs.bin}
          onChange={(id) => setPrefs({ ...prefs, bin: id as BinId })}
          options={binOptions}
        />
      </PanelToolbar>

      <div className="bin-content">
            {showingTransitions ? (
              <TransitionList query={query} />
            ) : showingScenes ? (
              sceneBin
            ) : allScenes.length > 0 && (bin.media.length === 0 || shownMedia.length === 0) ? (
              // The All bin with nothing of its own to show, or nothing matching: the
              // layers are what there is, and the import prompt would be wrong about it.
              sceneBin
            ) : media.length === 0 && !showingTimelines ? (
              <EmptyState
                action={<IconButton icon="plus" shape="round" label="Import media" shortcut={chord("I")} onClick={importMedia} />}
              />
            ) : showingTimelines && searching && shownSequences.length === 0 ? (
              noMatches
            ) : showingTimelines ? (
              <>
              <div className="bin-header bin-columns bin-table" role="row" aria-hidden>
                <span />
                <span className="bin-heading">Name</span>
                <span className="bin-heading bin-format">Format</span>
                <span className="bin-heading bin-duration">Duration</span>
              </div>
              <List className="bin-list bin-table" label="Timelines">
                  {shownSequences.map((q) => (
                    <ContextMenu key={q.id} entries={sequenceMenu(q)}>
                      <Row
                        selected={q.id === openSequenceId}
                        marker="none"
                        className="bin-row bin-columns"
                        onClick={() => renaming !== q.id && setActiveSequence(q.id)}
                        onDoubleClick={() => setRenaming(q.id)}
                        title={renaming === q.id ? undefined : "Open this timeline"}
                      >
                        <span className="bin-swatch" data-kind="timeline" aria-hidden>
                          <Icon name="timeline" />
                        </span>
                        <span className="bin-name">
                          {renaming === q.id ? (
                            <TextInput
                              focused
                              value={q.name}
                              ariaLabel="Timeline name"
                              onCommit={(name) =>
                                void edit({ type: "RenameSequence", sequenceId: q.id, name })
                              }
                              onDone={() => setRenaming(null)}
                            />
                          ) : (
                            q.name
                          )}
                        </span>
                        <span className="bin-format">
                          {q.format.width}×{q.format.height}, {formatRate(q.format.frameRate)} fps
                        </span>
                        <span className="bin-duration">
                          {formatDuration(sequenceMicros(q))}
                        </span>
                      </Row>
                    </ContextMenu>
                  ))}
              </List>
              </>
            ) : bin.media.length === 0 ? (
              <EmptyState>Nothing in {bin.name.toLowerCase()} yet.</EmptyState>
            ) : shownMedia.length === 0 ? (
              noMatches
            ) : prefs.view === "grid" ? (
              <List
                // A small tile has room for a name or a duration and not both, and
                // the name is the one that says which clip it is.
                className={tileSize < COMPACT_BELOW ? "bin-grid bin-grid-compact" : "bin-grid"}
                label={bin.name}
                layout="grid"
                style={{ gridTemplateColumns: `repeat(auto-fill, minmax(${Math.round((thumbnail * tileSize) / 100)}px, 1fr))` }}
              >
                {shownMedia.map((m) => (
                  <MediaTile
                    key={m.id}
                    media={m}
                    selected={m.id === selected}
                    offline={offline.has(m.id)}
                    onSelect={() => setSelected(m.id)}
                    onPlace={() => void insertMedia(m.id, playhead)}
                    menu={menuFor(m)}
                    {...dragProps(m)}
                  />
                ))}
              </List>
            ) : (
              <>
              <div className="bin-header bin-columns bin-table" role="row">
                {/* The same grid as a row (.bin-columns), so a heading cannot drift off its column. */}
                <span aria-hidden />
                <SortHeading column="name" prefs={prefs} onSort={sortBy} />
                <SortHeading column="format" prefs={prefs} onSort={sortBy} className="bin-format" />
                <SortHeading column="duration" prefs={prefs} onSort={sortBy} className="bin-duration" />
              </div>
              <List className="bin-list bin-table" label={bin.name}>
                  {shownMedia.map((m) => (
                    <ContextMenu key={m.id} entries={menuFor(m)}>
                      <Row
                        selected={m.id === selected}
                        marker="none"
                        className="bin-row bin-columns"
                        draggable
                        onClick={() => setSelected(m.id)}
                        onContextMenu={() => setSelected(m.id)}
                        onDoubleClick={() => void insertMedia(m.id, playhead)}
                        title={m.path}
                        {...dragProps(m)}
                      >
                        <span className="bin-swatch" data-kind={m.kind} aria-hidden>
                          <Icon name={m.kind} />
                        </span>
                        <span className="bin-name">{m.name}</span>
                        <span className="bin-format">{describe(m)}</span>
                        <span className="bin-duration">
                          {offline.has(m.id) ? <em className="bin-offline">Offline</em> : formatDuration(m.durationUs)}
                        </span>
                      </Row>
                    </ContextMenu>
                  ))}
              </List>
              </>
            )}
            {allScenes.length > 0 && bin.media.length > 0 && shownMedia.length > 0 && sceneBin}
      </div>

      <NewSequenceDialog open={newSequence} onClose={() => setNewSequence(false)} />

      <PanelToolbar placement="bottom">
        <Segmented
          label="View"
          value={prefs.view}
          onChange={(view) => setPrefs({ ...prefs, view: view as ViewMode })}
          options={[
            { value: "grid", label: "Grid view", icon: "grid", iconOnly: true },
            { value: "list", label: "List view", icon: "list", iconOnly: true },
          ]}
        />
        {/* How large the tiles are, beside the choice of tiles or a list, which is
            where Premiere keeps it and where the hand already is. Resolve's media pool
            fits four thumbnails across a panel this wide and Studio's fitted two: a
            bin of fifty clips is a long scroll at that size. The full size is still
            the default, since a tile that large is what shows a shot well. */}
        {prefs.view === "grid" && (
          <Slider
            className="bin-zoom"
            min={TILE_SIZES.min}
            max={TILE_SIZES.max}
            step={5}
            value={tileSize}
            resetTo={TILE_SIZES.max}
            onChange={(size) => setPrefs({ ...prefs, tileSize: size })}
            ariaLabel="Thumbnail size"
          />
        )}
        <SearchInput
          value={query}
          onChange={setQuery}
          ariaLabel="Search this bin"
          placeholder="Search"
        />
        <Menu
          trigger={<IconButton icon="sort" label={`Sort by ${sortLabels[prefs.sort].toLowerCase()}, ${prefs.direction === "asc" ? "ascending" : "descending"}`} />}
          entries={sortEntries}
        />
        {/* The one button that makes something, for the bins that can (a timeline, a
            3D layer). It was at the far edge of the bar above, where it sat clear of
            six pills and on top of the seventh: the pills fill that bar now. Here it
            is in the row's own flow, and the search field gives up the room. */}
        {showingTimelines && <IconButton icon="plus" label="New timeline" onClick={() => setNewSequence(true)} />}
        {showingScenes && <IconButton icon="plus" label="New 3D layer" onClick={() => void createScene()} />}
      </PanelToolbar>
    </Panel>
  );
}
