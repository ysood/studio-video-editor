// Draws the movies the project's 3D layers play. No React in here, and nothing it
// touches is real: the shell and the scene frame come in through `BakeHost`, so the
// rules (one bake at a time, an edit mid-bake, a failure that does not loop) are tested
// with fakes rather than with a window.
//
// The shell decides what is needed (`scene_bakes`) and the window only does the drawing,
// so this never works out a key or a size for itself: it draws exactly the requests it
// is handed.

import type { BakeKey } from "../bindings/BakeKey";
import type { BakeRequest } from "../bindings/BakeRequest";
import type { BakeStatus } from "../bindings/BakeStatus";
import type { Scene } from "../bindings/Scene";
import type { SceneId } from "../bindings/SceneId";
import type { BakeProgress } from "../store/bake";

/**
 * How long the document has to be quiet before the baker looks at it. A bake is the
 * whole movie, not a frame, so one started in the middle of a burst of edits (a slider
 * dragged, a name typed, an assistant working through a list) is drawn only to be
 * thrown away by the next. Long enough to ride out such a burst, short enough that a
 * hand that has stopped sees its layer in the viewer within about a second.
 */
export const BAKE_QUIET_MS = 800;

/** Progress is reported in steps of this much, so a long bake is not a store write a frame. */
const PROGRESS_STEP = 0.02;

/** The shell's side of a bake: the commands of `scenes.rs`. */
export interface BakeShell {
  bakes(): Promise<BakeStatus[]>;
  begin(request: BakeRequest): Promise<void>;
  /** Resolves when the encoder has taken the frame. */
  frame(pixels: Uint8Array): Promise<void>;
  finish(): Promise<unknown>;
  /** Safe when nothing is open. */
  cancel(): Promise<void>;
}

/** One hidden scene frame, made for one bake and thrown away after it. */
export interface BakeRenderer {
  /** `revision` is the document's, as of the read `scene` came from. */
  load(request: BakeRequest, scene: Scene, revision: number): void;
  renderFrame(frame: number, width: number, height: number): Promise<Uint8Array>;
  dispose(): void;
}

/** What the project needs and the scenes to draw it from, read as of one moment. */
export interface Needs {
  statuses: BakeStatus[];
  scenes: ReadonlyMap<SceneId, Scene>;
  /** The document revision `scenes` was read at. */
  revision: number;
  /**
   * False when the document would not hold still long enough to be read: the answer
   * may name a key for one version of a scene and carry another, and drawing the one
   * under the name of the other would put the wrong picture in the cache.
   */
  settled: boolean;
}

export interface BakeHost {
  shell: BakeShell;
  createRenderer(): BakeRenderer;
  /** An empty answer, settled, when no project is open. */
  read(): Promise<Needs>;
  /** What the project needed at the last look, for the timeline to say what is waiting. */
  needed(statuses: BakeStatus[]): void;
  progress(progress: BakeProgress | null): void;
  /** A movie of this window's own drawing is in the cache. */
  baked(key: BakeKey): void;
  failed(error: unknown): void;
  quietMs?: number;
}

/** Thrown inside a bake that is no longer wanted, and never seen outside this file. */
const STALE = Symbol("stale");

const same = (a: BakeRequest, b: BakeRequest) =>
  a.key === b.key && a.sceneId === b.sceneId && a.sequenceId === b.sequenceId;

export class BakeQueue {
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running = false;
  /** The document moved while the loop was reading it, so what it read may be old. */
  private dirty = false;
  private current: BakeRequest | null = null;
  /** Set when the bake in hand is no longer among what the document needs. */
  private abort = false;
  private disposed = false;

  constructor(private readonly host: BakeHost) {}

  /** The document changed. The baker looks once it has been quiet for a while. */
  touch(): void {
    if (this.disposed) return;
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      this.settle();
    }, this.host.quietMs ?? BAKE_QUIET_MS);
  }

  /**
   * Look now, without waiting for the document to be quiet, and resolve when there is
   * nothing left to draw or a bake failed. For a process that exists to bake and has
   * no burst of edits to wait out.
   */
  kick(): Promise<void> {
    if (this.disposed) return Promise.resolve();
    return this.run();
  }

  /** Stop for good: the bake in hand is cancelled and no timer is left running. */
  dispose(): void {
    this.disposed = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.abort = true;
  }

  private settle(): void {
    if (this.running) {
      this.dirty = true;
      void this.reconcile();
    } else {
      void this.run();
    }
  }

  /**
   * An edit arrived while a movie was being drawn. If the movie is still one the
   * document needs, the drawing carries on: an edit to a different layer, or to a
   * sequence the layer is not in, costs it nothing. If it is not, the drawing stops
   * at its next frame and the loop starts again from what the document needs now.
   */
  private async reconcile(): Promise<void> {
    const request = this.current;
    if (!request) return;
    try {
      const needs = await this.host.read();
      if (!needs.settled || this.current !== request) return;
      const wanted = needs.statuses.some((s) => !s.ready && same(s.request, request));
      if (!wanted) this.abort = true;
    } catch {
      // A look that failed says nothing about the bake; the loop reports its own failures.
    }
  }

  private async run(): Promise<void> {
    if (this.running || this.disposed) return;
    this.running = true;
    this.abort = false;
    let last: BakeKey | null = null;
    try {
      for (;;) {
        this.dirty = false;
        const needs = await this.host.read();
        if (this.disposed || !needs.settled) return;
        // Something changed while that was being read, so it may be out of date: look
        // again before drawing anything from it, or resting on it.
        if (this.dirty) continue;
        this.host.needed(needs.statuses);
        const next = needs.statuses.find((s) => !s.ready);
        if (!next) return;
        // A bake the shell says is still missing straight after it was finished would
        // be drawn again for ever. Say so once instead.
        if (next.request.key === last) {
          throw new Error("a 3D layer was baked but the shell cannot find its movie");
        }
        const scene = needs.scenes.get(next.request.sceneId);
        if (!scene) throw new Error("a 3D layer the project needs is not in it");
        const outcome = await this.bake(next.request, scene, needs.revision);
        if (outcome === "done") last = next.request.key;
        else last = null;
        if (this.disposed) return;
      }
    } catch (error) {
      this.host.failed(error);
    } finally {
      this.running = false;
      this.host.progress(null);
    }
  }

  private async bake(request: BakeRequest, scene: Scene, revision: number): Promise<"done" | "stale"> {
    const { host } = this;
    this.current = request;
    this.abort = false;
    const renderer = host.createRenderer();
    const progress = (fraction: number) =>
      host.progress({ key: request.key, sceneId: request.sceneId, sequenceId: request.sequenceId, fraction });
    try {
      if (request.frames < 1) throw new Error("a 3D layer was asked to be baked with no frames");
      renderer.load(request, scene, revision);
      await host.shell.begin(request);
      progress(0);
      let reported = 0;
      for (let frame = 0; frame < request.frames; frame += 1) {
        if (this.abort) throw STALE;
        const pixels = await renderer.renderFrame(frame, request.width, request.height);
        if (this.abort) throw STALE;
        await host.shell.frame(pixels);
        const done = (frame + 1) / request.frames;
        if (done - reported >= PROGRESS_STEP && done < 1) {
          reported = done;
          progress(done);
        }
      }
      if (this.abort) throw STALE;
      progress(1);
      await host.shell.finish();
      host.baked(request.key);
      return "done";
    } catch (error) {
      // Whatever went wrong, no half-written movie is left open for the next bake.
      await host.shell.cancel().catch(() => {});
      if (error === STALE) return "stale";
      throw error;
    } finally {
      renderer.dispose();
      this.current = null;
      this.abort = false;
    }
  }
}
