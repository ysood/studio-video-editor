// Tells the shell whether a scene's script ran, so that an agent that wrote one can find
// out. Only a frame can run a script, and it says so with a `status`; the shell writes
// that down under a key that names the script as the document has it, and `query.scene`
// reads it back.
//
// The window cannot work the key out, so it asks the shell, and it only trusts the answer
// when the document did not move while it asked: a key read for one version of a scene
// would otherwise be filed with what another version did.

import type { SceneId } from "../bindings/SceneId";
import type { SceneScriptKey } from "../bindings/SceneScriptKey";
import type { ScriptKey } from "../bindings/ScriptKey";

/** The shell's side of reporting: the commands of `scenes.rs`, and the revision. */
export interface ScriptShell {
  /** The document's revision, or null when no project is open. */
  revision(): Promise<number | null>;
  keys(): Promise<SceneScriptKey[]>;
  report(key: ScriptKey, error: string | null): Promise<void>;
}

/** What one frame is running: a scene, and what its key turns out to be. */
interface Run {
  sceneId: SceneId;
  script: string;
  /** Null when the key could not be read consistently, so nothing is reported for it. */
  key: Promise<ScriptKey | null>;
  /** What the frame has said about this run, once it has said anything. */
  result?: { error: string | null };
}

export class ScriptReporter {
  private run: Run | null = null;
  private last: string | null = null;

  /** `enabled` is false where there is no shell to tell, which is a browser preview. */
  constructor(
    private readonly shell: ScriptShell,
    private readonly enabled = true,
  ) {}

  /**
   * The frame is now running `sceneId` as the document had it at `revision`, with
   * `script` as its code. A null revision says the document has already moved on, so
   * this run has no key and what the frame reports for it is dropped.
   *
   * A frame does not answer an update that leaves the script alone, so what it said of
   * the same script a moment ago is filed under the new key: the nodes changed the key,
   * not the outcome.
   */
  running(sceneId: SceneId, revision: number | null, script: string): void {
    if (!this.enabled) return;
    const previous = this.run;
    const run: Run = { sceneId, script, key: this.keyOf(sceneId, revision) };
    this.run = run;
    const carried = previous?.sceneId === sceneId && previous.script === script ? previous.result : undefined;
    if (carried) {
      void run.key.then((key) => {
        if (key && !run.result) void this.send(key, carried.error);
      });
    }
  }

  /** The frame's `status`: a script error, or null when it ran clean. */
  async status(error: string | null): Promise<void> {
    const run = this.run;
    if (!this.enabled || !run) return;
    run.result = { error };
    const key = await run.key;
    if (key) await this.send(key, error);
  }

  private async keyOf(sceneId: SceneId, revision: number | null): Promise<ScriptKey | null> {
    if (revision === null) return null;
    try {
      if ((await this.shell.revision()) !== revision) return null;
      const keys = await this.shell.keys();
      if ((await this.shell.revision()) !== revision) return null;
      return keys.find((k) => k.sceneId === sceneId)?.key ?? null;
    } catch {
      return null;
    }
  }

  private async send(key: ScriptKey, error: string | null): Promise<void> {
    const signature = `${key}\n${error ?? ""}`;
    if (signature === this.last) return;
    this.last = signature;
    try {
      await this.shell.report(key, error);
    } catch {
      // A report is a courtesy to an agent, not worth an error toast. Forgetting it was
      // sent lets the next status try again.
      if (this.last === signature) this.last = null;
    }
  }
}
