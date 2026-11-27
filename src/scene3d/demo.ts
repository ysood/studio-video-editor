// Dev-only page for looking at the scene frame with your own eyes. It is not an input of
// the production build (see vite.config.ts), so it never ships.

import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import { applyTheme, getTheme, initialTheme } from "../theme";
import { SceneView } from "./SceneView";
import type { Tool, ViewMode } from "./protocol";
import "../theme/base.css";
import "./demo.css";

const FPS = { num: 24, den: 1 };
const LAST_FRAME = 119;
const PICTURE = { width: 1920, height: 1080 };
const BAKE = { width: 480, height: 270 };

const SCRIPT = `// A torus the script adds, and a cube it spins by frame.
const { THREE } = ctx;
const torus = new THREE.Mesh(
  new THREE.TorusGeometry(1.4, 0.18, 16, 64),
  new THREE.MeshStandardMaterial({ color: 0xe0a030, roughness: 0.4 }),
);
torus.rotation.x = Math.PI / 2;
ctx.scene.add(torus);
return (frame) => {
  ctx.nodes.Cube.rotation.y = frame * 0.06;
  torus.position.y = Math.sin(frame * 0.15) * 0.4;
};
`;

const BROKEN_SCRIPT = "const torus = ;\n";

// The ways a script can hang the runtime. The loop guard stops the first two within its
// budget (3 s in setup, 1 s per frame) and says which line. The third has no loop for the
// guard to find, so only the worker can end it: the shell terminates it after about six
// seconds and starts another that does not run that script.
const ENDLESS_SCRIPT = "// Never finishes building.\nwhile (true) {}\n";
const SLOW_FRAME_SCRIPT = "// Builds fine, then every frame loops forever.\nreturn (frame) => {\n  for (;;) {}\n};\n";

const NO_LOOP_SCRIPT = '// One call that never returns, with no loop: only the worker can stop this.\nArray.prototype.forEach.call({ length: 2 ** 53 - 1 }, () => {});\n';

const SCRIPTS = {
  script: SCRIPT,
  broken: BROKEN_SCRIPT,
  endless: ENDLESS_SCRIPT,
  "slow frame": SLOW_FRAME_SCRIPT,
  "no loop (worker)": NO_LOOP_SCRIPT,
} as const;

const still = { x: 0, y: 0, z: 0 };
const unit = { x: 1000, y: 1000, z: 1000 };

const nodes: SceneNode[] = [
  {
    id: "node-cube",
    name: "Cube",
    kind: { type: "cube" },
    visible: true,
    transform: { position: still, rotation: still, scale: unit },
    color: { r: 90, g: 140, b: 230 },
    keyframes: [],
  },
  {
    id: "node-camera",
    name: "Camera",
    kind: { type: "camera", fov: 50_000 },
    visible: true,
    transform: {
      position: { x: 4000, y: 3000, z: 6000 },
      rotation: { x: -26_565, y: 30_807, z: 14_363 },
      scale: unit,
    },
    color: { r: 204, g: 204, b: 204 },
    keyframes: [],
  },
  {
    id: "node-sun",
    name: "Sun",
    kind: { type: "light", light: "sun", intensity: 3000 },
    visible: true,
    transform: { position: { x: 3000, y: 5000, z: 4000 }, rotation: still, scale: unit },
    color: { r: 255, g: 255, b: 255 },
    keyframes: [],
  },
];

let scene: Scene = { id: "scene-demo", name: "Demo", nodes, script: SCRIPT, background: null };

function el<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (!found) throw new Error(`demo.html has no #${id}`);
  return found as T;
}

const log = el<HTMLPreElement>("log");
function say(line: string): void {
  log.textContent = `${log.textContent ?? ""}${line}\n`;
  log.scrollTop = log.scrollHeight;
}

function group<T extends string>(host: HTMLElement, values: readonly T[], initial: T, on: (v: T) => void): void {
  const buttons = values.map((value) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = value;
    button.addEventListener("click", () => {
      for (const b of buttons) b.setAttribute("aria-pressed", String(b === button));
      on(value);
    });
    button.setAttribute("aria-pressed", String(value === initial));
    host.appendChild(button);
    return button;
  });
}

async function main(): Promise<void> {
  await applyTheme(initialTheme());
  const view = new SceneView(el("viewport"));

  view.on("status", (error) => {
    const status = el("status");
    status.dataset.error = String(error !== null);
    status.textContent = error ?? "script ok";
    say(`status: ${error ?? "ok"}`);
  });
  view.on("picked", (nodeId) => say(`picked: ${nodeId ?? "nothing"}`));
  view.on("moved", ({ nodeId, transform, final }) => {
    const p = transform.position;
    say(`moved${final ? " (final)" : ""}: ${nodeId} at ${p.x}, ${p.y}, ${p.z}`);
    if (!final) return;
    // What the workspace will do: the document changes, then the frame is told.
    scene = { ...scene, nodes: scene.nodes.map((n) => (n.id === nodeId ? { ...n, transform } : n)) };
    view.update(scene);
  });

  view.load({ scene, fps: FPS, ...PICTURE, range: { start: 0, end: LAST_FRAME }, theme: getTheme() });
  view.setTool("translate");
  view.select("node-cube");

  const seek = el<HTMLInputElement>("seek");
  seek.addEventListener("input", () => {
    el("frame").textContent = seek.value;
    view.seek(Number(seek.value));
  });

  group<Tool>(el("tools"), ["select", "translate", "rotate", "scale"], "translate", (t) => view.setTool(t));
  group<ViewMode>(el("views"), ["editor", "camera"], "editor", (v) => view.setView(v));
  group<keyof typeof SCRIPTS>(el("script"), ["script", "broken", "endless", "slow frame", "no loop (worker)"], "script", (which) => {
    scene = { ...scene, script: SCRIPTS[which] };
    view.update(scene);
  });

  el("bake").addEventListener("click", () => {
    const frame = Number(seek.value);
    const started = performance.now();
    view
      .renderFrame(frame, BAKE.width, BAKE.height)
      .then((pixels) => {
        const image = new ImageData(new Uint8ClampedArray(pixels), BAKE.width, BAKE.height);
        for (const id of ["bake-checker", "bake-white"]) {
          el<HTMLCanvasElement>(id).getContext("2d")?.putImageData(image, 0, 0);
        }
        const ms = Math.round(performance.now() - started);
        let clear = 0;
        let soft = 0;
        for (let i = 3; i < pixels.length; i += 4) {
          if (pixels[i] === 0) clear++;
          else if (pixels[i] !== 255) soft++;
        }
        const info = `frame ${frame}: ${ms} ms, ${clear} clear and ${soft} soft-edged pixels of ${pixels.length / 4}`;
        el("bake-info").textContent = info;
        say(`baked ${info}`);
      })
      .catch((error: unknown) => say(`bake failed: ${error instanceof Error ? error.message : String(error)}`));
  });
}

void main();
