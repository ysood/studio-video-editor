// A fixed sample project for the browser preview and the design gallery. Shaped exactly
// like a real Snapshot from Rust, so the UI renders it with no special cases.

import { PLAIN } from "../clip";
import type { Clip } from "../bindings/Clip";
import type { MediaAsset } from "../bindings/MediaAsset";
import type { Scene } from "../bindings/Scene";
import type { SceneNode } from "../bindings/SceneNode";
import type { Snapshot } from "../bindings/Snapshot";
import type { Track } from "../bindings/Track";
import { IDENTITY } from "../transform";
import boardMix from "./media/board-mix.ogg";
import crowd from "./media/crowd-handheld.webm";
import stage from "./media/stage-wide.webm";
import titleCard from "./media/title-card.png";

let counter = 0;
const id = () => `00000000-0000-4000-8000-${String(++counter).padStart(12, "0")}`;

const rate = { num: 24, den: 1 };
const fingerprint = { sizeBytes: 1, modifiedUnixMs: 0 };

const media: MediaAsset[] = [
  {
    id: id(),
    name: "A001_C004_stage_wide.mov",
    path: "/Volumes/Shoot/A001_C004_stage_wide.mov",
    kind: "video",
    durationUs: 12_000_000,
    video: { width: 3840, height: 2160, frameRate: rate, codec: "prores" },
    audio: { sampleRate: 48000, channels: 2, codec: "pcm_s24le" },
    fingerprint,
    proxy: null,
  },
  {
    id: id(),
    name: "A002_C011_crowd_handheld.mov",
    path: "/Volumes/Shoot/A002_C011_crowd_handheld.mov",
    kind: "video",
    durationUs: 8_000_000,
    video: { width: 3840, height: 2160, frameRate: rate, codec: "prores" },
    audio: { sampleRate: 48000, channels: 2, codec: "pcm_s24le" },
    fingerprint,
    proxy: null,
  },
  {
    id: id(),
    name: "board_mix_set1.wav",
    path: "/Volumes/Shoot/board_mix_set1.wav",
    kind: "audio",
    durationUs: 20_000_000,
    video: null,
    audio: { sampleRate: 48000, channels: 2, codec: "pcm_s24le" },
    fingerprint,
    proxy: null,
  },
  {
    id: id(),
    name: "title_card.png",
    path: "/Volumes/Shoot/title_card.png",
    kind: "image",
    durationUs: null,
    video: { width: 1280, height: 720, frameRate: { num: 25, den: 1 }, codec: "png" },
    audio: null,
    fingerprint,
    proxy: null,
  },
];

const [stageMedia, crowdMedia, mixMedia, titleMedia] = media as [MediaAsset, MediaAsset, MediaAsset, MediaAsset];

const urls = new Map<string, string>([
  [stageMedia.path, stage],
  [crowdMedia.path, crowd],
  [mixMedia.path, boardMix],
  [titleMedia.path, titleCard],
]);

// Extra bin-only clips so the gallery holds a realistic amount of footage. They reuse
// the sample files.
function extra(name: string, from: MediaAsset, seconds: number): MediaAsset {
  const asset = { ...from, id: id(), name, path: `/Volumes/Shoot/${name}`, durationUs: seconds * 1_000_000 };
  urls.set(asset.path, urls.get(from.path) ?? "");
  return asset;
}
media.push(
  extra("A003_C016_closeup.mov", crowdMedia, 6),
  extra("A006_C018_backstage.mov", stageMedia, 10),
  extra("A005_C021_skyline.mov", stageMedia, 12),
  extra("A006_C003_lights.mov", crowdMedia, 8),
  extra("A007_C028_silhouette.mov", stageMedia, 11),
  extra("crowd_ambience.wav", mixMedia, 20),
);

/** Where the browser preview finds each sample file. */
export const previewMediaUrls: Record<string, string> = Object.fromEntries(urls);

function clip(m: MediaAsset, start: number, duration: number, sourceStart: number, link: string | null = null): Clip {
  return {
    id: id(),
    name: m.name,
    start,
    duration,
    enabled: true,
    link,
    transform: IDENTITY,
    ...PLAIN,
    source: { type: "media", mediaId: m.id, sourceStart },
  };
}

const still = { x: 0, y: 0, z: 0 };
const unit = { x: 1000, y: 1000, z: 1000 };

function node(name: string, kind: SceneNode["kind"], position: SceneNode["transform"]["position"], color: SceneNode["color"]): SceneNode {
  return {
    id: id(),
    name,
    kind,
    visible: true,
    transform: { position, rotation: still, scale: unit },
    color,
    keyframes: [],
  };
}

/** A 3D layer for the bin, the timeline and the 3D page to show: a cube, a light, a camera. */
const logo: Scene = {
  id: id(),
  name: "Spinning logo",
  nodes: [
    node("Cube", { type: "cube" }, still, { r: 90, g: 140, b: 230 }),
    node("Sun", { type: "light", light: "sun", intensity: 3000 }, { x: 3000, y: 5000, z: 4000 }, { r: 255, g: 255, b: 255 }),
    node("Camera", { type: "camera", fov: 50_000 }, { x: 4000, y: 3000, z: 6000 }, { r: 204, g: 204, b: 204 }),
  ],
  script: "return (frame) => { ctx.nodes.Cube.rotation.y = frame * 0.06; };\n",
  background: null,
};

function sceneClip(s: Scene, start: number, duration: number): Clip {
  return {
    id: id(),
    name: s.name,
    start,
    duration,
    enabled: true,
    link: null,
    transform: IDENTITY,
    ...PLAIN,
    source: { type: "scene", sceneId: s.id, sourceStart: 0 },
  };
}

function track(kind: "video" | "audio", name: string, clips: Clip[], locked = false): Track {
  return { id: id(), kind, name, enabled: true, locked, clips };
}

const links = [id(), id(), id()];

/**
 * The three shots, on the picture track and again on the sound. The second comes in by
 * a wipe centred on its cut at frame 96, so it begins twelve frames early, and the
 * third by a dissolve that starts on its cut: the two ways a transition can sit.
 */
function shots(): Clip[] {
  return [
    clip(stageMedia, 0, 84, 24, links[0]),
    { ...clip(crowdMedia, 84, 132, 12, links[1]), fadeIn: 24, transitionIn: { kind: "wipeLeft", cut: 12 } },
    { ...clip(stageMedia, 216, 144, 120, links[2]), fadeIn: 24, transitionIn: { kind: "crossDissolve", cut: 0 } },
  ];
}

export function sampleSnapshot(): Snapshot {
  const tracks = [
    track("video", "V1", shots()),
    // The title comes up and goes away, so the preview shows what a fade looks like.
    track("video", "V2", [{ ...clip(titleMedia, 12, 72, 0), fadeIn: 12, fadeOut: 18 }, sceneClip(logo, 120, 120)]),
    track("audio", "A1", shots()),
    track("audio", "A2", [clip(mixMedia, 0, 360, 48)], true),
  ];
  const opener = tracks[0]?.clips[0];
  if (opener) opener.colorNodes = [
    { id: id(), name: "Balance", enabled: true, operation: { type: "balance", shadows: { hue: 210, strength: 110 }, midtones: { hue: 32, strength: 60 }, highlights: { hue: 0, strength: 0 } } },
    { id: id(), name: "Contrast", enabled: true, operation: { type: "correction", grade: { brightness: 0, contrast: 1050, saturation: 1000, gamma: 1000 } } },
  ];
  return {
    project: {
      schemaVersion: 14,
      id: id(),
      name: "Sydney tour recap",
      media,
      scenes: [logo],
      sequences: [{
        id: id(),
        name: "Sequence 1",
        format: { width: 1920, height: 1080, frameRate: rate, sampleRate: 48000 },
        tracks,
      }],
    },
    history: { canUndo: false, canRedo: false, undoLabel: null, redoLabel: null, dirty: false, revision: 0 },
    path: null,
    offlineMedia: [],
  };
}
