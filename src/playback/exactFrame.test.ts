import { describe, expect, it } from "vitest";
import type { Clip } from "../bindings/Clip";
import type { Sequence } from "../bindings/Sequence";
import { PLAIN } from "../clip";
import { IDENTITY } from "../transform";
import { needsRender } from "./exactFrame";

const clip = (over: Partial<Clip> = {}): Clip => ({
  id: "c",
  name: "c",
  start: 10,
  duration: 20,
  enabled: true,
  link: null,
  transform: IDENTITY,
  ...PLAIN,
  source: { type: "media", mediaId: "m", sourceStart: 0 },
  ...over,
});

const sequence = (clips: Clip[], kind: "video" | "audio" = "video", enabled = true): Sequence => ({
  id: "s",
  name: "s",
  format: { width: 1920, height: 1080, frameRate: { num: 24, den: 1 }, sampleRate: 48000 },
  tracks: [{ id: "t", kind, name: "V1", enabled, locked: false, clips }],
});

describe("needsRender", () => {
  it("is false for a clip the player draws as it is", () => {
    expect(needsRender(sequence([clip()]), 15)).toBe(false);
    // A transform and a fade are things the player does draw.
    expect(needsRender(sequence([clip({ fadeIn: 5, transform: { ...IDENTITY, opacity: 500 } })]), 12)).toBe(false);
  });

  it("is true for each thing only the export draws", () => {
    const blur = { type: "blur" as const, radius: 2000 };
    expect(needsRender(sequence([clip({ effects: [blur] })]), 15)).toBe(true);
    expect(needsRender(sequence([clip({ blend: "multiply" })]), 15)).toBe(true);
    expect(needsRender(sequence([clip({ ramp: 400 })]), 15)).toBe(true);
    const grade = { brightness: 100, contrast: 1000, saturation: 1000, gamma: 1000 };
    const keyed = clip({ keyframes: [{ at: 0, transform: IDENTITY, ease: "linear", color: grade }] });
    expect(needsRender(sequence([keyed]), 15)).toBe(true);
  });

  it("is true only while a dissolve is still coming up", () => {
    const dissolving = clip({ fadeIn: 6, dissolveIn: true });
    expect(needsRender(sequence([dissolving]), 12)).toBe(true);
    expect(needsRender(sequence([dissolving]), 20)).toBe(false);
  });

  it("looks only at what is under the frame and playing", () => {
    const blurred = clip({ effects: [{ type: "blur", radius: 2000 }] });
    expect(needsRender(sequence([blurred]), 5)).toBe(false);
    expect(needsRender(sequence([blurred]), 30)).toBe(false);
    expect(needsRender(sequence([{ ...blurred, enabled: false }]), 15)).toBe(false);
    expect(needsRender(sequence([blurred], "video", false), 15)).toBe(false);
  });
});
