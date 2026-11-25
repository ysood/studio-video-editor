import type { Scene } from "../bindings/Scene";
import type { SceneId } from "../bindings/SceneId";
import { BIN_DRAG_TYPE, binDrag, binItemData, placeScene } from "../edits";
import { useDocument } from "../store";
import { ContextMenu, EmptyState, Icon, IconButton, List, type MenuEntry, Row, TextInput } from "../ui";
import { BinTile } from "./BinTile";
import { filterByName } from "./bins";

interface SceneBinProps {
  scenes: Scene[];
  /** How many clips play each, from `sceneUses`. */
  uses: ReadonlyMap<SceneId, number>;
  query: string;
  view: "grid" | "list";
  /** The grid's tracks and whether its tiles are small enough to drop the detail. */
  grid: { columns: string; compact: boolean };
  selected: string | null;
  onSelect: (id: SceneId) => void;
  /** Which layer's name is the field, shared with the timelines so one thing renames at a time. */
  renaming: string | null;
  onRename: (id: string | null) => void;
  /** Where a double click puts a layer. */
  playhead: number;
  onCreate: () => void;
}

const clipCount = (n: number) => (n === 0 ? "Unused" : `${n} ${n === 1 ? "clip" : "clips"}`);

/**
 * The 3D layers of the project, as tiles or as rows, in the bin's own anatomy. A layer
 * is dragged to a video track or double clicked to land at the playhead, as footage is,
 * and renamed in place. Removing one the timeline still plays is the core's to refuse:
 * its message is what the person is told, as with every other refused edit.
 */
export function SceneBin({ scenes, uses, query, view, grid, selected, onSelect, renaming, onRename, playhead, onCreate }: SceneBinProps) {
  const edit = useDocument((s) => s.edit);
  const shown = filterByName(scenes, query);

  if (scenes.length === 0) {
    return (
      <EmptyState action={<IconButton icon="plus" shape="round" label="New 3D layer" onClick={onCreate} />}>
        Nothing in 3D layers yet.
      </EmptyState>
    );
  }
  if (shown.length === 0) return <EmptyState>{`Nothing in 3D layers matches “${query.trim()}”.`}</EmptyState>;

  const menuFor = (scene: Scene): MenuEntry[] => [
    { label: "Add to timeline", icon: "plus", onSelect: () => void placeScene(scene.id, playhead) },
    { label: "Rename", icon: "pencil", onSelect: () => onRename(scene.id) },
    { type: "separator" },
    {
      label: "Remove from project",
      icon: "trash",
      tone: "danger",
      onSelect: () => void edit({ type: "RemoveScene", sceneId: scene.id }),
    },
  ];

  const nameField = (scene: Scene) => (
    <TextInput
      focused
      value={scene.name}
      ariaLabel="3D layer name"
      onCommit={(name) => void edit({ type: "RenameScene", sceneId: scene.id, name })}
      onDone={() => onRename(null)}
    />
  );

  const dragProps = (scene: Scene) => ({
    onDragStart: (e: React.DragEvent) => {
      const item = { kind: "scene", id: scene.id } as const;
      e.dataTransfer.setData(BIN_DRAG_TYPE, binItemData(item));
      e.dataTransfer.effectAllowed = "copy";
      binDrag.current = item;
      onSelect(scene.id);
    },
    onDragEnd: () => {
      binDrag.current = null;
    },
  });

  if (view === "grid") {
    return (
      <List
        className={grid.compact ? "bin-grid bin-grid-compact" : "bin-grid"}
        label="3D layers"
        layout="grid"
        style={{ gridTemplateColumns: grid.columns }}
      >
        {shown.map((scene) => (
          <BinTile
            key={scene.id}
            label={scene.name}
            title={`${scene.nodes.length} ${scene.nodes.length === 1 ? "node" : "nodes"}`}
            kind="scene"
            name={renaming === scene.id ? nameField(scene) : undefined}
            detail={clipCount(uses.get(scene.id) ?? 0)}
            picture={
              <span className="bin-tile-glyph" aria-hidden>
                <Icon name="cube" />
              </span>
            }
            selected={scene.id === selected}
            onSelect={() => onSelect(scene.id)}
            onPlace={() => void placeScene(scene.id, playhead)}
            menu={menuFor(scene)}
            {...dragProps(scene)}
          />
        ))}
      </List>
    );
  }

  return (
    <>
      <div className="bin-header bin-columns bin-table" role="row" aria-hidden>
        <span />
        <span className="bin-heading">Name</span>
        <span className="bin-heading bin-format">Nodes</span>
        <span className="bin-heading bin-duration">Used</span>
      </div>
      <List className="bin-list bin-table" label="3D layers">
        {shown.map((scene) => (
          <ContextMenu key={scene.id} entries={menuFor(scene)}>
            <Row
              selected={scene.id === selected}
              marker="none"
              className="bin-row bin-columns"
              draggable
              onClick={() => onSelect(scene.id)}
              onContextMenu={() => onSelect(scene.id)}
              onDoubleClick={() => void placeScene(scene.id, playhead)}
              {...dragProps(scene)}
            >
              <span className="bin-swatch" data-kind="scene" aria-hidden>
                <Icon name="cube" />
              </span>
              <span className="bin-name">{renaming === scene.id ? nameField(scene) : scene.name}</span>
              <span className="bin-format">{scene.nodes.length}</span>
              <span className="bin-duration">{clipCount(uses.get(scene.id) ?? 0)}</span>
            </Row>
          </ContextMenu>
        ))}
      </List>
    </>
  );
}
