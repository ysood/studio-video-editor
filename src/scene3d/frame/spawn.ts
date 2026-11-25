// Starts the runtime's worker. Kept in a file of its own, away from the logic that is
// tested in node, because `?worker&url` is a Vite import that only a bundler resolves.
//
// The frame's origin is opaque, so a script at the worker's own URL is cross-origin and
// `new Worker(url)` is refused. A blob worker is same-origin, so the worker is a blob
// that imports the real chunk: from the dev server in `vite`, and in a build from
// /assets/, the one directory the scene protocol serves.
//
// The import is a dynamic one on purpose. A static import belongs to the worker's own
// module graph, which WebKit holds to `worker-src` (blob only, and it stays that way);
// a dynamic import is an ordinary script load, held to `script-src`, which already
// names the scene protocol. Seen in the built app: the static form does not load.
//
// A dynamic import finishes after the worker has started taking messages, so the blob
// keeps what arrives until the chunk has set its own handler, then hands it over. A
// chunk that will not load is thrown where the page's `onerror` can hear it.

import workerUrl from "./worker.ts?worker&url";
import type { WorkerLike } from "./Supervisor";

export function spawnWorker(): WorkerLike {
  const absolute = new URL(workerUrl, import.meta.url).href;
  const source = new Blob([bootstrap(absolute)], { type: "text/javascript" });
  const blobUrl = URL.createObjectURL(source);
  // The blob is not revoked: a module worker fetches it after this returns, and a
  // few bytes per start is a better price than a worker that sometimes does not load.
  // WorkerLike names only the members the supervisor uses, with events as plain data.
  return new Worker(blobUrl, { type: "module" }) as unknown as WorkerLike;
}

/** The blob's whole source. It runs in the worker, so it is text here. */
function bootstrap(chunk: string): string {
  return [
    "const held = [];",
    "self.onmessage = (event) => held.push(event);",
    `import(${JSON.stringify(chunk)}).then(`,
    "  () => { for (const event of held) self.onmessage(event); },",
    "  (error) => setTimeout(() => { throw error; }),",
    ");",
  ].join("\n");
}
