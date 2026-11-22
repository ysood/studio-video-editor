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
    const dissolving = clip({ fadeIn: 6, transitionIn: { kind: "crossDissolve", cut: 0 } });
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

describe("needsRender in a managed sequence", () => {
  const managed = (tracks: Clip[][]): Sequence =>
    ({
      ...sequence([]),
      timelineColor: { space: "daVinciWideGamut", gamma: "daVinciIntermediate" },
      tracks: tracks.map((clips, i) => ({
        id: `t${i}`,
        kind: "video" as const,
        name: `V${i + 1}`,
        enabled: true,
        locked: false,
        clips,
      })),
    }) as Sequence;
  const graded = clip({
    colorNodes: [
      { id: "n", name: "Grade", enabled: true, operation: { type: "lut", path: "/a.cube" } },
    ],
  });

  it("is false where the player shows the grade by itself", () => {
    // Colour alone is the player's own table: a still laid over it would change the
    // picture a moment after the grade was set.
    expect(needsRender(managed([[graded]]), 15)).toBe(false);
    const colourEffect = { type: "color" as const, brightness: 100, contrast: 1000, saturation: 1000, gamma: 1000 };
    expect(needsRender(managed([[{ ...graded, effects: [colourEffect] }]]), 15)).toBe(false);
  });

  it("is true for what a colour table cannot carry", () => {
    const blur = { type: "blur" as const, radius: 2000 };
    expect(needsRender(managed([[{ ...graded, effects: [blur] }]]), 15)).toBe(true);
    expect(needsRender(managed([[{ ...graded, blend: "screen" }]]), 15)).toBe(true);
  });

  it("is true where more than one picture plays, which is a rendered review", () => {
    expect(needsRender(managed([[graded], [clip({ id: "b" })]]), 15)).toBe(true);
  });
});
