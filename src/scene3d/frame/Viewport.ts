// The interactive picture: a canvas, a renderer, and the layout that goes with looking
// at the scene one of two ways. In the editor view the canvas fills the frame. Through
// the scene's camera it shrinks to the picture's own shape and sits in the middle, with
// the page's background showing around it as the mask. Resizing the canvas rather than
// scissoring inside it means the pointer maps to the picture exactly, so picking and the
// gizmo need no correction for the letterbox.

import { WebGLRenderer, type Camera, type Scene } from "three";
import type { FrameTheme, ViewMode } from "../protocol";

export class Viewport {
  readonly canvas = document.createElement("canvas");
  private readonly renderer: WebGLRenderer;
  private mode: ViewMode = "editor";
  private picture = 1;
  private box = { width: 1, height: 1 };
  private ratio = 1;

  constructor(
    private readonly host: HTMLElement,
    private theme: FrameTheme,
  ) {
    this.renderer = new WebGLRenderer({ canvas: this.canvas, antialias: true });
    this.renderer.setPixelRatio(window.devicePixelRatio);
    // The overlay is drawn on top of the scene, so neither render may clear the other.
    this.renderer.autoClear = false;
    this.canvas.style.position = "absolute";
    host.appendChild(this.canvas);
    this.applyTheme(theme);
  }

  applyTheme(theme: FrameTheme): void {
    this.theme = theme;
    this.renderer.setClearColor(theme.background);
    this.paintSurround();
  }

  setView(mode: ViewMode): void {
    this.mode = mode;
    this.paintSurround();
    this.layout();
  }

  /** Width over height of the sequence's picture. */
  setPicture(aspect: number): void {
    this.picture = aspect;
    this.layout();
  }

  /** The frame's size has changed. */
  resize(width: number, height: number): void {
    this.box = { width: Math.max(1, width), height: Math.max(1, height) };
    this.layout();
  }

  /** The canvas's own width over height, which is what the orbit camera needs. */
  get aspect(): number {
    return this.ratio;
  }

  render(scene: Scene, overlay: Scene, camera: Camera): void {
    this.renderer.clear();
    this.renderer.render(scene, camera);
    this.renderer.render(overlay, camera);
  }

  dispose(): void {
    this.renderer.dispose();
    this.canvas.remove();
  }

  private paintSurround(): void {
    this.host.style.background = this.mode === "camera" ? this.theme.surround : this.theme.background;
  }

  /** Fits the canvas to the frame, or the picture to the frame. */
  private layout(): void {
    const { width, height } = this.box;
    let [w, h] = [width, height];
    if (this.mode === "camera") {
      // The largest rectangle of the picture's shape that fits.
      if (width / height > this.picture) w = height * this.picture;
      else h = width / this.picture;
    }
    const [x, y] = [(width - w) / 2, (height - h) / 2];
    Object.assign(this.canvas.style, {
      left: `${x}px`,
      top: `${y}px`,
      width: `${w}px`,
      height: `${h}px`,
    });
    this.renderer.setSize(w, h, false);
    this.ratio = w / h;
  }
}
