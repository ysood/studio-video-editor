// The worker's entry: the scene runtime, driven by the shell's messages. It answers each
// one with an ack once it has been handled, which is how the shell knows the worker is
// alive and not stuck in the script.

import { Runtime } from "./Runtime";
import type { FromWorker, ToWorker } from "./wire";

/** The few members of a worker's global scope this file uses (tsconfig has only the DOM lib). */
interface WorkerScope {
  postMessage(message: FromWorker, transfer?: Transferable[]): void;
  onmessage: ((event: { data: ToWorker }) => void) | null;
}

const scope = self as unknown as WorkerScope;

// TransformControls reads `document.pointerLockElement` as a bare global when a drag
// starts, and a worker has no document. This is the only place one is invented.
(globalThis as { document?: unknown }).document = { pointerLockElement: null };

const runtime = new Runtime((message, transfer = []) => scope.postMessage(message, transfer));

scope.onmessage = ({ data }) => {
  try {
    runtime.handle(data.body);
  } finally {
    // Even a handler that threw has finished, and the shell must hear that.
    scope.postMessage({ type: "ack", seq: data.seq });
  }
};
