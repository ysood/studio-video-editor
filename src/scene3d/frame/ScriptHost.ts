// Runs a scene's script against one graph. The script is untrusted code, so every call
// into it is caught: a failure becomes a message for the host, never an exception that
// stops the runtime. The script is the body of a function of `ctx`; it may return a
// function called before each frame is drawn.
//
// A host belongs to one graph and is thrown away with it. That is how a re-run cannot
// leak: the objects a script adds (to the scene, to a node, in setup or in a frame)
// live in a graph the runtime replaces whole, instead of being found and swept out.

import * as THREE from "three";
import type { SceneGraph } from "./SceneGraph";

type FrameFunction = (frame: number) => void;

/** `new Function` wraps the body in a header of two lines, and a directive adds a third. */
const HEADER_LINES = 3;

export class ScriptHost {
  private perFrame: FrameFunction | null = null;
  private failed = false;
  private source = "";

  constructor(
    private readonly graph: SceneGraph,
    /** Frames per second as a number, for a script that thinks in seconds. */
    private readonly fps: number,
  ) {}

  /**
   * Compiles and runs the script once. Answers the error in words, or null when the
   * script built (an empty one always does).
   */
  run(source: string): string | null {
    this.perFrame = null;
    this.failed = false;
    this.source = source;
    if (source.trim() === "") return null;
    try {
      // Strict, so a stray assignment is an error rather than a global.
      const body = new Function("ctx", `"use strict";\n${source}`) as (ctx: unknown) => unknown;
      const result = body({
        THREE,
        scene: this.graph.scene,
        nodes: this.graph.named(),
        camera: this.graph.camera,
        fps: this.fps,
      });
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
      this.perFrame(frame);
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
