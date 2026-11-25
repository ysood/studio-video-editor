// Owns the scene runtime's worker from the page's main thread, and is the reason a
// script that never returns cannot hang the app. The loop guard stops most scripts with
// a line number, but a single call that does not come back (a catastrophic regular
// expression, a huge repeat) cannot be interrupted from inside. This can: it counts the
// messages the worker has not answered, and when one has been silent for longer than
// any script is allowed to run, it terminates the worker and starts a fresh one that is
// told not to run that script.
//
// It has no DOM and no real timers of its own, so a fake worker and a fake clock drive
// it in tests.

import type { FrameMessage, HostMessage } from "../protocol";
import { FRAME_BUDGET_MS, SETUP_BUDGET_MS } from "./budgets";
import type { CanvasSize, FromWorker, ToWorker, WorkerBody } from "./wire";

/** Longest a worker may take to answer one message: a setup and a frame, and some slack. */
export const LIMIT_MS = SETUP_BUDGET_MS + FRAME_BUDGET_MS + 2000;
export const TICK_MS = 1000;
/** A tick this many intervals late means the page itself was stalled, not the worker. */
const STALL_TICKS = 3;

export interface WorkerLike {
  postMessage(message: ToWorker, transfer?: Transferable[]): void;
  terminate(): void;
  onmessage: ((event: { data: unknown }) => void) | null;
  onerror: ((event: unknown) => void) | null;
}

export interface Timers {
  now(): number;
  setInterval(fn: () => void, ms: number): unknown;
  clearInterval(handle: unknown): void;
}

export interface StageSurface extends CanvasSize {
  canvas: OffscreenCanvas;
}

export interface SupervisorOptions {
  spawn(): WorkerLike;
  /** To the host, untouched. */
  post(message: FrameMessage, transfer?: Transferable[]): void;
  /** A fresh canvas and its size, or null while the shell has nothing visible. */
  surface(): StageSurface | null;
  timers: Timers;
}

interface Pending {
  seq: number;
  body: WorkerBody;
  /** A render the worker has already answered, so it must not be answered twice. */
  answered: boolean;
}

type Load = Extract<HostMessage, { type: "load" }>;

export class Supervisor {
  private worker: WorkerLike | null = null;
  private seq = 0;
  private pending: Pending[] = [];
  private lastProgress = 0;
  private lastTick = 0;
  private acked = false;
  private ticker: unknown = null;
  /** True after giving up: nothing is respawned until the next load. */
  private stopped = false;
  private blocked: string | null = null;

  private loaded: Load | null = null;
  private view: HostMessage | null = null;
  private tool: HostMessage | null = null;
  private select: HostMessage | null = null;
  private seek: HostMessage | null = null;

  constructor(private readonly options: SupervisorOptions) {}

  start(): void {
    const { timers } = this.options;
    this.lastTick = timers.now();
    this.ticker = timers.setInterval(() => this.tick(), TICK_MS);
    if (!this.boot()) this.giveUp(SPAWN_FAILED);
  }

  dispose(): void {
    if (this.ticker !== null) this.options.timers.clearInterval(this.ticker);
    this.ticker = null;
    this.worker?.terminate();
    this.worker = null;
  }

  /** Hands the worker a canvas, once the shell has one to give. */
  attach(): void {
    if (!this.worker) return;
    const surface = this.options.surface();
    if (!surface) return;
    const { canvas, ...size } = surface;
    this.deliver({ type: "surface", canvas }, [canvas]);
    this.deliver({ type: "resize", ...size });
  }

  send(body: WorkerBody, transfer: Transferable[] = []): void {
    this.remember(body);
    if (this.stopped) {
      if (body.type === "load") return this.restart();
      if (body.type === "render") this.fail(body.id, STOPPED);
      return;
    }
    this.deliver(body, transfer);
  }

  /** A scene loaded after the supervisor gave up is a fresh start, with a new worker. */
  private restart(): void {
    this.stopped = false;
    if (!this.boot()) return this.giveUp(SPAWN_FAILED);
    this.attach();
    this.replay();
  }

  private remember(body: WorkerBody): void {
    switch (body.type) {
      case "load":
        this.loaded = body;
        break;
      case "scene":
        if (this.loaded) this.loaded = { ...this.loaded, scene: body.scene };
        break;
      case "view":
        this.view = body;
        break;
      case "tool":
        this.tool = body;
        break;
      case "select":
        this.select = body;
        break;
      case "seek":
        this.seek = body;
        break;
    }
  }

  private deliver(body: WorkerBody, transfer: Transferable[] = []): void {
    const worker = this.worker;
    if (!worker) return;
    const seq = ++this.seq;
    // The clock for this message starts now only if nothing older is already running it.
    if (this.pending.length === 0) this.lastProgress = this.options.timers.now();
    this.pending.push({ seq, body, answered: false });
    worker.postMessage({ seq, body }, transfer);
  }

  private boot(): boolean {
    let worker: WorkerLike;
    try {
      worker = this.options.spawn();
    } catch {
      return false;
    }
    this.worker = worker;
    this.acked = false;
    worker.onmessage = (event) => {
      if (worker === this.worker) this.receive(event.data as FromWorker);
    };
    worker.onerror = (event) => {
      // A worker that fails before it has answered anything cannot run at all (its code
      // did not load), so a second one would fail the same way. What it says is passed
      // on, because nothing else can see inside it.
      if (worker === this.worker && !this.acked) this.giveUp(`${NO_START} ${describe(event)}`.trim());
    };
    if (this.blocked !== null) this.deliver({ type: "block", script: this.blocked, reason: hungReason() });
    return true;
  }

  private receive(message: FromWorker): void {
    if (message.type === "ack") {
      this.acked = true;
      this.lastProgress = this.options.timers.now();
      this.pending = this.pending.filter((p) => p.seq !== message.seq);
      return;
    }
    if (message.type === "rendered" || message.type === "renderFailed") {
      const answered = this.pending.find((p) => p.body.type === "render" && p.body.id === message.id);
      if (answered) answered.answered = true;
    }
    this.options.post(message, message.type === "rendered" ? [message.pixels] : []);
  }

  private tick(): void {
    const now = this.options.timers.now();
    const gap = now - this.lastTick;
    this.lastTick = now;
    if (gap > TICK_MS * STALL_TICKS) {
      // WebKit suspends a hidden page. Acks may be waiting in a queue that has not been
      // delivered yet, so nothing can be judged until the page has run for a while.
      this.lastProgress = now;
      return;
    }
    if (this.stopped || !this.worker) return;
    // A hang outside any message (a script callback run during a draw) shows up as a
    // ping nobody answers.
    if (this.pending.length === 0) return this.deliver({ type: "ping" });
    if (now - this.lastProgress > LIMIT_MS) this.recover();
  }

  /** The worker has hung: replace it, and keep its script from running again. */
  private recover(): void {
    const pending = this.pending;
    this.pending = [];
    this.worker?.terminate();
    this.worker = null;
    const script = this.loaded?.scene.script ?? "";
    // Blocking the same script again would change nothing, and with no script the hang
    // is not the script's.
    if (script === "" || script === this.blocked) return this.giveUp(STOPPED, pending);
    this.blocked = script;
    // Said before any render is failed, the order a script error has inside a worker:
    // a bake that ends on the failure has then already heard why.
    this.options.post({ type: "status", error: hungReason() });
    if (!this.boot()) return this.giveUp(SPAWN_FAILED, pending);
    this.attach();
    this.replay();
    // The oldest message is the one that hung; the replay already covers it, but a
    // render has a caller waiting for an answer.
    const [hung, ...rest] = pending;
    if (hung?.body.type === "render" && !hung.answered) this.fail(hung.body.id, hungReason());
    for (const p of rest) {
      if (p.body.type === "render" && !p.answered) this.deliver(p.body);
    }
  }

  /** The remembered state, so a new worker shows what the old one did. */
  private replay(): void {
    for (const body of [this.loaded, this.view, this.tool, this.select, this.seek]) {
      if (body) this.deliver(body);
    }
  }

  private giveUp(reason: string, pending: Pending[] = this.pending): void {
    this.stopped = true;
    this.pending = [];
    this.worker?.terminate();
    this.worker = null;
    this.options.post({ type: "status", error: reason });
    for (const p of pending) {
      if (p.body.type === "render" && !p.answered) this.fail(p.body.id, reason);
    }
  }

  private fail(id: string, error: string): void {
    this.options.post({ type: "renderFailed", id, error });
  }
}

const SPAWN_FAILED = "The 3D view could not start its worker.";
const NO_START = "The 3D view's worker could not load.";
const STOPPED = "The 3D view stopped because its script did not return.";

/** The words of a worker's error event, when it has any. */
function describe(event: unknown): string {
  const message = (event as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message : "";
}

function hungReason(): string {
  return `The script did not return and was stopped (no answer for ${LIMIT_MS} ms).`;
}
