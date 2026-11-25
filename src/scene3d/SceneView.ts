// The host's end of the scene frame: owns the sandboxed iframe, speaks the protocol to
// it, and distrusts what comes back. No React here, so the workspace viewport, the baker
// and a later live preview can all use it the same way.

import type { Scene } from "../bindings/Scene";
import type { Transform3 } from "../bindings/Transform3";
import { isBrowserPreview } from "../preview/mode";
import type { Theme } from "../theme/types";
import {
  parseFrameMessage,
  type FrameRate,
  type FrameTheme,
  type HostMessage,
  type Tool,
  type ViewMode,
} from "./protocol";

/** Where the frame page is served: by Vite in development and the browser preview, and
 *  by the app's `scene` protocol in a built app, which is what gives it its own headers. */
export function frameUrl(): string {
  return import.meta.env.DEV || isBrowserPreview ? "/scene-frame.html" : "scene://localhost/scene-frame.html";
}

/** The frame's colours and sizes, taken from the app theme in one place. */
export function frameTheme(theme: Theme): FrameTheme {
  return { ...theme.scene3d, selection: theme.color.selection };
}

export interface LoadOptions {
  scene: Scene;
  fps: FrameRate;
  /** The sequence's picture size, which is the camera's aspect. */
  width: number;
  height: number;
  /** The scene frames the clip covers, inclusive. */
  range: { start: number; end: number };
  theme: Theme;
}

export interface MovedEvent {
  nodeId: string;
  transform: Transform3;
  final: boolean;
}

export interface SceneViewEvents {
  /** A script error, or null when the last build succeeded. */
  status: (error: string | null) => void;
  picked: (nodeId: string | null) => void;
  /** The frame changed its own tool, from the keyboard. */
  tool: (tool: Tool) => void;
  moved: (event: MovedEvent) => void;
}

export interface SceneViewOptions {
  /** How long a bake may take before it is given up on. */
  renderTimeoutMs?: number;
  /** Overrides `frameUrl()`. */
  url?: string;
}

const DEFAULT_RENDER_TIMEOUT_MS = 15_000;

interface PendingRender {
  width: number;
  height: number;
  resolve: (pixels: Uint8Array) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export class SceneView {
  private readonly iframe = document.createElement("iframe");
  private readonly handlers: { [K in keyof SceneViewEvents]: Set<SceneViewEvents[K]> } = {
    status: new Set(),
    picked: new Set(),
    tool: new Set(),
    moved: new Set(),
  };
  private readonly pending = new Map<string, PendingRender>();
  private readonly queue: HostMessage[] = [];
  private ready = false;
  private counter = 0;
  private readonly timeout: number;

  private readonly onMessage = (event: MessageEvent) => {
    // The frame has an opaque origin, so the sender is the only thing there is to check.
    if (event.source !== this.iframe.contentWindow) return;
    const message = parseFrameMessage(event.data);
    if (!message) return;
    switch (message.type) {
      case "ready":
        this.ready = true;
        for (const queued of this.queue.splice(0)) this.send(queued);
        return;
      case "status":
        return this.emit("status", message.error);
      case "picked":
        return this.emit("picked", message.nodeId);
      case "tool":
        return this.emit("tool", message.tool);
      case "moved":
        return this.emit("moved", { nodeId: message.nodeId, transform: message.transform, final: message.final });
      case "rendered":
        return this.finish(message.id, (p) => {
          if (p.width !== message.width || p.height !== message.height) {
            p.reject(new Error("the frame drew a different size than asked"));
          } else p.resolve(new Uint8Array(message.pixels));
        });
      case "renderFailed":
        return this.finish(message.id, (p) => p.reject(new Error(message.error)));
    }
  };

  constructor(
    container: HTMLElement,
    options: SceneViewOptions = {},
  ) {
    this.timeout = options.renderTimeoutMs ?? DEFAULT_RENDER_TIMEOUT_MS;
    // `allow-scripts` and nothing else: no same-origin, so the page cannot reach the
    // app's storage, IPC or DOM, and no popups, forms or navigation of the top window.
    this.iframe.setAttribute("sandbox", "allow-scripts");
    Object.assign(this.iframe.style, { width: "100%", height: "100%", border: "0", display: "block" });
    window.addEventListener("message", this.onMessage);
    this.iframe.src = options.url ?? frameUrl();
    container.appendChild(this.iframe);
  }

  load(options: LoadOptions): void {
    const { scene, fps, width, height, range, theme } = options;
    this.post({ type: "load", scene, fps, width, height, range, theme: frameTheme(theme) });
  }

  update(scene: Scene): void {
    this.post({ type: "scene", scene });
  }

  seek(frame: number): void {
    this.post({ type: "seek", frame });
  }

  select(nodeId: string | null): void {
    this.post({ type: "select", nodeId });
  }

  setTool(tool: Tool): void {
    this.post({ type: "tool", tool });
  }

  setView(view: ViewMode): void {
    this.post({ type: "view", view });
  }

  /** The frame as straight-alpha sRGB RGBA, rows top to bottom. Rejects on a timeout. */
  renderFrame(frame: number, width: number, height: number): Promise<Uint8Array> {
    const id = `render-${++this.counter}`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`the scene frame did not answer within ${this.timeout} ms`));
      }, this.timeout);
      this.pending.set(id, { width, height, resolve, reject, timer });
      this.post({ type: "render", id, frame, width, height });
    });
  }

  /** Returns a function that removes the handler. */
  on<K extends keyof SceneViewEvents>(event: K, handler: SceneViewEvents[K]): () => void {
    this.handlers[event].add(handler);
    return () => void this.handlers[event].delete(handler);
  }

  dispose(): void {
    window.removeEventListener("message", this.onMessage);
    for (const [id, p] of this.pending) {
      clearTimeout(p.timer);
      p.reject(new Error("the scene view was closed"));
      this.pending.delete(id);
    }
    this.iframe.remove();
    this.queue.length = 0;
    for (const set of Object.values(this.handlers)) set.clear();
  }

  /** Sent now if the frame is listening, otherwise kept, in order, until it says so. */
  private post(message: HostMessage): void {
    if (this.ready) this.send(message);
    else this.queue.push(message);
  }

  private send(message: HostMessage): void {
    this.iframe.contentWindow?.postMessage(message, "*");
  }

  private emit<K extends keyof SceneViewEvents>(event: K, ...args: Parameters<SceneViewEvents[K]>): void {
    for (const handler of this.handlers[event]) {
      (handler as (...a: Parameters<SceneViewEvents[K]>) => void)(...args);
    }
  }

  private finish(id: string, settle: (pending: PendingRender) => void): void {
    const pending = this.pending.get(id);
    if (!pending) return;
    this.pending.delete(id);
    clearTimeout(pending.timer);
    settle(pending);
  }
}
