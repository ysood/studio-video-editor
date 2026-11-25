// The DOM half of the interactive picture, on the shell's main thread: the canvas the
// worker draws on, where it sits, and the pointer and keys that reach it. In the editor
// view the canvas fills the frame. Through the scene's camera it shrinks to the
// picture's own shape and sits in the middle, with the page's background showing around
// it as the mask. Resizing the canvas rather than scissoring inside it means the pointer
// maps to the picture exactly, so picking and the gizmo need no correction for the
// letterbox.
//
// A canvas can be handed to a worker only once, so each surface() is a new element. The
// shell makes none until the stage has a size: the hidden bake frame may never have one,
// and then the worker only bakes.

import type { FrameTheme, HostMessage, ViewMode } from "../protocol";
import type { StageSurface } from "./Supervisor";
import type { CanvasSize, WireInput } from "./wire";

export interface StageHooks {
  /** The canvas's size changed, or it first has one. */
  resized(size: CanvasSize): void;
  input(event: WireInput): void;
}

const POINTER_EVENTS = ["pointerdown", "pointermove", "pointerup", "pointercancel"] as const;

type Source = PointerEvent | WheelEvent | MouseEvent | KeyboardEvent;

export class Stage {
  private canvas: HTMLCanvasElement | null = null;
  private mode: ViewMode = "editor";
  private picture = 1;
  private theme: FrameTheme | null = null;
  private box = { width: 0, height: 0 };
  private reported: CanvasSize | null = null;

  constructor(
    private readonly host: HTMLElement,
    private readonly hooks: StageHooks,
  ) {
    new ResizeObserver(() => this.measure()).observe(host);
    window.addEventListener("keydown", (e) => {
      if (this.canvas) hooks.input(this.wire("keydown", e, null));
    });
    // No first measure here: the observer reports the initial size on its own, which
    // is after the shell has finished wiring the stage to the worker.
  }

  /** Learns the view, the picture's shape and the colours from what the host says. */
  observe(message: HostMessage): void {
    if (message.type === "load") {
      this.theme = message.theme;
      this.picture = message.width / message.height;
    } else if (message.type === "view") {
      this.mode = message.view;
    } else {
      return;
    }
    this.paintSurround();
    this.layout();
  }

  /** A new canvas, handed over for good, or null while there is nothing to draw on. */
  surface(): StageSurface | null {
    if (this.box.width === 0 || this.box.height === 0) return null;
    this.canvas?.remove();
    const canvas = document.createElement("canvas");
    canvas.style.position = "absolute";
    this.listen(canvas);
    this.host.appendChild(canvas);
    this.canvas = canvas;
    this.layout();
    return { canvas: canvas.transferControlToOffscreen(), ...this.size() };
  }

  private measure(): void {
    this.box = { width: this.host.clientWidth, height: this.host.clientHeight };
    this.layout();
  }

  private paintSurround(): void {
    if (!this.theme) return;
    this.host.style.background = this.mode === "camera" ? this.theme.surround : this.theme.background;
  }

  /** The canvas's rectangle inside the frame, in CSS pixels. */
  private rect(): { x: number; y: number; width: number; height: number } {
    const { width, height } = this.box;
    let [w, h] = [width, height];
    if (this.mode === "camera") {
      // The largest rectangle of the picture's shape that fits.
      if (width / height > this.picture) w = height * this.picture;
      else h = width / this.picture;
    }
    return { x: (width - w) / 2, y: (height - h) / 2, width: w, height: h };
  }

  private size(): CanvasSize {
    const { width, height } = this.rect();
    return { width, height, pixelRatio: window.devicePixelRatio };
  }

  private layout(): void {
    if (this.box.width === 0 || this.box.height === 0) return;
    const { x, y, width, height } = this.rect();
    if (this.canvas) {
      Object.assign(this.canvas.style, { left: `${x}px`, top: `${y}px`, width: `${width}px`, height: `${height}px` });
    }
    const size = this.size();
    const last = this.reported;
    if (last && last.width === size.width && last.height === size.height && last.pixelRatio === size.pixelRatio) return;
    this.reported = size;
    this.hooks.resized(size);
  }

  private listen(canvas: HTMLCanvasElement): void {
    for (const type of POINTER_EVENTS) {
      canvas.addEventListener(type, (e) => {
        // The worker sees the pointer only through these messages, so a drag that leaves
        // the canvas must stay captured here.
        if (type === "pointerdown") canvas.setPointerCapture(e.pointerId);
        this.hooks.input(this.wire(type, e, canvas));
      });
    }
    canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        this.hooks.input(this.wire("wheel", e, canvas));
      },
      { passive: false },
    );
    canvas.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      this.hooks.input(this.wire("contextmenu", e, canvas));
    });
  }

  /** The fields three.js's controls read, with coordinates from the canvas's top left. */
  private wire(type: WireInput["type"], e: Source, canvas: HTMLElement | null): WireInput {
    const origin = canvas?.getBoundingClientRect();
    const mouse = e instanceof MouseEvent ? e : null;
    const x = mouse ? mouse.clientX - (origin?.left ?? 0) : 0;
    const y = mouse ? mouse.clientY - (origin?.top ?? 0) : 0;
    return {
      type,
      clientX: x,
      clientY: y,
      pageX: x,
      pageY: y,
      button: mouse?.button ?? 0,
      pointerId: e instanceof PointerEvent ? e.pointerId : 0,
      pointerType: e instanceof PointerEvent ? e.pointerType : "mouse",
      ctrlKey: e.ctrlKey,
      metaKey: e.metaKey,
      shiftKey: e.shiftKey,
      altKey: e.altKey,
      deltaY: e instanceof WheelEvent ? e.deltaY : 0,
      deltaMode: e instanceof WheelEvent ? e.deltaMode : 0,
      key: e instanceof KeyboardEvent ? e.key : "",
      code: e instanceof KeyboardEvent ? e.code : "",
      repeat: e instanceof KeyboardEvent ? e.repeat : false,
    };
  }
}
