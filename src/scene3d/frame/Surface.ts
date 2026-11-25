// The GL half of the interactive picture, in the worker: a renderer on the canvas the
// shell handed over. The shell owns the canvas's layout (see Stage.ts) and says how big
// it is in CSS pixels, so this only has to match the drawing buffer to that size.

import { WebGLRenderer, type Camera, type Scene } from "three";
import type { FrameTheme } from "../protocol";
import type { CanvasSize } from "./wire";

export class Surface {
  private readonly renderer: WebGLRenderer;
  private ratio = 1;

  constructor(canvas: OffscreenCanvas, theme: FrameTheme) {
    this.renderer = new WebGLRenderer({ canvas, antialias: true });
    // The overlay is drawn on top of the scene, so neither render may clear the other.
    this.renderer.autoClear = false;
    this.applyTheme(theme);
  }

  applyTheme(theme: FrameTheme): void {
    this.renderer.setClearColor(theme.background);
  }

  resize({ width, height, pixelRatio }: CanvasSize): void {
    this.renderer.setPixelRatio(pixelRatio);
    // No style update: an OffscreenCanvas has none, the shell lays the real one out.
    this.renderer.setSize(width, height, false);
    this.ratio = width / height;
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
  }
}
