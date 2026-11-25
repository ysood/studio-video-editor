// The scene frame's shell: the thin page around the worker that runs the scene. It stays
// responsive whatever the script does, because it holds no scene and runs no script: it
// lays out the canvas, forwards messages, and can terminate a worker that stops
// answering (see Supervisor.ts). The page is sandboxed with an opaque origin, so the
// only thing it can reach is its parent, and the only thing that can reach it is
// anything holding its window.

import { parseHostMessage } from "../protocol";
import { spawnWorker } from "./spawn";
import { Stage } from "./Stage";
import { Supervisor } from "./Supervisor";

const host = document.getElementById("stage");
if (!host) throw new Error("scene-frame.html has no #stage");

// An opaque origin has no name to target, so "*" is the only target there is. What is
// sent is the scene's own results, to the one window that embeds this page.
const supervisor = new Supervisor({
  spawn: spawnWorker,
  post: (message, transfer = []) => window.parent.postMessage(message, "*", transfer),
  surface: () => stage.surface(),
  timers: {
    now: () => performance.now(),
    setInterval: (fn, ms) => window.setInterval(fn, ms),
    clearInterval: (handle) => window.clearInterval(handle as number),
  },
});

let attached = false;
const stage = new Stage(host, {
  resized: (size) => {
    // The first size is when there is a canvas to hand over; later ones only resize it.
    if (!attached) {
      attached = true;
      supervisor.attach();
    } else {
      supervisor.send({ type: "resize", ...size });
    }
  },
  input: (event) => supervisor.send({ type: "input", event }),
});

supervisor.start();

window.addEventListener("message", (event) => {
  if (event.source !== window.parent) return;
  // Anything that does not parse is dropped: there is no one to tell what it should
  // have been.
  const message = parseHostMessage(event.data);
  if (!message) return;
  stage.observe(message);
  supervisor.send(message);
});

window.parent.postMessage({ type: "ready" }, "*");
