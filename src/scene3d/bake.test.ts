import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BakeRequest } from "../bindings/BakeRequest";
import type { BakeStatus } from "../bindings/BakeStatus";
import type { Scene } from "../bindings/Scene";
import type { BakeProgress } from "../store/bake";
import { BAKE_QUIET_MS, BakeQueue, type BakeHost, type Needs } from "./bake";

const request = (key: string, sceneId = "s1", frames = 3): BakeRequest => ({
  key,
  sceneId,
  sequenceId: "q",
  width: 4,
  height: 2,
  frameRate: { num: 24, den: 1 },
  frames,
});

const scene = (id: string): Scene => ({ id, name: id, nodes: [], script: "", background: null });

/**
 * A shell, a renderer and a document that are all in the test's hands: what the project
 * needs is `wanted`, a movie is ready once the shell has finished it, and every call is
 * written to `log` in the order it happened.
 */
function setup(wanted: BakeRequest[]) {
  const log: string[] = [];
  const state = {
    wanted,
    done: new Set<string>(),
    open: 0,
    maxOpen: 0,
    settled: true,
    /** Held frames: a frame's send does not resolve until the test lets it. */
    gate: null as null | ((n: number) => Promise<void>),
    renderFails: null as null | ((frame: number) => boolean),
    finishLeavesNothing: false,
  };
  const progress: (BakeProgress | null)[] = [];
  const failures: unknown[] = [];
  const baked: string[] = [];
  const renders: number[] = [];
  const sent: number[] = [];
  const reads = vi.fn();

  const statuses = (): BakeStatus[] => state.wanted.map((r) => ({ request: r, ready: state.done.has(r.key) }));
  const host: BakeHost = {
    quietMs: BAKE_QUIET_MS,
    shell: {
      bakes: async () => statuses(),
      begin: async (r) => {
        log.push(`begin ${r.key}`);
        state.open += 1;
        state.maxOpen = Math.max(state.maxOpen, state.open);
      },
      frame: async (pixels) => {
        const frame = pixels[0]!;
        log.push(`send ${frame}`);
        sent.push(frame);
        await state.gate?.(frame);
      },
      finish: async () => {
        const key = log.filter((l) => l.startsWith("begin ")).at(-1)!.slice(6);
        log.push(`finish ${key}`);
        state.open -= 1;
        if (!state.finishLeavesNothing) state.done.add(key);
      },
      cancel: async () => {
        log.push("cancel");
        state.open = 0;
      },
    },
    createRenderer: () => ({
      load: (r) => log.push(`load ${r.key}`),
      renderFrame: async (frame) => {
        renders.push(frame);
        if (state.renderFails?.(frame)) throw new Error("the frame did not answer");
        return new Uint8Array([frame]);
      },
      dispose: () => log.push("dispose"),
    }),
    read: async (): Promise<Needs> => {
      reads();
      return {
        statuses: statuses(),
        scenes: new Map(state.wanted.map((r) => [r.sceneId, scene(r.sceneId)])),
        revision: 1,
        settled: state.settled,
      };
    },
    needed: () => {},
    progress: (p) => progress.push(p),
    baked: (key) => baked.push(key),
    failed: (e) => failures.push(e),
  };
  return { host, state, log, progress, failures, baked, renders, sent, reads, queue: new BakeQueue(host) };
}

/** The first frame sent is not taken until the returned function is called. */
function holdFirstFrame(t: ReturnType<typeof setup>): () => void {
  let release: () => void = () => {};
  let held = false;
  t.state.gate = () => {
    if (held) return Promise.resolve();
    held = true;
    return new Promise<void>((r) => (release = r));
  };
  return () => release();
}

/** Let the quiet period pass and every promise it started settle. */
const quiet = () => vi.advanceTimersByTimeAsync(BAKE_QUIET_MS);
const settle = () => vi.advanceTimersByTimeAsync(0);

describe("BakeQueue", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("waits for the document to be quiet, however many edits arrive", async () => {
    const t = setup([request("a")]);
    t.queue.touch();
    await vi.advanceTimersByTimeAsync(BAKE_QUIET_MS - 1);
    t.queue.touch();
    await vi.advanceTimersByTimeAsync(BAKE_QUIET_MS - 1);
    expect(t.reads).not.toHaveBeenCalled();
    await quiet();
    expect(t.log).toContain("begin a");
  });

  it("bakes what is missing in order, frame by frame, and skips what is ready", async () => {
    const t = setup([request("a"), request("b", "s2"), request("c", "s3")]);
    t.state.done.add("b");
    t.queue.touch();
    await quiet();
    expect(t.log).toEqual([
      "load a", "begin a", "send 0", "send 1", "send 2", "finish a", "dispose",
      "load c", "begin c", "send 0", "send 1", "send 2", "finish c", "dispose",
    ]);
    expect(t.baked).toEqual(["a", "c"]);
    expect(t.failures).toEqual([]);
    // Progress ends by clearing, so the timeline stops saying anything is being drawn.
    expect(t.progress.at(-1)).toBeNull();
    expect(t.progress.some((p) => p?.key === "a" && p.fraction === 1)).toBe(true);
  });

  it("bakes at once when kicked, without waiting for the document to be quiet", async () => {
    const t = setup([request("a"), request("b", "s2")]);
    // No timer is advanced: a process that exists to bake has no burst of edits to wait out.
    await t.queue.kick();
    expect(t.baked).toEqual(["a", "b"]);
    expect(t.failures).toEqual([]);
    // Nothing is left on a timer to fire after it.
    await quiet();
    expect(t.log.filter((l) => l.startsWith("begin"))).toEqual(["begin a", "begin b"]);
  });

  it("does not draw the next frame until the shell has taken the last", async () => {
    const t = setup([request("a")]);
    let release: () => void = () => {};
    t.state.gate = (frame) => (frame === 1 ? new Promise<void>((r) => (release = r)) : Promise.resolve());
    t.queue.touch();
    await quiet();
    expect(t.renders).toEqual([0, 1]);
    expect(t.sent).toEqual([0, 1]);
    release();
    await settle();
    expect(t.renders).toEqual([0, 1, 2]);
  });

  it("never runs two bakes at once, even when edits arrive during one", async () => {
    const t = setup([request("a"), request("b", "s2")]);
    const release = holdFirstFrame(t);
    t.queue.touch();
    await quiet();
    t.queue.touch();
    await quiet();
    release();
    await settle();
    await settle();
    expect(t.state.maxOpen).toBe(1);
    expect(t.baked).toEqual(["a", "b"]);
  });

  it("lets a bake finish when an edit leaves it still needed", async () => {
    const t = setup([request("a")]);
    const release = holdFirstFrame(t);
    t.queue.touch();
    await quiet();
    // An edit to some other part of the project: `a` is exactly what it was.
    t.queue.touch();
    await quiet();
    release();
    await settle();
    expect(t.log).not.toContain("cancel");
    expect(t.baked).toEqual(["a"]);
  });

  it("cancels a bake the document no longer needs and starts over from what it does", async () => {
    const t = setup([request("a")]);
    const release = holdFirstFrame(t);
    t.queue.touch();
    await quiet();
    // The layer was edited: the shell now wants a different movie.
    t.state.wanted = [request("a2")];
    t.queue.touch();
    await quiet();
    release();
    await settle();
    await settle();
    expect(t.log).not.toContain("finish a");
    expect(t.log).toContain("cancel");
    expect(t.log.indexOf("cancel")).toBeLessThan(t.log.indexOf("begin a2"));
    expect(t.baked).toEqual(["a2"]);
    // Nothing was sent to the shell for a2 until the old bake was out of the way.
    expect(t.state.maxOpen).toBe(1);
  });

  it("reports a failure once, cancels the open bake, and does not try again by itself", async () => {
    const t = setup([request("a")]);
    t.state.renderFails = (frame) => frame === 1;
    t.queue.touch();
    await quiet();
    expect(t.failures).toHaveLength(1);
    expect(t.log).toContain("cancel");
    expect(t.log).toContain("dispose");
    const begins = t.log.filter((l) => l.startsWith("begin")).length;
    await vi.advanceTimersByTimeAsync(BAKE_QUIET_MS * 20);
    expect(t.log.filter((l) => l.startsWith("begin"))).toHaveLength(begins);
    expect(t.progress.at(-1)).toBeNull();

    // The next edit is the retry.
    t.state.renderFails = null;
    t.queue.touch();
    await quiet();
    expect(t.baked).toEqual(["a"]);
  });

  it("says so, once, when a finished movie is still missing from the shell", async () => {
    const t = setup([request("a")]);
    t.state.finishLeavesNothing = true;
    t.queue.touch();
    await quiet();
    expect(t.failures).toHaveLength(1);
    expect(t.log.filter((l) => l.startsWith("begin"))).toHaveLength(1);
  });

  it("does nothing when the document would not hold still to be read", async () => {
    const t = setup([request("a")]);
    t.state.settled = false;
    t.queue.touch();
    await quiet();
    expect(t.log).toEqual([]);
    expect(t.failures).toEqual([]);
  });

  it("stops for good when disposed, cancelling the bake it had open", async () => {
    const t = setup([request("a")]);
    const release = holdFirstFrame(t);
    t.queue.touch();
    await quiet();
    t.queue.dispose();
    release();
    await settle();
    expect(t.log).toContain("cancel");
    expect(t.baked).toEqual([]);
    t.queue.touch();
    await vi.advanceTimersByTimeAsync(BAKE_QUIET_MS * 2);
    expect(t.log.filter((l) => l.startsWith("begin"))).toHaveLength(1);
  });
});
