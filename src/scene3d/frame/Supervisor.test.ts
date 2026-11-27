import { describe, expect, it } from "vitest";
import type { Scene } from "../../bindings/Scene";
import type { FrameMessage, HostMessage } from "../protocol";
import { LIMIT_MS, Supervisor, TICK_MS, type WorkerLike } from "./Supervisor";
import type { ToWorker } from "./wire";

class FakeWorker implements WorkerLike {
  sent: ToWorker[] = [];
  terminated = false;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: ((event: unknown) => void) | null = null;
  postMessage(message: ToWorker): void {
    this.sent.push(message);
  }
  terminate(): void {
    this.terminated = true;
  }
  types(): string[] {
    return this.sent.map((m) => m.body.type);
  }
  /** Answers every message so far, as a healthy worker would. */
  ackAll(): void {
    for (const m of this.sent) this.onmessage?.({ data: { type: "ack", seq: m.seq } });
  }
  ack(seq: number): void {
    this.onmessage?.({ data: { type: "ack", seq } });
  }
  say(data: unknown): void {
    this.onmessage?.({ data });
  }
}

const scene = (script: string): Scene => ({ id: "s", name: "S", nodes: [], script, background: null });

const load = (script: string): HostMessage => ({
  type: "load",
  scene: scene(script),
  fps: { num: 24, den: 1 },
  width: 1920,
  height: 1080,
  range: { start: 0, end: 10 },
  theme: {} as never,
});

function setup(options: { surface?: boolean; spawnFails?: number } = {}) {
  let time = 0;
  let tick: (() => void) | null = null;
  const workers: FakeWorker[] = [];
  const posted: FrameMessage[] = [];
  let fails = options.spawnFails ?? 0;
  const supervisor = new Supervisor({
    spawn: () => {
      if (fails-- > 0) throw new Error("no worker");
      const w = new FakeWorker();
      workers.push(w);
      return w;
    },
    post: (m) => posted.push(m),
    surface: () =>
      options.surface === false ? null : { canvas: { id: workers.length } as never, width: 640, height: 360, pixelRatio: 2 },
    timers: {
      now: () => time,
      setInterval: (fn) => {
        tick = fn;
        return 1;
      },
      clearInterval: () => {
        tick = null;
      },
    },
  });
  supervisor.start();
  return {
    supervisor,
    workers,
    posted,
    last: () => workers[workers.length - 1] as FakeWorker,
    /** Moves the clock forward in one-second ticks, as a healthy page would. */
    advance(ms: number) {
      for (let t = 0; t < ms; t += TICK_MS) {
        time += TICK_MS;
        tick?.();
      }
    },
    jump(ms: number) {
      time += ms;
      tick?.();
    },
  };
}

describe("Supervisor", () => {
  it("clears a message when it is acked, and relays the worker's own messages untouched", () => {
    const t = setup();
    t.supervisor.send(load("x"));
    t.last().say({ type: "status", error: null });
    // A healthy worker answers its pings too.
    for (let i = 0; i < LIMIT_MS / TICK_MS; i++) {
      t.last().ackAll();
      t.advance(TICK_MS);
    }
    expect(t.workers).toHaveLength(1);
    expect(t.posted).toEqual([{ type: "status", error: null }]);
  });

  it("terminates a hung worker, then sends block and the replay in order", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.supervisor.send({ type: "view", view: "camera" });
    t.supervisor.send({ type: "tool", tool: "rotate" });
    t.supervisor.send({ type: "select", nodeId: "n" });
    t.supervisor.send({ type: "seek", frame: 4 });
    const first = t.last();
    t.advance(LIMIT_MS + TICK_MS);
    expect(first.terminated).toBe(true);
    expect(t.workers).toHaveLength(2);
    expect(t.last().types()).toEqual(["block", "surface", "resize", "load", "view", "tool", "select", "seek"]);
    const block = t.last().sent[0]?.body;
    expect(block).toMatchObject({ type: "block", script: "hang()" });
    expect((block as { reason: string }).reason).toContain(`${LIMIT_MS} ms`);
  });

  it("sends no surface when the shell has no visible canvas", () => {
    const t = setup({ surface: false });
    t.supervisor.send(load("hang()"));
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.last().types()).toEqual(["block", "load"]);
  });

  it("answers the hung render as failed and re-sends the renders behind it", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.last().ackAll();
    t.supervisor.send({ type: "render", id: "a", frame: 1, width: 4, height: 4 });
    t.supervisor.send({ type: "render", id: "b", frame: 2, width: 4, height: 4 });
    t.advance(LIMIT_MS + TICK_MS);
    // The reason first, so whoever hears the failure has already heard why.
    const error = expect.stringContaining("did not return");
    expect(t.posted).toEqual([
      { type: "status", error },
      { type: "renderFailed", id: "a", error },
    ]);
    const resent = t.last().sent.filter((m) => m.body.type === "render");
    expect(resent.map((m) => (m.body as { id: string }).id)).toEqual(["b"]);
  });

  it("does not answer a render twice when the hang came after its answer", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.last().ackAll();
    t.supervisor.send({ type: "render", id: "a", frame: 1, width: 4, height: 4 });
    t.last().say({ type: "rendered", id: "a", width: 4, height: 4, pixels: new ArrayBuffer(64) });
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.posted.map((m) => m.type)).toEqual(["rendered", "status"]);
  });

  it("gives up when the blocked script hangs again, and fails renders from then on", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.workers).toHaveLength(2);
    t.supervisor.send({ type: "render", id: "r", frame: 0, width: 4, height: 4 });
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.workers).toHaveLength(2);
    expect(t.last().terminated).toBe(true);
    expect(t.posted.map((m) => m.type)).toEqual(["status", "status", "renderFailed"]);
    expect((t.posted[1] as { error: string }).error).toMatch(/script did not return/);
    t.supervisor.send({ type: "render", id: "later", frame: 0, width: 4, height: 4 });
    expect(t.posted[t.posted.length - 1]).toMatchObject({ type: "renderFailed", id: "later" });
    t.advance(LIMIT_MS * 2);
    expect(t.workers).toHaveLength(2);
  });

  it("gives up at once on a hang with no script to blame, and restarts on the next load", () => {
    const t = setup();
    t.supervisor.send(load(""));
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.workers).toHaveLength(1);
    expect(t.posted[0]).toMatchObject({ type: "status" });
    t.supervisor.send(load("fine()"));
    expect(t.workers).toHaveLength(2);
    expect(t.last().types()).toEqual(["surface", "resize", "load"]);
  });

  it("does not take a stalled page for a hang", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.jump(LIMIT_MS * 3);
    expect(t.workers).toHaveLength(1);
    // The acks that were waiting arrive, and nothing was lost.
    t.last().ackAll();
    t.advance(LIMIT_MS);
    expect(t.workers).toHaveLength(1);
  });

  it("pings when idle, so a hang outside any message is found", () => {
    const t = setup();
    t.advance(TICK_MS);
    expect(t.last().types()).toEqual(["ping"]);
  });

  it("recovers from an unanswered ping", () => {
    const t = setup();
    t.supervisor.send(load("hang()"));
    t.last().ackAll();
    t.advance(TICK_MS);
    expect(t.last().types().at(-1)).toBe("ping");
    t.advance(LIMIT_MS + TICK_MS);
    expect(t.workers).toHaveLength(2);
    expect(t.last().types()[0]).toBe("block");
  });

  it("treats an error before the first ack as fatal, and one after it as not", () => {
    const early = setup();
    early.supervisor.send(load("x"));
    early.last().onerror?.({});
    expect(early.posted[0]).toMatchObject({ type: "status" });
    expect(early.last().terminated).toBe(true);

    const late = setup();
    late.supervisor.send(load("x"));
    late.last().ack(1);
    late.last().onerror?.({});
    expect(late.posted).toEqual([]);
    expect(late.last().terminated).toBe(false);
  });

  it("gives up when a worker cannot be spawned", () => {
    const t = setup({ spawnFails: 1 });
    expect(t.posted[0]).toMatchObject({ type: "status" });
    t.supervisor.send({ type: "render", id: "r", frame: 0, width: 1, height: 1 });
    expect(t.posted[1]).toMatchObject({ type: "renderFailed", id: "r" });
  });

  it("replays the scene as last updated, not as loaded", () => {
    const t = setup();
    t.supervisor.send(load("old()"));
    t.supervisor.send({ type: "scene", scene: scene("new()") });
    t.advance(LIMIT_MS + TICK_MS);
    const [block] = t.last().sent;
    expect(block?.body).toMatchObject({ type: "block", script: "new()" });
    const replayed = t.last().sent.find((m) => m.body.type === "load")?.body as Extract<HostMessage, { type: "load" }>;
    expect(replayed.scene.script).toBe("new()");
  });
});
