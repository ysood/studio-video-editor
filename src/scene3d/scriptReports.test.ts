import { describe, expect, it } from "vitest";
import type { SceneScriptKey } from "../bindings/SceneScriptKey";
import { ScriptReporter, type ScriptShell } from "./scriptReports";

/** A shell in the test's hands: the document's revision and keys, and what was reported. */
function setup(enabled = true) {
  const state = {
    revision: 1 as number | null,
    keys: [{ sceneId: "s1", key: "aa" }] as SceneScriptKey[],
    sent: [] as [string, string | null][],
    /** Runs between the two revision reads, to move the document mid-read. */
    between: null as null | (() => void),
  };
  let reads = 0;
  const shell: ScriptShell = {
    revision: async () => {
      reads += 1;
      if (reads % 2 === 0) state.between?.();
      return state.revision;
    },
    keys: async () => state.keys,
    report: async (key, error) => void state.sent.push([key, error]),
  };
  return { state, reporter: new ScriptReporter(shell, enabled) };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("ScriptReporter", () => {
  it("reports an error under the key of the scene the frame loaded", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", 1, "code");
    await reporter.status("boom (line 2)");
    expect(state.sent).toEqual([["aa", "boom (line 2)"]]);
  });

  it("reports a clean run as no error", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", 1, "code");
    await reporter.status(null);
    expect(state.sent).toEqual([["aa", null]]);
  });

  it("drops a status when the document was not the one the frame loaded", async () => {
    const { state, reporter } = setup();
    state.revision = 2;
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    expect(state.sent).toEqual([]);
  });

  it("drops a status when the document moves while the key is being read", async () => {
    const { state, reporter } = setup();
    state.between = () => (state.revision = 2);
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    expect(state.sent).toEqual([]);
  });

  it("drops a status for a frame whose scene had already been replaced", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", null, "code");
    await reporter.status("boom");
    expect(state.sent).toEqual([]);
  });

  it("does not resend an identical report, and does send a different one", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    await reporter.status("boom");
    await reporter.status(null);
    expect(state.sent).toEqual([
      ["aa", "boom"],
      ["aa", null],
    ]);
  });

  it("files what the frame said of an unchanged script under the new key after an update", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    state.revision = 2;
    state.keys = [{ sceneId: "s1", key: "bb" }];
    reporter.running("s1", 2, "code");
    await settle();
    expect(state.sent).toEqual([
      ["aa", "boom"],
      ["bb", "boom"],
    ]);
  });

  it("does not carry a result over to a script that changed", async () => {
    const { state, reporter } = setup();
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    state.revision = 2;
    state.keys = [{ sceneId: "s1", key: "bb" }];
    reporter.running("s1", 2, "fixed");
    await settle();
    expect(state.sent).toEqual([["aa", "boom"]]);
    await reporter.status(null);
    expect(state.sent[1]).toEqual(["bb", null]);
  });

  it("sends nothing where there is no shell", async () => {
    const { state, reporter } = setup(false);
    reporter.running("s1", 1, "code");
    await reporter.status("boom");
    expect(state.sent).toEqual([]);
  });

  it("sends nothing for a scene the shell does not know", async () => {
    const { state, reporter } = setup();
    reporter.running("gone", 1, "code");
    await reporter.status("boom");
    expect(state.sent).toEqual([]);
  });
});
