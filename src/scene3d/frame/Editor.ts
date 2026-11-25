// What makes the viewport an editor and not just a picture: an orbit camera, a ground
// grid, markers for nodes with nothing to draw, a selection outline, a transform gizmo
// and click picking, driven by the pointer events the shell forwards. Every object here lives in `overlay`, a scene of its own that is
// drawn after the document's, so a bake (which draws only the document's scene) can
// never show any of it.

import {
  BoxHelper,
  BufferGeometry,
  Color,
  Float32BufferAttribute,
  GridHelper,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  PerspectiveCamera,
  Quaternion,
  Scene as ThreeScene,
  Vector3,
  type Camera,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
import type { Transform3 } from "../../bindings/Transform3";
import type { FrameTheme, Tool, ViewMode } from "../protocol";
import { dragged } from "../drag";
import { transformOf } from "../units";
import type { ElementProxy } from "./ElementProxy";
import { Markers } from "./Markers";
import { Picker } from "./Picker";
import type { SceneGraph } from "./SceneGraph";

export interface EditorHooks {
  picked(nodeId: string | null): void;
  /** A key changed the tool, which the host's toolbar has to follow. */
  toolKey(tool: Tool): void;
  moved(nodeId: string, transform: Transform3, final: boolean): void;
  /** The document's own transform for a node at the frame on screen, or undefined. */
  pose(nodeId: string): Transform3 | undefined;
  /** Something the viewport shows has changed, so it should be drawn again. */
  changed(): void;
}

/** How the object stood when a drag began, so Escape can put it back. */
interface Stance {
  position: Vector3;
  quaternion: Quaternion;
  scale: Vector3;
  /** The object's transform in document units, which the drag's change is measured from. */
  start: Transform3;
}

const TOOL_KEYS: Record<string, Tool> = { g: "translate", r: "rotate", s: "scale" };

/** The three axes and a ground grid, drawn in the theme's own colours. */
function ground(theme: FrameTheme): [GridHelper, LineSegments] {
  const { extent, divisions, line, centre } = theme.grid;
  const grid = new GridHelper(extent * 2, divisions, centre, line);
  const axes: [string, number[]][] = [
    [theme.axis.x, [-extent, 0, 0, extent, 0, 0]],
    [theme.axis.y, [0, 0, 0, 0, extent, 0]],
    [theme.axis.z, [0, 0, -extent, 0, 0, extent]],
  ];
  const positions = axes.flatMap(([, ends]) => ends);
  const colors = axes.flatMap(([color]) => {
    const { r, g, b } = new Color(color);
    return [r, g, b, r, g, b];
  });
  const geometry = new BufferGeometry();
  geometry.setAttribute("position", new Float32BufferAttribute(positions, 3));
  geometry.setAttribute("color", new Float32BufferAttribute(colors, 3));
  return [grid, new LineSegments(geometry, new LineBasicMaterial({ vertexColors: true }))];
}

export class Editor {
  readonly overlay = new ThreeScene();
  readonly orbitCamera: PerspectiveCamera;
  private readonly orbit: OrbitControls;
  private readonly gizmo: TransformControls;
  private readonly markers: Markers;
  private readonly picker: Picker;
  private outline: BoxHelper | null = null;
  private selected: string | null = null;
  private tool: Tool = "select";
  private mode: ViewMode = "editor";
  private stance: Stance | null = null;

  private readonly onKey = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.repeat) return;
    if (e.key === "Escape") return this.cancel();
    const tool = TOOL_KEYS[e.key.toLowerCase()];
    if (!tool) return;
    this.setTool(tool);
    this.hooks.toolKey(tool);
  };

  constructor(
    private readonly dom: ElementProxy,
    private readonly theme: FrameTheme,
    private graph: SceneGraph,
    private readonly hooks: EditorHooks,
  ) {
    const { orbit } = theme;
    // The controls are typed against a DOM element and use only what the proxy provides.
    const element = dom as unknown as HTMLElement;
    this.orbitCamera = new PerspectiveCamera(orbit.fov, 1, 0.1, 1000);
    this.orbitCamera.position.set(orbit.x, orbit.y, orbit.z);

    // Damping would keep the camera drifting after the pointer stops, which feels like
    // lag when you are lining a shot up.
    this.orbit = new OrbitControls(this.orbitCamera, element);
    this.orbit.enableDamping = false;
    this.orbit.minDistance = orbit.minDistance;
    this.orbit.maxDistance = orbit.maxDistance;
    this.orbit.addEventListener("change", hooks.changed);

    this.gizmo = new TransformControls(this.orbitCamera, element);
    this.gizmo.setSize(theme.gizmo.size);
    this.gizmo.setColors(theme.axis.x, theme.axis.y, theme.axis.z, theme.selection);
    this.gizmo.addEventListener("change", hooks.changed);
    this.gizmo.addEventListener("dragging-changed", (e) => {
      this.orbit.enabled = !e.value && this.mode === "editor";
    });
    this.gizmo.addEventListener("mouseDown", () => this.remember());
    this.gizmo.addEventListener("objectChange", () => this.report(false));
    this.gizmo.addEventListener("mouseUp", () => {
      this.report(true);
      this.stance = null;
    });

    this.markers = new Markers(theme);
    this.overlay.add(...ground(theme), this.markers.group, this.gizmo.getHelper());

    // After the gizmo's own pointer handlers, so a press on a handle is already known
    // to be one when the picker looks.
    this.picker = new Picker(dom, theme.clickSlop, {
      camera: () => this.camera,
      roots: () => [this.graph.scene, this.markers.group],
      onGizmo: () => this.gizmo.axis !== null || this.gizmo.dragging,
      picked: (id) => {
        this.select(id);
        hooks.picked(id);
      },
    });
    dom.document.addEventListener("keydown", this.onKey);
    this.bind(graph);
  }

  /** The camera the viewport is drawn through: the orbit camera, or the scene's own. */
  get camera(): Camera {
    return this.mode === "editor" ? this.orbitCamera : this.graph.camera;
  }

  /** The node a gizmo drag is moving, which the runtime must not re-pose under it. */
  get held(): string | null {
    return this.gizmo.dragging ? this.selected : null;
  }

  /** Points the editor at a graph, after the graph was replaced or changed. */
  bind(graph: SceneGraph): void {
    this.graph = graph;
    this.markers.sync(graph);
    this.markers.select(this.selected);
    this.gizmo.camera = this.camera;
    this.outlineSelected();
    this.attachGizmo();
    this.hooks.changed();
  }

  select(nodeId: string | null): void {
    this.selected = nodeId;
    this.markers.select(nodeId);
    this.outlineSelected();
    this.attachGizmo();
    this.hooks.changed();
  }

  setTool(tool: Tool): void {
    this.tool = tool;
    if (tool !== "select") this.gizmo.setMode(tool);
    this.attachGizmo();
    this.hooks.changed();
  }

  setView(mode: ViewMode): void {
    this.mode = mode;
    this.orbit.enabled = mode === "editor";
    this.gizmo.camera = this.camera;
    this.hooks.changed();
  }

  /** The orbit camera's aspect follows the viewport; the scene camera's follows the picture. */
  resize(aspect: number): void {
    this.orbitCamera.aspect = aspect;
    this.orbitCamera.updateProjectionMatrix();
  }

  /** Brings the overlay up to date with the graph, just before it is drawn. */
  prepare(): void {
    this.gizmo.camera = this.camera;
    // Looking through the scene's camera, its own marker would be a frame in the way.
    const looking: unknown = this.mode === "camera" ? this.graph.camera.userData.nodeId : null;
    this.markers.follow(this.graph, typeof looking === "string" ? looking : null);
    this.outline?.update();
  }

  /** Puts a dragged object back and ends the drag, as Escape does. */
  cancel(): void {
    const object = this.selected ? this.graph.object(this.selected) : undefined;
    if (!this.gizmo.dragging || !object || !this.stance) return;
    object.position.copy(this.stance.position);
    object.quaternion.copy(this.stance.quaternion);
    object.scale.copy(this.stance.scale);
    // A worker has no PointerEvent, and the gizmo reads only the button.
    this.gizmo.pointerUp({ button: 0 } as PointerEvent);
  }

  dispose(): void {
    this.dom.document.removeEventListener("keydown", this.onKey);
    this.picker.dispose();
    this.gizmo.dispose();
    this.orbit.dispose();
    this.markers.dispose();
    this.outline?.dispose();
  }

  private remember(): void {
    const object = this.selected ? this.graph.object(this.selected) : undefined;
    if (!object) return;
    this.stance = {
      position: object.position.clone(),
      quaternion: object.quaternion.clone(),
      scale: object.scale.clone(),
      start: transformOf(object),
    };
  }

  private report(final: boolean): void {
    const object = this.selected ? this.graph.object(this.selected) : undefined;
    if (!this.selected || !object) return;
    // The gizmo turns the quaternion, and the object's XYZ Euler angles (which the
    // document keeps) follow it, so there is nothing to convert. What is reported is
    // not the object's transform, which carries whatever the script did to it this
    // frame: see `dragged` for what is saved instead.
    const now = transformOf(object);
    const pose = this.hooks.pose(this.selected);
    const tool = this.tool;
    const transform = pose && this.stance && tool !== "select" ? dragged(tool, pose, this.stance.start, now) : now;
    this.hooks.moved(this.selected, transform, final);
  }

  /** Meshes get an outline; the markers of other nodes are tinted instead. */
  private outlineSelected(): void {
    this.outline?.removeFromParent();
    this.outline?.dispose();
    this.outline = null;
    const object = this.selected ? this.graph.object(this.selected) : undefined;
    if (!(object instanceof Mesh)) return;
    this.outline = new BoxHelper(object, new Color(this.theme.selection));
    this.overlay.add(this.outline);
  }

  private attachGizmo(): void {
    const object = this.selected ? this.graph.object(this.selected) : undefined;
    if (object && this.tool !== "select") this.gizmo.attach(object);
    else this.gizmo.detach();
  }
}
