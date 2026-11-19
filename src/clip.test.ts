import { describe, expect, it } from "vitest";
import type { Clip } from "./bindings/Clip";
import { PLAIN, fadeLevel, gainFactor, isPlain, previewFilter, sourceFrameAt, sourceFrames, timelineFrames } from "./clip";
import { IDENTITY } from "./transform";

const clip = (over: Partial<Clip> = {}): Clip => ({
  id: "c",
  name: "c",
  start: 100,
  duration: 50,
  enabled: true,
  link: null,
  transform: IDENTITY,
  ...PLAIN,
  source: { type: "media", mediaId: "m", sourceStart: 10 },
  ...over,
});

describe("speed arithmetic agrees with the core", () => {
  // The same cases as `source_frames` and `timeline_frames` in model.rs.
  it("reads more media in the same time when faster, rounding up", () => {
    expect(sourceFrames(48, 1000)).toBe(48);
    expect(sourceFrames(48, 2000)).toBe(96);
    expect(sourceFrames(3, 1500)).toBe(5);
    expect(sourceFrames(48, 500)).toBe(24);
  });

  it("fills less timeline when faster, rounding down", () => {
    expect(timelineFrames(96, 2000)).toBe(48);
    expect(timelineFrames(5, 1500)).toBe(3);
    expect(timelineFrames(24, 500)).toBe(48);
  });

  it("never lets the two disagree about whether a clip fits", () => {
    for (const speed of [100, 333, 500, 1000, 1500, 2000, 16000]) {
      for (const source of [1, 7, 48, 1001]) {
        expect(sourceFrames(timelineFrames(source, speed), speed)).toBeLessThanOrEqual(source);
      }
    }
  });

  it("finds the media frame under a point in the clip", () => {
    expect(sourceFrameAt(clip(), 0)).toBe(10);
    expect(sourceFrameAt(clip(), 20)).toBe(30);
    expect(sourceFrameAt(clip({ speed: 2000 }), 20)).toBe(50);
    expect(sourceFrameAt(clip({ speed: 500 }), 21)).toBe(20);
  });
});

describe("fadeLevel", () => {
  it("is all there when the clip has no fades", () => {
    expect(fadeLevel(clip(), 100)).toBe(1);
    expect(fadeLevel(clip(), 149)).toBe(1);
  });

  it("comes up from nothing over the fade in", () => {
    const c = clip({ fadeIn: 10 });
    expect(fadeLevel(c, 100)).toBe(0);
    expect(fadeLevel(c, 105)).toBe(0.5);
    expect(fadeLevel(c, 110)).toBe(1);
  });

  it("goes down to nothing over the fade out", () => {
    const c = clip({ fadeOut: 10 });
    expect(fadeLevel(c, 139)).toBe(1);
    expect(fadeLevel(c, 145)).toBe(0.5);
    expect(fadeLevel(c, 149)).toBeCloseTo(0.1);
  });
});

describe("gainFactor", () => {
  it("turns decibels into a multiplier", () => {
    expect(gainFactor(0)).toBe(1);
    expect(gainFactor(-6000)).toBeCloseTo(0.501, 3);
    expect(gainFactor(6000)).toBeCloseTo(1.995, 3);
    expect(gainFactor(-60000)).toBeCloseTo(0.001, 3);
  });
});

describe("previewFilter", () => {
  it("is empty for a clip with nothing on it", () => {
    expect(previewFilter(clip())).toBe("");
    expect(isPlain(clip())).toBe(true);
  });

  it("approximates a grade and a blur, and says nothing for what CSS cannot do", () => {
    const c = clip({
      effects: [
        { type: "denoise", strength: 500 },
        { type: "color", brightness: 100, contrast: 1200, saturation: 0, gamma: 1000 },
        { type: "blur", radius: 2500 },
      ],
    });
    expect(previewFilter(c)).toBe("brightness(1.100) contrast(1.200) saturate(0.000) blur(2.50px)");
    expect(isPlain(c)).toBe(false);
  });
});
