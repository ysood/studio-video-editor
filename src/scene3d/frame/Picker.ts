// Turns a click on the viewport into the node under it. A press that travels more than
// the slop is an orbit or a drag, not a click, and a press on a gizmo handle belongs to
// the gizmo; neither picks anything.

import { Raycaster, Vector2, type Camera, type Object3D } from "three";
import type { ElementProxy } from "./ElementProxy";
import { shownBranch } from "./Markers";

export interface PickerHooks {
  camera(): Camera;
  /** What may be hit: the scene's objects and the overlay's markers. */
  roots(): Object3D[];
  /** True while the pointer is over, or dragging, a gizmo handle. */
  onGizmo(): boolean;
  picked(nodeId: string | null): void;
}

/** The node an object belongs to, found on it or on the nearest ancestor that has one. */
function nodeIdOf(object: Object3D): string | null {
  for (let o: Object3D | null = object; o; o = o.parent) {
    const id: unknown = o.userData.nodeId;
    if (typeof id === "string") return id;
  }
  return null;
}

export class Picker {
  private readonly raycaster = new Raycaster();
  private down: { x: number; y: number; onGizmo: boolean } | null = null;
  private readonly onDown = (e: PointerEvent) => {
    this.down = e.button === 0 ? { x: e.clientX, y: e.clientY, onGizmo: this.hooks.onGizmo() } : null;
  };
  private readonly onUp = (e: PointerEvent) => {
    const down = this.down;
    this.down = null;
    if (!down || down.onGizmo || e.button !== 0) return;
    if (Math.hypot(e.clientX - down.x, e.clientY - down.y) > this.slop) return;
    this.hooks.picked(this.hit(e));
  };

  constructor(
    private readonly dom: ElementProxy,
    private readonly slop: number,
    private readonly hooks: PickerHooks,
  ) {
    dom.addEventListener("pointerdown", this.onDown);
    dom.addEventListener("pointerup", this.onUp);
  }

  dispose(): void {
    this.dom.removeEventListener("pointerdown", this.onDown);
    this.dom.removeEventListener("pointerup", this.onUp);
  }

  private hit(e: PointerEvent): string | null {
    const rect = this.dom.getBoundingClientRect();
    const ndc = new Vector2(((e.clientX - rect.left) / rect.width) * 2 - 1, -((e.clientY - rect.top) / rect.height) * 2 + 1);
    this.raycaster.setFromCamera(ndc, this.hooks.camera());
    for (const hit of this.raycaster.intersectObjects(this.hooks.roots(), true)) {
      if (!shownBranch(hit.object)) continue;
      const id = nodeIdOf(hit.object);
      if (id) return id;
    }
    return null;
  }
}
