// The scene frame's brain: it takes each message from the host and keeps the world (a
// graph and the script that ran against it), the viewport and the editor in step.
//
// When the script runs again
// --------------------------
// A script sees the nodes as they are when it is set up, so a change to anything it can
// see means its result may differ. The rule: if the script text or any node's setup state
// (id, name, kind and its fields, visibility, colour, and pose at frame 0) changed, and
// a script is or was present, the world is thrown away and built fresh, script included.
// A fresh build is what the result must equal, and replacing the world is the one way a
// script's leftovers (objects it added, properties it set) cannot survive into the next
// run. Everything else, which means keyframes after frame 0, is updated in place. A scene
// with no script never needs a rebuild: its objects are only ever touched by the graph.

import type { Scene } from "../../bindings/Scene";
import { transformAt } from "../keyframes";
import type { FrameMessage, FrameRate, FrameTheme, HostMessage, ViewMode } from "../protocol";
import { Baker } from "./Baker";
import { Editor } from "./Editor";
import { SceneGraph } from "./SceneGraph";
import { ScriptHost } from "./ScriptHost";
import { Viewport } from "./Viewport";

export type Post = (message: FrameMessage, transfer?: Transferable[]) => void;

/** Everything a script can observe at setup, as one string. */
function setupState(doc: Scene): string {
  return JSON.stringify([
    doc.script,
    doc.nodes.map((n) => [n.id, n.name, n.kind, n.visible, n.color, transformAt(n, 0)]),
  ]);
}

interface Loaded {
  theme: FrameTheme;
  fps: FrameRate;
  aspect: number;
  range: { start: number; end: number };
}

export class Runtime {
  private loaded: Loaded | null = null;
  private doc: Scene | null = null;
  private setup = "";
  private graph: SceneGraph | null = null;
  private script: ScriptHost | null = null;
  private viewport: Viewport | null = null;
  private editor: Editor | null = null;
  private readonly baker = new Baker();
  private frame = 0;
  private view: ViewMode = "editor";
  private selected: string | null = null;
  /** A document that arrived while a gizmo drag held a node, applied when it lets go. */
  private waiting: Scene | null = null;
  private scheduled = false;

  constructor(
    private readonly host: HTMLElement,
    private readonly post: Post,
  ) {
    new ResizeObserver(() => this.resize()).observe(host);
  }

  handle(message: HostMessage): void {
    try {
      this.dispatch(message);
    } catch (error) {
      // One bad message must not end the session: the host is told and carries on.
      this.post({ type: "status", error: error instanceof Error ? error.message : String(error) });
    }
  }

  private dispatch(message: HostMessage): void {
    if (message.type === "load") return this.load(message);
    if (!this.loaded) return;
    switch (message.type) {
      case "scene":
        return this.apply(message.scene);
      case "seek": {
        const { start, end } = this.loaded.range;
        this.frame = Math.min(Math.max(message.frame, start), end);
        this.reportFailure(this.evaluate());
        return this.invalidate();
      }
      case "select":
        this.selected = message.nodeId;
        return this.editor?.select(message.nodeId);
      case "tool":
        return this.editor?.setTool(message.tool);
      case "view":
        this.view = message.view;
        return this.showView();
      case "render":
        return this.render(message.id, message.frame, message.width, message.height);
    }
  }

  private load(message: Extract<HostMessage, { type: "load" }>): void {
    this.editor?.dispose();
    this.viewport?.dispose();
    this.editor = null;
    this.viewport = null;
    this.loaded = {
      theme: message.theme,
      fps: message.fps,
      aspect: message.width / message.height,
      range: message.range,
    };
    this.frame = message.range.start;
    this.build(message.scene);
    this.showViewport();
  }

  private apply(doc: Scene): void {
    if (this.editor?.held) {
      this.waiting = doc;
      return;
    }
    const state = setupState(doc);
    const scripted = (this.doc?.script ?? "") !== "" || doc.script !== "";
    if (state !== this.setup && scripted) return this.build(doc);
    this.graph?.update(doc);
    this.doc = doc;
    this.setup = state;
    if (this.graph) this.editor?.bind(this.graph);
    this.reportFailure(this.evaluate());
    this.invalidate();
  }

  /** A fresh world for `doc`, with the script run against it. */
  private build(doc: Scene): void {
    const loaded = this.loaded;
    if (!loaded) return;
    this.graph?.dispose();
    const graph = new SceneGraph(loaded.theme.ambient);
    graph.aspect = loaded.aspect;
    graph.update(doc);
    // The script sets up against the scene at its start, whatever frame is asked for
    // first, so that a bake of frame 90 and a bake of frame 0 begin from one scene.
    graph.pose(0);
    const script = new ScriptHost(graph, loaded.fps.num / loaded.fps.den);
    const buildError = script.run(doc.script);
    this.graph = graph;
    this.script = script;
    this.doc = doc;
    this.setup = setupState(doc);
    this.editor?.bind(graph);
    this.status(buildError ?? this.evaluate());
    this.invalidate();
  }

  /** Poses the graph and calls the script for the current frame; answers a script error. */
  private evaluate(frame: number = this.frame): string | null {
    if (!this.graph || !this.script) return null;
    this.graph.pose(frame, this.editor?.held ?? null);
    return this.script.frame(frame);
  }

  private status(error: string | null): void {
    this.post({ type: "status", error });
  }

  /**
   * A per-frame failure is answered once and then the function stays off, so silence
   * after it means "still failing", not "fixed": only a failure is worth a message, and
   * the next build says whether it is over.
   */
  private reportFailure(error: string | null): void {
    if (error) this.status(error);
  }

  private render(id: string, frame: number, width: number, height: number): void {
    try {
      if (!this.graph || !this.script) throw new Error("no scene is loaded");
      this.graph.pose(frame);
      const error = this.script.frame(frame);
      if (error) {
        this.status(error);
        throw new Error(error);
      }
      const pixels = this.baker.bake(this.graph, width, height);
      this.post({ type: "rendered", id, width, height, pixels }, [pixels]);
    } catch (error) {
      this.post({ type: "renderFailed", id, error: error instanceof Error ? error.message : String(error) });
    } finally {
      // The viewport shows the current frame, not the one that was just baked.
      this.evaluate();
      this.invalidate();
    }
  }

  /** The canvas and editor exist only once the frame has a size to draw at. */
  private showViewport(): void {
    const { loaded, graph } = this;
    if (this.viewport || !loaded || !graph || this.host.clientWidth === 0 || this.host.clientHeight === 0) return;
    this.viewport = new Viewport(this.host, loaded.theme);
    this.viewport.setPicture(loaded.aspect);
    this.editor = new Editor(this.viewport.canvas, loaded.theme, graph, {
      picked: (nodeId) => {
        this.selected = nodeId;
        this.post({ type: "picked", nodeId });
      },
      toolKey: (tool) => this.post({ type: "tool", tool }),
      moved: (nodeId, transform, final) => {
        this.post({ type: "moved", nodeId, transform, final });
        if (final) queueMicrotask(() => this.flush());
      },
      pose: (nodeId) => {
        const node = this.graph?.node(nodeId);
        return node ? transformAt(node, this.frame) : undefined;
      },
      changed: () => this.invalidate(),
    });
    this.editor.select(this.selected);
    this.showView();
    this.resize();
  }

  private showView(): void {
    this.viewport?.setView(this.view);
    this.editor?.setView(this.view);
    this.fitEditor();
    this.invalidate();
  }

  private resize(): void {
    if (!this.viewport) return this.showViewport();
    this.viewport.resize(this.host.clientWidth, this.host.clientHeight);
    this.fitEditor();
    this.invalidate();
  }

  private fitEditor(): void {
    if (this.viewport) this.editor?.resize(this.viewport.aspect);
  }

  private flush(): void {
    const doc = this.waiting;
    this.waiting = null;
    if (doc) this.apply(doc);
  }

  /** Draws on the next animation frame, once however many things changed before it. */
  private invalidate(): void {
    if (this.scheduled || !this.viewport) return;
    this.scheduled = true;
    requestAnimationFrame(() => {
      this.scheduled = false;
      const { viewport, editor, graph } = this;
      if (!viewport || !editor || !graph) return;
      editor.prepare();
      viewport.render(graph.scene, editor.overlay, editor.camera);
    });
  }
}
