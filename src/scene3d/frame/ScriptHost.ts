// Runs a scene's script against one graph. The script is untrusted code, so every call
// into it is caught: a failure becomes a message for the host, never an exception that
// stops the runtime. The script is the body of a function of `ctx`; it may return a
// function called before each frame is drawn.
//
// A host belongs to one graph and is thrown away with it. That is how a re-run cannot
// leak: the objects a script adds (to the scene, to a node, in setup or in a frame)
// live in a graph the runtime replaces whole, instead of being found and swept out.

import * as THREE from "three";
import { guarded } from "./guard";
import type { SceneGraph } from "./SceneGraph";

type FrameFunction = (frame: number) => void;

/**
 * `new Function` wraps the body in a header of two lines, and a directive adds a third.
 * The guard inserts no newline, so a line of the guarded code is the script's own line.
 */
const HEADER_LINES = 3;

/**
 * How long one entry into the script may run before its loops are stopped. Setup builds
 * geometry, so it gets room for a heavy script on a slow machine. A frame is drawn up to
 * sixty times a second: one that takes a second has already made the layer unusable and
 * impossible to bake, so it is stopped much sooner.
 */
export const SETUP_BUDGET_MS = 3000;
export const FRAME_BUDGET_MS = 1000;

/**
 * The clock is read once per this many loop iterations. `performance.now()` costs tens
 * of nanoseconds; counting costs one. At 1000 the clock is under a tenth of a percent of
 * even an empty loop, while a loop is still stopped within a few milliseconds of its
 * deadline when the body is cheap.
 */
const CHECK_EVERY = 1000;

export type Budgets = { setupMs: number; frameMs: number };

export class ScriptHost {
  private perFrame: FrameFunction | null = null;
  private failed = false;
  private source = "";
  /** When the running entry into the script must be over; infinite while none runs. */
  private deadline = Infinity;
  private budgetMs = 0;
  private calls = 0;

  constructor(
    private readonly graph: SceneGraph,
    /** Frames per second as a number, for a script that thinks in seconds. */
    private readonly fps: number,
    private readonly budgets: Budgets = { setupMs: SETUP_BUDGET_MS, frameMs: FRAME_BUDGET_MS },
  ) {}

  /** The function every loop of the script calls: cheap, and the clock only now and then. */
  private readonly guard = (): void => {
    if (++this.calls % CHECK_EVERY !== 0) return;
    if (performance.now() > this.deadline) {
      throw new Error(`The script ran too long and was stopped (more than ${this.budgetMs} ms in one go).`);
    }
  };

  /** Runs `fn` with a deadline, and clears it however `fn` ends. */
  private within<T>(ms: number, fn: () => T): T {
    this.budgetMs = ms;
    this.calls = 0;
    this.deadline = performance.now() + ms;
    try {
      return fn();
    } finally {
      this.deadline = Infinity;
    }
  }

  /**
   * Compiles and runs the script once. Answers the error in words, or null when the
   * script built (an empty one always does).
   */
  run(source: string): string | null {
    this.perFrame = null;
    this.failed = false;
    this.source = source;
    if (source.trim() === "") return null;
    // A script that does not parse is never compiled unguarded, it is not run at all.
    const safe = guarded(source);
    if ("error" in safe) {
      this.failed = true;
      return safe.line === undefined ? `SyntaxError: ${safe.error}` : `SyntaxError: ${safe.error} (line ${safe.line})`;
    }
    try {
      // Strict, so a stray assignment is an error rather than a global.
      const body = new Function("ctx", safe.guardName, `"use strict";\n${safe.code}`) as (
        ctx: unknown,
        guard: () => void,
      ) => unknown;
      const result = this.within(this.budgets.setupMs, () =>
        body(
          {
            THREE,
            scene: this.graph.scene,
            nodes: this.graph.named(),
            camera: this.graph.camera,
            fps: this.fps,
          },
          this.guard,
        ),
      );
      if (typeof result === "function") this.perFrame = result as FrameFunction;
      return null;
    } catch (error) {
      this.failed = true;
      return describe(error, source);
    }
  }

  /**
   * Calls the script's per-frame function. A failure is answered once, and the
   * function is not called again, so one mistake is one message and not sixty a second.
   */
  frame(frame: number): string | null {
    if (!this.perFrame || this.failed) return null;
    try {
      const perFrame = this.perFrame;
      this.within(this.budgets.frameMs, () => perFrame(frame));
      return null;
    } catch (error) {
      this.failed = true;
      this.perFrame = null;
      return describe(error, this.source);
    }
  }
}

/** The error's own words, with the script's line when the engine says which one. */
function describe(error: unknown, source: string): string {
  if (!(error instanceof Error)) return String(error);
  const line = scriptLine(error, source);
  return line === null ? `${error.name}: ${error.message}` : `${error.name}: ${error.message} (line ${line})`;
}

/**
 * The line of the script a runtime error came from, read out of the stack of an
 * anonymous function. Engines print these differently, so a number outside the script
 * is dropped rather than shown wrong.
 */
function scriptLine(error: Error, source: string): number | null {
  const match = error.stack?.match(/<anonymous>:(\d+):\d+/) ?? error.stack?.match(/anonymous[^\n]*:(\d+):\d+/);
  if (!match) return null;
  const line = Number(match[1]) - HEADER_LINES;
  return line >= 1 && line <= source.split("\n").length ? line : null;
}
