import { describe, expect, it } from "vitest";
import type { Clip } from "../bindings/Clip";
import type { Project } from "../bindings/Project";
import type { Sequence } from "../bindings/Sequence";
import { sampleSnapshot } from "../preview/sampleProject";
import { chooseSceneClip, isSceneClipOf } from "./choose";
import { newScene } from "./fixtures";

const base = sampleSnapshot().project.sequences[0]!.tracks[0]!.clips[0]!;
const scene = (id: string, start: number, duration = 24): Clip => ({
  ...base,
  id,
  start,
  duration,
  source: { type: "scene", sceneId: "scene-1", sourceStart: 0 },
});
const media = (id: string, start: number): Clip => ({ ...base, id, start, duration: 24 });

function world(tracks: Clip[][]): { project: Project; sequence: Sequence } {
  const sample = sampleSnapshot().project;
  const template = sample.sequences[0]!;
  const sequence: Sequence = {
    ...template,
    tracks: tracks.map((clips, i) => ({ ...template.tracks[0]!, id: `t${i}`, kind: "video", clips })),
  };
  return { project: { ...sample, scenes: [newScene()], sequences: [sequence] }, sequence };
}

describe("chooseSceneClip", () => {
  it("prefers a selected 3D layer", () => {
    const { project, sequence } = world([[scene("a", 0), scene("b", 100)]]);
    expect(chooseSceneClip(project, sequence, ["b"], 0)).toBe("b");
  });

  it("ignores a selected clip that is not a 3D layer", () => {
    const { project, sequence } = world([[media("m", 0), scene("a", 50)]]);
    expect(chooseSceneClip(project, sequence, ["m"], 200)).toBe("a");
  });

  it("takes the layer under the playhead, topmost track first", () => {
    const { project, sequence } = world([[scene("low", 0)], [scene("high", 0)]]);
    expect(chooseSceneClip(project, sequence, [], 10)).toBe("high");
  });

  it("falls back to the earliest by start time", () => {
    const { project, sequence } = world([[scene("late", 200)], [scene("early", 50)]]);
    expect(chooseSceneClip(project, sequence, [], 0)).toBe("early");
  });

  it("is none when the sequence has no 3D layer", () => {
    const { project, sequence } = world([[media("m", 0)]]);
    expect(chooseSceneClip(project, sequence, ["m"], 0)).toBeNull();
  });

  it("ignores a layer whose scene the project lacks", () => {
    const { project, sequence } = world([[scene("a", 0)]]);
    expect(chooseSceneClip({ ...project, scenes: [] }, sequence, [], 0)).toBeNull();
  });
});

describe("isSceneClipOf", () => {
  it("is true only for a 3D layer of that sequence", () => {
    const { project, sequence } = world([[scene("a", 0), media("m", 30)]]);
    expect(isSceneClipOf(project, sequence, "a")).toBe(true);
    expect(isSceneClipOf(project, sequence, "m")).toBe(false);
    expect(isSceneClipOf(project, sequence, null)).toBe(false);
  });
});
