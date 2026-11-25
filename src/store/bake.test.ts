import { beforeEach, describe, expect, it } from "vitest";
import type { BakeRequest } from "../bindings/BakeRequest";
import type { BakeStatus } from "../bindings/BakeStatus";
import { unbaked, useBake } from "./bake";

const status = (key: string, sceneId: string, sequenceId: string, ready: boolean): BakeStatus => {
  const request: BakeRequest = {
    key,
    sceneId,
    sequenceId,
    width: 1920,
    height: 1080,
    frameRate: { num: 24, den: 1 },
    frames: 48,
  };
  return { request, ready };
};

describe("unbaked", () => {
  const needed = [status("a", "s1", "q1", false), status("b", "s2", "q1", true), status("c", "s3", "q2", false)];

  it("lists the layers of one sequence whose movie is not ready, at nothing when they wait", () => {
    expect([...unbaked(needed, null, "q1")]).toEqual([["s1", 0]]);
  });

  it("gives the one being drawn its progress", () => {
    const active = { key: "a", sceneId: "s1", sequenceId: "q1", fraction: 0.4 };
    expect(unbaked(needed, active, "q1").get("s1")).toBe(0.4);
  });

  it("says nothing about another sequence's layers", () => {
    expect(unbaked(needed, null, "q2").has("s1")).toBe(false);
    expect(unbaked(needed, null, "q2").has("s3")).toBe(true);
  });
});

describe("landing", () => {
  beforeEach(() => useBake.setState({ needed: [], active: null, revision: 0, own: new Set() }));

  it("counts a movie this window finished, and does not count the shell's event for it again", () => {
    const { landed } = useBake.getState();
    landed("a", "own");
    landed("a", "event");
    expect(useBake.getState().revision).toBe(1);
  });

  it("counts a movie from elsewhere", () => {
    useBake.getState().landed("a", "event");
    expect(useBake.getState().revision).toBe(1);
  });

  it("marks the layer ready, so the timeline stops saying it is baking", () => {
    useBake.setState({ needed: [status("a", "s1", "q1", false)] });
    useBake.getState().landed("a", "own");
    expect(unbaked(useBake.getState().needed, null, "q1").size).toBe(0);
  });
});
