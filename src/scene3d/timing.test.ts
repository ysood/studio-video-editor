import { describe, expect, it } from "vitest";
import type { Clip } from "../bindings/Clip";
import { sampleSnapshot } from "../preview/sampleProject";
import { clipRange } from "./edits";
import {
  fractionOf,
  frameAtFraction,
  keyFramesIn,
  loopedPlayhead,
  nextKey,
  playheadFor,
  playheadOnOpen,
  previousKey,
  sceneFrameAt,
} from "./timing";

const base = sampleSnapshot().project.sequences[0]!.tracks[0]!.clips[0]!;
/** A 3D layer clip placed at timeline frame 100, reading the scene from `sourceStart`. */
function clipWith(patch: Partial<Clip> & { sourceStart?: number } = {}): Clip {
  const { sourceStart = 0, ...rest } = patch;
  return {
    ...base,
    start: 100,
    duration: 48,
    speed: 1000,
    ramp: 0,
    ...rest,
    source: { type: "scene", sceneId: "s", sourceStart },
  };
}

describe("sceneFrameAt", () => {
  it("is the clip's source frame at the playhead, at normal speed", () => {
    expect(sceneFrameAt(clipWith({ sourceStart: 10 }), 100)).toBe(10);
    expect(sceneFrameAt(clipWith({ sourceStart: 10 }), 125)).toBe(35);
  });

  it("follows the clip's speed", () => {
    expect(sceneFrameAt(clipWith({ speed: 2000 }), 110)).toBe(20);
    expect(sceneFrameAt(clipWith({ speed: 500 }), 110)).toBe(5);
  });

  it("holds the first and last frame of the range for a playhead outside the clip", () => {
    const clip = clipWith({ sourceStart: 10 });
    const { start, end } = clipRange(clip);
    expect(sceneFrameAt(clip, 0)).toBe(start);
    expect(sceneFrameAt(clip, 100 + 48)).toBe(end);
    expect(sceneFrameAt(clip, 100_000)).toBe(end);
  });
});

describe("playheadFor", () => {
  it("is the exact inverse at normal speed, across the whole range", () => {
    const clip = clipWith({ sourceStart: 7 });
    const { start, end } = clipRange(clip);
    for (let frame = start; frame <= end; frame += 1) {
      expect(sceneFrameAt(clip, playheadFor(clip, frame))).toBe(frame);
    }
  });

  it("lands on the first and last frame of the clip at the range's edges", () => {
    const clip = clipWith({ sourceStart: 7 });
    const { start, end } = clipRange(clip);
    expect(playheadFor(clip, start)).toBe(clip.start);
    expect(playheadFor(clip, end)).toBe(clip.start + clip.duration - 1);
  });

  it("holds inside the range for a frame outside it", () => {
    const clip = clipWith({ sourceStart: 7 });
    expect(playheadFor(clip, -50)).toBe(clip.start);
    expect(playheadFor(clip, 10_000)).toBe(clip.start + clip.duration - 1);
  });

  it("at double speed lands on the nearest reachable frame and round trips the reachable ones", () => {
    const clip = clipWith({ speed: 2000 });
    expect(clipRange(clip)).toEqual({ start: 0, end: 95 });
    for (let frame = 0; frame <= 95; frame += 1) {
      const shown = sceneFrameAt(clip, playheadFor(clip, frame));
      expect(Math.abs(shown - frame)).toBeLessThanOrEqual(1);
      if (frame % 2 === 0) expect(shown).toBe(frame);
    }
    expect(playheadFor(clip, 95)).toBe(clip.start + 47);
  });

  it("at half speed lands on the first offset that shows the frame", () => {
    const clip = clipWith({ speed: 500 });
    expect(clipRange(clip)).toEqual({ start: 0, end: 23 });
    for (let frame = 0; frame <= 23; frame += 1) {
      expect(sceneFrameAt(clip, playheadFor(clip, frame))).toBe(frame);
    }
    expect(playheadFor(clip, 3)).toBe(clip.start + 6);
  });

  it("works for a ramped clip, whose rate is not even", () => {
    const clip = clipWith({ ramp: 500 });
    const { start, end } = clipRange(clip);
    for (let frame = start; frame <= end; frame += 1) {
      const shown = sceneFrameAt(clip, playheadFor(clip, frame));
      expect(Math.abs(shown - frame)).toBeLessThanOrEqual(3);
    }
    expect(playheadFor(clip, start)).toBe(clip.start);
  });

  it("copes with a one frame clip", () => {
    const clip = clipWith({ duration: 1 });
    expect(playheadFor(clip, 0)).toBe(clip.start);
  });
});

describe("playheadOnOpen", () => {
  const clip = clipWith();
  it("leaves a playhead inside the clip where it is", () => {
    expect(playheadOnOpen(clip, 100)).toBeNull();
    expect(playheadOnOpen(clip, 147)).toBeNull();
  });
  it("moves one outside to the clip's start", () => {
    expect(playheadOnOpen(clip, 99)).toBe(100);
    expect(playheadOnOpen(clip, 148)).toBe(100);
  });
});

describe("loopedPlayhead", () => {
  const rate = { num: 24, den: 1 };
  const clip = clipWith();
  it("advances at the sequence's rate", () => {
    expect(loopedPlayhead(clip, 100, 1000, rate)).toBe(124);
    expect(loopedPlayhead(clip, 100, 0, rate)).toBe(100);
  });
  it("loops over the clip and never leaves it", () => {
    expect(loopedPlayhead(clip, 100, 2000, rate)).toBe(100);
    expect(loopedPlayhead(clip, 140, 1000, rate)).toBe(100 + ((40 + 24) % 48));
  });
  it("follows a fractional rate and starts a stray playhead inside the clip", () => {
    expect(loopedPlayhead(clip, 100, 1001, { num: 24000, den: 1001 })).toBe(124);
    expect(loopedPlayhead(clip, 0, 0, rate)).toBe(100);
  });
});

describe("the bar", () => {
  const range = { start: 10, end: 20 };
  it("maps frames to places and back, held inside", () => {
    expect(fractionOf(10, range)).toBe(0);
    expect(fractionOf(20, range)).toBe(1);
    expect(fractionOf(15, range)).toBe(0.5);
    expect(fractionOf(99, range)).toBe(1);
    expect(frameAtFraction(0.5, range)).toBe(15);
    expect(frameAtFraction(-1, range)).toBe(10);
    expect(frameAtFraction(7, range)).toBe(20);
    expect(fractionOf(5, { start: 5, end: 5 })).toBe(0);
  });

  it("shows only the keys inside the range, and steps between them", () => {
    const keys = [4, 10, 14, 20, 300].map((at) => ({ at, transform: clipWith() as never }));
    const shown = keyFramesIn(keys, range);
    expect(shown).toEqual([10, 14, 20]);
    expect(previousKey(shown, 14)).toBe(10);
    expect(previousKey(shown, 10)).toBeNull();
    expect(nextKey(shown, 14)).toBe(20);
    expect(nextKey(shown, 20)).toBeNull();
    expect(nextKey(shown, 11)).toBe(14);
  });
});
