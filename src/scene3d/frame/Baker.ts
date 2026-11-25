// Draws one frame at an exact size and answers its pixels, for the movie a scene is
// baked into. It has its own renderer and canvas, so the surface is never resized,
// never loses its camera, and looks the same after a bake as before.
//
// Getting the pixels right is three decisions.
//
// Colour. The renderer outputs sRGB and the viewport's does too, so a bake looks like
// the viewport. Drawing straight to the canvas (not to a render target, which is linear
// unless told otherwise) is what keeps that true with no conversion of our own.
//
// Alpha. The canvas is created with a transparent clear and `premultipliedAlpha`. An
// antialiased edge is then stored as colour already scaled by coverage, the form the
// browser composites with, and the read-back is premultiplied. The movie wants straight
// alpha (a dark fringe appears at every edge otherwise, the colour having been darkened
// once by the renderer and again by the compositor), so each pixel is divided by its
// alpha on the way out. Fully covered and empty pixels are untouched by that.
//
// Orientation. `readPixels` starts at the bottom row; rows are swapped to run top down.
//
// The read happens in the same task as the draw, because the drawing buffer is only
// guaranteed to hold the frame until the browser next composites.

import { PerspectiveCamera, WebGLRenderer } from "three";
import type { SceneGraph } from "./SceneGraph";

export class Baker {
  private renderer: WebGLRenderer | null = null;

  /**
   * The scene as `graph` has it posed, through its camera at `width` by `height`.
   * The graph's aspect is restored afterwards; posing for the frame is the caller's.
   */
  bake(graph: SceneGraph, width: number, height: number): ArrayBuffer {
    const renderer = this.rendererOf();
    const previous = graph.aspect;
    graph.aspect = width / height;
    try {
      renderer.setSize(width, height, false);
      const gl = renderer.getContext();
      // A graphics card caps the drawing buffer and quietly gives less; a short picture
      // would be read back as the wrong shape, so refuse instead.
      if (gl.drawingBufferWidth !== width || gl.drawingBufferHeight !== height) {
        throw new Error(`this graphics card cannot draw ${width} by ${height}`);
      }
      const camera: PerspectiveCamera = graph.camera;
      renderer.clear();
      renderer.render(graph.scene, camera);
      return read(renderer, width, height);
    } finally {
      graph.aspect = previous;
    }
  }

  dispose(): void {
    this.renderer?.dispose();
    this.renderer = null;
  }

  private rendererOf(): WebGLRenderer {
    if (!this.renderer) {
      // A worker has no canvas element to ask for, and this one is never shown.
      this.renderer = new WebGLRenderer({
        canvas: new OffscreenCanvas(1, 1),
        antialias: true,
        alpha: true,
        premultipliedAlpha: true,
        preserveDrawingBuffer: false,
      });
      // One drawing-buffer pixel per picture pixel, whatever the screen's density.
      this.renderer.setPixelRatio(1);
      this.renderer.setClearColor(0x000000, 0);
    }
    return this.renderer;
  }
}

/** Premultiplied, bottom-up pixels off the GL canvas, as straight, top-down ones. */
function read(renderer: WebGLRenderer, width: number, height: number): ArrayBuffer {
  const gl = renderer.getContext();
  const raw = new Uint8Array(width * height * 4);
  gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  const out = new Uint8Array(raw.length);
  const row = width * 4;
  for (let y = 0; y < height; y++) {
    const from = (height - 1 - y) * row;
    const to = y * row;
    for (let x = 0; x < row; x += 4) {
      const alpha = raw[from + x + 3] as number;
      out[to + x + 3] = alpha;
      if (alpha === 0) continue;
      for (let c = 0; c < 3; c++) {
        out[to + x + c] = alpha === 255 ? (raw[from + x + c] as number) : Math.min(255, Math.round(((raw[from + x + c] as number) * 255) / alpha));
      }
    }
  }
  return out.buffer;
}
