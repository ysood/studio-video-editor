import { describe, expect, it } from "vitest";
import type { ChatToolRun } from "../bindings/ChatToolRun";
import { withThought, withTool, type Entry } from "./chat-store";

const run = (over: Partial<ChatToolRun>): ChatToolRun => ({
  id: "call_1",
  tool: "timeline.split",
  title: "Split clips",
  running: true,
  ok: true,
  detail: null,
  ...over,
});

describe("withTool", () => {
  it("puts a call up as it starts and finishes the same row when it ends", () => {
    const started = withTool([], run({}));
    expect(started).toEqual([expect.objectContaining({ kind: "did", id: "call_1", running: true })]);
    const finished = withTool(started, run({ running: false, ok: false, detail: "the clip is locked" }));
    expect(finished).toHaveLength(1);
    expect(finished[0]).toEqual(
      expect.objectContaining({ running: false, ok: false, detail: "the clip is locked" }),
    );
  });

  it("keeps two calls apart by their ids", () => {
    const both = withTool(withTool([], run({})), run({ id: "call_2", tool: "query.clips" }));
    expect(both.map((e) => e.kind === "did" && e.id)).toEqual(["call_1", "call_2"]);
  });
});

describe("withThought", () => {
  it("files what was worked out as one folded entry, and nothing when there was none", () => {
    const before: Entry[] = [{ kind: "said", from: "you", text: "cut at 15s" }];
    expect(withThought(before, "  \n ")).toBe(before);
    expect(withThought(before, "**Finding the clip**\n\nIt spans 0 to 40 s.")).toEqual([
      ...before,
      { kind: "thought", text: "**Finding the clip**\n\nIt spans 0 to 40 s." },
    ]);
  });
});
