// The scene frame's entry point: one message port, one runtime. The page that loads this
// is sandboxed with an opaque origin, so the only thing it can reach is its parent, and
// the only thing that can reach it is anything holding its window.

import { parseHostMessage } from "../protocol";
import { Runtime } from "./Runtime";

const stage = document.getElementById("stage");
if (!stage) throw new Error("scene-frame.html has no #stage");

// An opaque origin has no name to target, so "*" is the only target there is. What is
// sent is the scene's own results, to the one window that embeds this page.
const runtime = new Runtime(stage, (message, transfer = []) => {
  window.parent.postMessage(message, "*", transfer);
});

window.addEventListener("message", (event) => {
  if (event.source !== window.parent) return;
  // Anything that does not parse is dropped: there is no one to tell what it should
  // have been.
  const message = parseHostMessage(event.data);
  if (message) runtime.handle(message);
});

window.parent.postMessage({ type: "ready" }, "*");
