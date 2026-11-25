import type { ReactNode } from "react";
import { ContextMenu, type MenuEntry, Row } from "../ui";

export interface BinTileProps {
  /** What the tile is called to a screen reader, and what its caption says by default. */
  label: string;
  /** The hover title: where a file is, or what a layer is. */
  title?: string;
  /** What the picture is of, for the stylesheet: a media kind, or "scene". */
  kind: string;
  /** The picture itself. The tile gives it its frame and its ground. */
  picture: ReactNode;
  /** Pointer handlers for a picture that scrubs. */
  scrub?: { onMouseMove: (event: React.MouseEvent<HTMLDivElement>) => void; onMouseLeave: (event: React.MouseEvent<HTMLDivElement>) => void };
  /** In place of the name, for a tile being renamed. */
  name?: ReactNode;
  /** The far end of the caption: a duration, or how many nodes there are. */
  detail: ReactNode;
  selected: boolean;
  onSelect: () => void;
  onPlace: () => void;
  onDragStart: (event: React.DragEvent) => void;
  onDragEnd: () => void;
  /** Right-click menu; opening it selects the tile. */
  menu: MenuEntry[];
}

/**
 * A gallery tile: the picture, and under it the name and one more fact. Everything a
 * thing in the bin has in common is here, so a file and a 3D layer are laid out, selected,
 * dragged and put on the timeline by the same code, and a new kind of thing is a picture
 * and a caption.
 *
 * The name is the tile's `aria-label` as well as its caption, so a tile whose caption is
 * being edited still has something to be called.
 */
export function BinTile({
  label,
  title,
  kind,
  picture,
  scrub,
  name,
  detail,
  selected,
  onSelect,
  onPlace,
  onDragStart,
  onDragEnd,
  menu,
}: BinTileProps) {
  return (
    <ContextMenu entries={menu}>
      <Row
        className="bin-tile"
        marker="outline"
        selected={selected}
        draggable
        aria-label={label}
        title={title}
        onClick={onSelect}
        onContextMenu={onSelect}
        onDoubleClick={onPlace}
        onDragStart={onDragStart}
        onDragEnd={onDragEnd}
      >
        <div className="bin-tile-picture" data-kind={kind} {...scrub}>
          {picture}
        </div>
        {/* A thumbnail does not say which clip it is: two takes of one setup are the same
            picture. The name is what a person reads a bin for, so it is on the tile and
            not only in a tooltip, with the duration beside it as both reference editors
            have it. */}
        <div className="bin-tile-caption">
          <span className="bin-tile-name">{name ?? label}</span>
          <span className="bin-tile-duration">{detail}</span>
        </div>
      </Row>
    </ContextMenu>
  );
}
