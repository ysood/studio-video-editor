import type { TransitionKind } from "../bindings/TransitionKind";
import { describe, expect, it } from "vitest";
import type { Clip } from "../bindings/Clip";
import type { Project } from "../bindings/Project";
import type { Track } from "../bindings/Track";
import { PLAIN } from "../clip";
import { IDENTITY } from "../transform";
import { audioAt, sequenceEnd, videoAt, videoStackAt } from "./resolve";

const clip = (id: string, start: number, duration: number, sourceStart = 0): Clip => ({
  id,
  name: id,
  start,
  duration,
  enabled: true,
  link: null,
  transform: IDENTITY,
  ...PLAIN,
  source: { type: "media", mediaId: "m", sourceStart },
});

const track = (id: string, kind: "video" | "audio", clips: Clip[], enabled = true): Track => ({
  id,
  kind,
  name: id,
  enabled,
  locked: false,
  clips,
});

function project(tracks: Track[]): Project {
  return {
    schemaVersion: 1,
    id: "p",
    name: "p",
    scenes: [],
    media: [
      {
        id: "m",
        name: "m.mov",
        path: "/m.mov",
        kind: "video",
        durationUs: 100_000_000,
        video: { width: 1920, height: 1080, frameRate: { num: 24, den: 1 }, codec: "h264" },
        audio: { sampleRate: 48000, channels: 2, codec: "aac" },
        fingerprint: { sizeBytes: 1, modifiedUnixMs: 0 },
        proxy: null,
      },
    ],
    sequences: [{
      id: "s",
      name: "s",
      format: { width: 1920, height: 1080, frameRate: { num: 24, den: 1 }, sampleRate: 48000 },
      tracks,
    }],
  };
}

describe("videoAt", () => {
  it("prefers the highest enabled video track", () => {
    const p = project([track("v1", "video", [clip("low", 0, 48)]), track("v2", "video", [clip("high", 24, 24)])]);
    expect(videoAt(p, p.sequences[0]!, 10)?.clip.id).toBe("low");
    expect(videoAt(p, p.sequences[0]!, 30)?.clip.id).toBe("high");
  });

  it("skips disabled tracks", () => {
    const p = project([track("v1", "video", [clip("low", 0, 48)]), track("v2", "video", [clip("high", 0, 48)], false)]);
    expect(videoAt(p, p.sequences[0]!, 10)?.clip.id).toBe("low");
  });

  it("maps the playhead into source seconds", () => {
    const p = project([track("v1", "video", [clip("c", 24, 48, 12)])]);
    expect(videoAt(p, p.sequences[0]!, 36)?.sourceSeconds).toBe(1);
    expect(videoAt(p, p.sequences[0]!, 72)).toBeNull();
  });
});

describe("videoStackAt", () => {
  it("returns every enabled video clip, lowest track first", () => {
    const p = project([
      track("v1", "video", [clip("low", 0, 48)]),
      track("v2", "video", [clip("high", 24, 24)]),
    ]);
    // A covered clip is kept: the one on top may be scaled or faded, and then this one
    // has to show through.
    expect(videoStackAt(p, p.sequences[0]!, 30).map((a) => a.clip.id)).toEqual(["low", "high"]);
    expect(videoStackAt(p, p.sequences[0]!, 10).map((a) => a.clip.id)).toEqual(["low"]);
  });

  it("leaves out disabled tracks", () => {
    const p = project([
      track("v1", "video", [clip("low", 0, 48)]),
      track("v2", "video", [clip("high", 0, 48)], false),
    ]);
    expect(videoStackAt(p, p.sequences[0]!, 10).map((a) => a.clip.id)).toEqual(["low"]);
  });

  it("is empty where nothing plays", () => {
    const p = project([track("v1", "video", [clip("c", 24, 24)])]);
    expect(videoStackAt(p, p.sequences[0]!, 0)).toEqual([]);
  });
});

describe("audioAt", () => {
  it("returns every enabled audio clip under the playhead", () => {
    const p = project([
      track("a1", "audio", [clip("x", 0, 48)]),
      track("a2", "audio", [clip("y", 0, 48)]),
      track("a3", "audio", [clip("z", 0, 48)], false),
    ]);
    expect(audioAt(p, p.sequences[0]!, 5).map((a) => a.clip.id)).toEqual(["x", "y"]);
  });
});

describe("sequenceEnd", () => {
  it("is the end of the last clip", () => {
    expect(sequenceEnd(project([track("v1", "video", [clip("a", 10, 20)])]).sequences[0]!)).toBe(30);
    expect(sequenceEnd(project([]).sequences[0]!)).toBe(0);
  });
});

describe("a dissolve", () => {
  const cut = (dissolveIn: boolean, kind: TransitionKind = "crossDissolve"): Project =>
    project([
      track("v1", "video", [
        clip("a", 0, 48),
        { ...clip("b", 48, 48), fadeIn: 24, transitionIn: dissolveIn ? { kind, cut: 0 } : null },
      ]),
    ]);

  it("holds the clip before on underneath while the next comes up", () => {
    const p = cut(true);
    const stack = videoStackAt(p, p.sequences[0]!, 60);
    expect(stack.map((a) => a.clip.id)).toEqual(["a", "b"]);
    // The held clip is reading media past its own end, and is whole; the one coming
    // up is half way.
    expect(stack[0]!.sourceSeconds).toBeCloseTo(60 / 24);
    expect(stack[0]!.level).toBe(1);
    expect(stack[1]!.level).toBe(0.5);
  });

  it("is over once the fade is", () => {
    const p = cut(true);
    expect(videoStackAt(p, p.sequences[0]!, 72).map((a) => a.clip.id)).toEqual(["b"]);
  });

  it("draws a wipe as an edge across the later clip, with both whole", () => {
    const p = cut(true, "wipeLeft");
    const stack = videoStackAt(p, p.sequences[0]!, 60);
    expect(stack.map((a) => a.level)).toEqual([1, 1]);
    // Half way: the later clip shows on the right half of the frame.
    expect(stack[1]!.look?.inset).toEqual([0, 0, 0, 0.5]);
  });

  it("moves both pictures for a push", () => {
    const p = cut(true, "pushLeft");
    const stack = videoStackAt(p, p.sequences[0]!, 54);
    expect(stack[0]!.look?.shift).toEqual([-0.25, 0]);
    expect(stack[1]!.look?.shift).toEqual([0.75, 0]);
  });

  it("is a plain fade when the clip is not marked as dissolving", () => {
    const p = cut(false);
    expect(videoStackAt(p, p.sequences[0]!, 60).map((a) => a.clip.id)).toEqual(["b"]);
  });
});
