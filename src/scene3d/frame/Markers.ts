// Little line drawings that stand in for nodes with nothing to draw (cameras, lights,
// empties) so that they can be seen and clicked in the viewport. They live in the
// editor's own overlay scene and borrow each node's world matrix every frame, which is
// why no script, bake or fresh build ever sees one.

import {
  BufferGeometry,
  Color,
  Float32BufferAttribute,
  Group,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  SphereGeometry,
  MeshBasicMaterial,
  type Object3D,
} from "three";
import type { NodeKind } from "../../bindings/NodeKind";
import type { FrameTheme } from "../protocol";
import type { SceneGraph } from "./SceneGraph";

/** Segments of the ring a sun is drawn with. */
const RING = 12;
/** A camera is drawn as a pyramid this much wider than it is deep. */
const FRUSTUM_WIDTH = 0.6;
const FRUSTUM_HEIGHT = 0.4;

type Line = [number, number, number, number, number, number];

function geometryOf(lines: Line[]): BufferGeometry {
  const geometry = new BufferGeometry();
  geometry.setAttribute("position", new Float32BufferAttribute(lines.flat(), 3));
  return geometry;
}

/** The segments of a marker, in units of the marker size, drawn about the node's origin. */
function segments(kind: NodeKind): Line[] | null {
  switch (kind.type) {
    case "camera": {
      const [w, h] = [FRUSTUM_WIDTH, FRUSTUM_HEIGHT];
      const corners: [number, number][] = [[-w, -h], [w, -h], [w, h], [-w, h]];
      const lines: Line[] = [];
      corners.forEach(([x, y], i) => {
        const [nx, ny] = corners[(i + 1) % 4] as [number, number];
        lines.push([0, 0, 0, x, y, -1], [x, y, -1, nx, ny, -1]);
      });
      return lines;
    }
    case "light": {
      if (kind.light === "point") return [[-1, 0, 0, 1, 0, 0], [0, -1, 0, 0, 1, 0], [0, 0, -1, 0, 0, 1]];
      // A sun is a ring with a line down the way it shines.
      const lines: Line[] = [[0, 0, 0, 0, 0, -2]];
      for (let i = 0; i < RING; i++) {
        const [a, b] = [(i / RING) * Math.PI * 2, ((i + 1) / RING) * Math.PI * 2];
        lines.push([Math.cos(a), Math.sin(a), 0, Math.cos(b), Math.sin(b), 0]);
      }
      return lines;
    }
    case "empty":
      return [[-1, 0, 0, 1, 0, 0], [0, -1, 0, 0, 1, 0], [0, 0, -1, 0, 0, 1]];
    default:
      return null;
  }
}

interface Marker {
  group: Group;
  line: LineBasicMaterial;
  /** What the node was when the marker was drawn: a change of kind redraws it. */
  shape: string;
}

export class Markers {
  readonly group = new Group();
  private readonly markers = new Map<string, Marker>();
  private readonly pick: Mesh;
  private selected: string | null = null;

  constructor(private readonly theme: FrameTheme) {
    // One invisible sphere per marker is what a click hits: lines are too thin to aim at.
    this.pick = new Mesh(
      new SphereGeometry(theme.marker.pick, 8, 6),
      new MeshBasicMaterial({ visible: false }),
    );
  }

  /** Draws a marker for every node that needs one, and drops the others. */
  sync(graph: SceneGraph): void {
    const wanted = new Set<string>();
    for (const id of graph.ids) {
      const node = graph.node(id);
      const lines = node && segments(node.kind);
      if (!node || !lines) continue;
      wanted.add(id);
      const shape = JSON.stringify(node.kind);
      if (this.markers.get(id)?.shape !== shape) {
        this.drop(id);
        this.markers.set(id, this.draw(id, lines, shape));
      }
    }
    for (const id of [...this.markers.keys()]) if (!wanted.has(id)) this.drop(id);
    this.tint();
  }

  /** Puts every marker where its node is, this frame, and hides the one named `hidden`. */
  follow(graph: SceneGraph, hidden: string | null = null): void {
    for (const [id, marker] of this.markers) {
      const object = graph.object(id);
      if (!object) continue;
      object.updateWorldMatrix(true, false);
      marker.group.matrix.copy(object.matrixWorld);
      marker.group.matrixWorldNeedsUpdate = true;
      marker.group.visible = id !== hidden && shownBranch(object);
    }
  }

  select(id: string | null): void {
    this.selected = id;
    this.tint();
  }

  dispose(): void {
    for (const id of [...this.markers.keys()]) this.drop(id);
    this.pick.geometry.dispose();
    (this.pick.material as MeshBasicMaterial).dispose();
  }

  private draw(id: string, lines: Line[], shape: string): Marker {
    const size = this.theme.marker.size;
    const line = new LineBasicMaterial({ color: new Color(this.theme.helper) });
    const body = new LineSegments(geometryOf(lines), line);
    body.scale.setScalar(size);
    // A line is hit by a ray within a whole unit of it, which would make a marker
    // grabbable from across the viewport; the pick sphere is what a click should hit.
    body.raycast = () => {};
    const group = new Group();
    group.matrixAutoUpdate = false;
    group.userData.nodeId = id;
    // The pick sphere shares one geometry; each marker only needs its own mesh.
    const pick = new Mesh(this.pick.geometry, this.pick.material);
    pick.userData.nodeId = id;
    group.add(body, pick);
    this.group.add(group);
    return { group, line, shape };
  }

  private drop(id: string): void {
    const marker = this.markers.get(id);
    if (!marker) return;
    marker.group.removeFromParent();
    marker.group.traverse((o) => {
      if (o instanceof LineSegments) o.geometry.dispose();
    });
    marker.line.dispose();
    this.markers.delete(id);
  }

  private tint(): void {
    for (const [id, marker] of this.markers) {
      marker.line.color.set(id === this.selected ? this.theme.selection : this.theme.helper);
    }
  }
}

/** Visible itself and in every ancestor, which is what being drawn means. */
export function shownBranch(object: Object3D): boolean {
  for (let o: Object3D | null = object; o; o = o.parent) if (!o.visible) return false;
  return true;
}
