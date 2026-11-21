import { describe, expect, it } from "vitest";
import type { Clip } from "../bindings/Clip";
import type { Sequence } from "../bindings/Sequence";
import { PLAIN } from "../clip";
import { IDENTITY } from "../transform";
import { playsGraded } from "./nativeViewer";

const clip = (id: string, enabled = true): Clip => ({
  id,
  name: id,
  start: 0,
  duration: 20,
  enabled,
  link: null,
  transform: IDENTITY,
  ...PLAIN,
  source: { type: "media", mediaId: "m", sourceStart: 0 },
});

const sequence = (tracks: Clip[][], managed = true): Sequence =>
  ({
    id: "s",
    name: "s",
    format: { width: 1920, height: 1080, frameRate: { num: 24, den: 1 }, sampleRate: 48000 },
    timelineColor: managed ? { space: "daVinciWideGamut", gamma: "daVinciIntermediate" } : null,
    tracks: tracks.map((clips, i) => ({
      id: `t${i}`,
      kind: "video" as const,
      name: `V${i + 1}`,
      enabled: true,
      locked: false,
      clips,
    })),
  }) as Sequence;

describe("playsGraded", () => {
  it("is true for one track of picture in a managed sequence", () => {
    expect(playsGraded(sequence([[clip("a")]]))).toBe(true);
    // An empty track, or one whose clips are all off, is not a second picture.
    expect(playsGraded(sequence([[clip("a")], [], [clip("b", false)]]))).toBe(true);
  });

  it("is false where two pictures could be showing at once", () => {
    expect(playsGraded(sequence([[clip("a")], [clip("b")]]))).toBe(false);
  });

  it("is false for a sequence that is not managed, which has no table to wear", () => {
    expect(playsGraded(sequence([[clip("a")]], false))).toBe(false);
    expect(playsGraded(null)).toBe(false);
  });
});
