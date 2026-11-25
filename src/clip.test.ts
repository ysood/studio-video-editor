import { describe, expect, it } from "vitest";
import type { Clip } from "./bindings/Clip";
import { PLAIN, colorAt, fadeLevel, rateAt, frameInClip, transformAt, gainFactor, isPlain, previewFilter, sourceDuration, sourceEnd, sourceFrameAt, sourceFrames, stillFrames, timelineFrames } from "./clip";
import { moveClips } from "./edits";
import { IDENTITY, MILLI } from "./transform";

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

describe("transformAt", () => {
  const at = (frame: number, x: number, opacity = MILLI) => ({
    at: frame,
    transform: { ...IDENTITY, position: { x, y: 0 }, opacity },
    ease: "linear" as const,
    color: null,
  });
  const base = clip();
  const moving = { ...base, keyframes: [at(0, 0), at(47, 470_000, 0)] };

  it("is the clip's one transform when it has no keyframes", () => {
    expect(transformAt(base, 10)).toEqual(base.transform);
  });

  it("goes in a straight line between two keyframes", () => {
    expect(transformAt(moving, 10).position.x).toBe(100_000);
    // Rounded to a whole thousandth the way the core rounds it, half away from zero.
    expect(transformAt(moving, 10).opacity).toBe(787);
  });

  it("eases a smooth leg as the core does, slow away and slow in", () => {
    const eased = { ...base, keyframes: [{ ...at(0, 0), ease: "smooth" as const }, at(47, 470_000)] };
    // 3t² - 2t³ of the way at t = 12/47, which is less than the 12/47 a straight line has.
    const t = 12 / 47;
    expect(transformAt(eased, 12).position.x).toBeCloseTo(470_000 * (3 * t * t - 2 * t * t * t), -1);
    expect(transformAt(eased, 12).position.x).toBeLessThan(transformAt(moving, 12).position.x);
    expect(transformAt(eased, 36).position.x).toBeGreaterThan(transformAt(moving, 36).position.x);
  });

  it("holds before the first keyframe and after the last", () => {
    expect(transformAt(moving, -5).position.x).toBe(0);
    expect(transformAt(moving, 500).position.x).toBe(470_000);
  });
});

describe("colorAt", () => {
  const grade = (brightness: number) => ({ brightness, contrast: MILLI, saturation: MILLI, gamma: MILLI });
  const key = (frame: number, brightness: number | null) => ({
    at: frame,
    transform: IDENTITY,
    ease: "linear" as const,
    color: brightness === null ? null : grade(brightness),
  });

  it("is null for a clip whose keyframes carry no colour", () => {
    expect(colorAt(clip({ keyframes: [key(0, null), key(47, null)] }), 10)).toBeNull();
    expect(colorAt(clip(), 10)).toBeNull();
  });

  it("goes from one keyframe's colour to the next as the core does", () => {
    const changing = clip({ keyframes: [key(0, 200), key(47, 670)] });
    expect(colorAt(changing, 10)?.brightness).toBe(300);
    expect(colorAt(changing, -3)?.brightness).toBe(200);
    expect(colorAt(changing, 99)?.brightness).toBe(670);
    // And the preview grades with it, at the frame it is asked for.
    expect(previewFilter(changing, 10)).toContain("brightness(1.300)");
  });
});

describe("a ramped clip", () => {
  // The same clip and the same numbers as `a_cut_through_a_ramp` in the core's tests:
  // 48 frames from frame 6 of its media, starting at half speed and ending at one and a half.
  const ramped = clip({ start: 12, duration: 48, speed: MILLI, ramp: 500, source: { type: "media", mediaId: "m", sourceStart: 6 } });

  it("shows the frame of media the core says it shows", () => {
    expect(sourceFrameAt(ramped, 0)).toBe(6);
    expect(sourceFrameAt(ramped, 24)).toBe(24);
    expect(sourceFrameAt(ramped, 48)).toBe(54);
    // Half way through the clip it is only three eighths of the way through the media.
    expect(sourceFrameAt(ramped, 24) - 6).toBeLessThan(24);
  });

  it("plays slower than its speed at the start and faster at the end", () => {
    expect(rateAt(ramped, 0)).toBeCloseTo(0.5);
    expect(rateAt(ramped, 47)).toBeCloseTo(1.5);
    expect(rateAt(clip(), 10)).toBe(1);
  });
});

describe("frameInClip", () => {
  it("is the playhead inside the clip and the nearest frame outside it", () => {
    const placed = clip({ start: 12, duration: 48 });
    expect(frameInClip(placed, 30)).toBe(30);
    expect(frameInClip(placed, 0)).toBe(12);
    expect(frameInClip(placed, 500)).toBe(59);
  });
});

describe("moveClips", () => {
  const still = clip({ id: "still" });
  const keyed = clip({ id: "keyed", start: 100, duration: 50, keyframes: [{ at: 0, transform: IDENTITY, ease: "linear", color: null }] });

  it("sets one transform on the clips that sit still and a keyframe on each that does not", () => {
    const commands = moveClips([still, keyed], 120, { opacity: 500 });
    expect(commands).toHaveLength(2);
    expect(commands[0]).toMatchObject({ type: "SetClipsTransform", clipIds: ["still"], opacity: 500 });
    expect(commands[1]).toMatchObject({ type: "SetClipKeyframe", clipId: "keyed", frame: 120, opacity: 500 });
  });

  it("is the one command it always was when nothing selected has keyframes", () => {
    const commands = moveClips([still, clip({ id: "other" })], 0, { opacity: 500 });
    expect(commands).toEqual([expect.objectContaining({ type: "SetClipsTransform", clipIds: ["still", "other"] })]);
  });
});

describe("where a clip ends in its source", () => {
  const clip: Clip = {
    id: "c",
    name: "c",
    start: 0,
    duration: 24,
    enabled: true,
    link: null,
    transform: IDENTITY,
    ...PLAIN,
    source: { type: "scene", sceneId: "s", sourceStart: 10 },
  };

  it("is the first frame it does not read, as the core has it", () => {
    expect(sourceDuration(clip)).toBe(24);
    expect(sourceEnd(clip)).toBe(34);
    // At double speed it reads twice as much of its source in the same time.
    expect(sourceEnd({ ...clip, speed: 2 * MILLI })).toBe(58);
  });

  it("rounds a fractional read up, so the last frame it touches is inside the range", () => {
    expect(sourceDuration({ ...clip, duration: 5, speed: 1500 })).toBe(8);
  });

  it("gives a still, and a 3D layer, five seconds", () => {
    expect(stillFrames({ num: 24, den: 1 })).toBe(120);
    expect(stillFrames({ num: 30000, den: 1001 })).toBe(149);
  });
});
