// Small helpers that turn UI intents into EditCommands. The rules (overwrite, clamping,
// linking) live in Rust; these only pick sensible targets.

import type { TransitionAlign } from "./bindings/TransitionAlign";
import type { TransitionKind } from "./bindings/TransitionKind";
import type { BlendMode } from "./bindings/BlendMode";
import type { Clip } from "./bindings/Clip";
import { frameInClip, stillFrames } from "./clip";
import type { Ease } from "./bindings/Ease";
import type { Grade } from "./bindings/Grade";
import type { EditCommand } from "./bindings/EditCommand";
import type { Effect } from "./bindings/Effect";
import type { EffectKind } from "./bindings/EffectKind";
import type { MediaAsset } from "./bindings/MediaAsset";
import type { MediaId } from "./bindings/MediaId";
import type { SceneId } from "./bindings/SceneId";
import type { SequenceFormat } from "./bindings/SequenceFormat";
import type { TrackChoice } from "./bindings/TrackChoice";
import type { TrackId } from "./bindings/TrackId";
import type { TrackKind } from "./bindings/TrackKind";
import { nextSceneName } from "./scene3d/edits";
import { activeSequence } from "./sequences";
import type { Sequence } from "./bindings/Sequence";
import { useDocument, useViewport, useShell } from "./store";

/** First unlocked track of a kind in document order (V1, A1). */
export function firstTrack(sequence: Sequence, kind: TrackKind): TrackId | null {
  return sequence.tracks.find((t) => t.kind === kind && !t.locked)?.id ?? null;
}

/**
 * Where one stream of `media` goes: the track the caller named, the first free track of
 * that kind, or a new one when the sequence has none to offer.
 *
 * `present` is whether the media carries the stream at all. Saying so explicitly is the
 * point: "there is no sound to place" and "there is sound but no track free" ask for
 * opposite things, and a target of "no track" cannot tell the core which one it meant.
 */
export function trackChoice(
  sequence: Sequence,
  kind: TrackKind,
  present: boolean,
  named?: TrackId | null,
): TrackChoice {
  if (!present) return { type: "skip" };
  const track = named ?? firstTrack(sequence, kind);
  return track ? { type: "track", trackId: track } : { type: "new" };
}

/**
 * Where a 3D layer goes when nobody has said: over whatever is already playing there.
 *
 * A layer is drawn on top of footage, so placing it the way footage is placed, on the
 * first track, would overwrite the very shot it was made to sit over. It takes the
 * track above the highest one with a clip in the stretch it will cover, or a new track
 * when there is none above or the one above is locked. With nothing in the way it
 * takes the first track, like anything else.
 */
export function layerTrack(sequence: Sequence, start: number, duration: number): TrackChoice {
  const videos = sequence.tracks.filter((t) => t.kind === "video");
  const end = start + duration;
  const busy = (index: number) =>
    videos[index]!.clips.some((c) => c.start < end && c.start + c.duration > start);
  let highest = -1;
  for (let index = 0; index < videos.length; index += 1) if (busy(index)) highest = index;
  const free = videos.slice(highest + 1).find((t) => !t.locked);
  // Any unlocked track above will do, not only the next one up: it is still above.
  return free ? { type: "track", trackId: free.id } : { type: "new" };
}

/** What the bin hands the timeline: a file, or a 3D layer. */
export type BinItem = { kind: "media"; id: MediaId } | { kind: "scene"; id: SceneId };

export const BIN_DRAG_TYPE = "application/x-studio-bin";

/**
 * What is being dragged from the bin. Browsers hide drag data until drop, but the
 * timeline needs the item's length to draw a drop preview while hovering.
 */
export const binDrag: { current: BinItem | null } = { current: null };

/** A bin item as the drag carries it, which can only be text. */
export function binItemData(item: BinItem): string {
  return `${item.kind}:${item.id}`;
}

/** The item a drag's text names, or null for text that is not one (a drag from elsewhere). */
export function parseBinItem(data: string): BinItem | null {
  const split = data.indexOf(":");
  const kind = data.slice(0, split);
  const id = data.slice(split + 1);
  if (split < 1 || id === "" || (kind !== "media" && kind !== "scene")) return null;
  return { kind, id };
}

/**
 * The format this clip would want, or null if the sequence already suits it.
 *
 * Only asked for the first clip: the frame rate is fixed once the timeline has clips,
 * because every position in the document is a frame count at that rate. So this is the
 * one moment the sequence can still adopt the footage, and the one moment worth asking.
 */
export function formatMismatch(sequence: Sequence, media: MediaAsset): SequenceFormat | null {
  if (!media.video) return null;
  if (sequence.tracks.some((t) => t.clips.length > 0)) return null;
  const current = sequence.format;
  const { width, height, frameRate } = media.video;
  const matches =
    width === current.width &&
    height === current.height &&
    frameRate.num === current.frameRate.num &&
    frameRate.den === current.frameRate.den;
  return matches ? null : { ...current, width, height, frameRate };
}

/**
 * Place media at `frame`. Each stream the media has goes where `targets` says, or to the
 * first free track of its kind. Call this when the sequence question has been settled.
 */
export async function placeMedia(
  mediaId: MediaId,
  frame: number,
  targets: { video?: TrackChoice; audio?: TrackChoice } = {},
) {
  const view = useViewport.getState();
  const doc = useDocument.getState();
  const project = doc.snapshot?.project;
  if (!project) return;
  const sequence = activeSequence(project, view.activeSequenceId);
  const media = project.media.find((m) => m.id === mediaId);
  if (!media) return;
  const report = await doc.edit({
    type: "InsertMedia",
    sequenceId: sequence.id,
    mediaId,
    start: Math.max(0, Math.round(frame)),
    sourceStart: 0,
    duration: null,
    videoTrack: targets.video ?? trackChoice(sequence, "video", media.video !== null),
    audioTrack: targets.audio ?? trackChoice(sequence, "audio", media.audio !== null),
  });
  if (report && report.createdClips.length > 0) {
    view.select(report.createdClips);
  }
}

/**
 * Place media, pausing first if this is the first clip and it does not match the
 * sequence. Conforming silently is how 25 fps footage ends up losing a frame a second
 * on a 24 fps timeline with nothing on screen to say so.
 */
export async function insertMedia(
  mediaId: MediaId,
  frame: number,
  targets: { video?: TrackChoice; audio?: TrackChoice } = {},
) {
  const view = useViewport.getState();
  const shell = useShell.getState();
  const doc = useDocument.getState();
  const project = doc.snapshot?.project;
  if (!project) return;
  const sequence = activeSequence(project, view.activeSequenceId);
  const media = project.media.find((m) => m.id === mediaId);
  const suggested = media ? formatMismatch(sequence, media) : null;
  if (suggested) {
    shell.setPendingInsert({ mediaId, frame, targets, suggested });
    return;
  }
  await placeMedia(mediaId, frame, targets);
}

/**
 * Place a 3D layer at `frame`, five seconds long, on the track the caller named or the
 * first free video track. A layer has no picture size of its own to disagree with the
 * sequence's, so there is no question to settle first as there is for footage.
 */
export async function placeScene(sceneId: SceneId, frame: number, video?: TrackChoice) {
  const view = useViewport.getState();
  const doc = useDocument.getState();
  const project = doc.snapshot?.project;
  if (!project) return;
  const sequence = activeSequence(project, view.activeSequenceId);
  const start = Math.max(0, Math.round(frame));
  const report = await doc.edit({
    type: "InsertScene",
    sequenceId: sequence.id,
    sceneId,
    start,
    duration: null,
    track: video ?? layerTrack(sequence, start, stillFrames(sequence.format.frameRate)),
  });
  if (report && report.createdClips.length > 0) view.select(report.createdClips);
}

/** Place whatever the bin offered: footage pauses to ask about the format, a layer does not. */
export function insertBinItem(
  item: BinItem,
  frame: number,
  targets: { video?: TrackChoice; audio?: TrackChoice } = {},
) {
  return item.kind === "media" ? insertMedia(item.id, frame, targets) : placeScene(item.id, frame, targets.video);
}

/** Make a 3D layer in the bin under a name nobody is using. Answers its id. */
export async function addScene(): Promise<SceneId | null> {
  const doc = useDocument.getState();
  const project = doc.snapshot?.project;
  if (!project) return null;
  const report = await doc.edit({ type: "AddScene", name: nextSceneName(project.scenes) });
  return report?.createdScene ?? null;
}

/** Everything `SetClipsTransform` can change, with anything left out meaning "as it was". */
export type TransformPatch = Partial<Omit<Extract<EditCommand, { type: "SetClipsTransform" }>, "type" | "clipIds">>;

/**
 * Change part of the transform on some clips. The command names every field so that a
 * panel can commit one number at a time, which makes it verbose to write out; this fills
 * in the nulls that mean "leave this one alone".
 */
export function setTransform(clipIds: string[], patch: TransformPatch): EditCommand {
  return {
    type: "SetClipsTransform",
    clipIds,
    position: null,
    scale: null,
    rotation: null,
    anchor: null,
    opacity: null,
    ...patch,
  };
}

// Speed, fades, level and effects. Each is one command that takes a list of clips, so a
// panel changes every selected clip at once and that is one step to undo.

export function setRamp(clipIds: string[], ramp: number): EditCommand {
  return { type: "SetClipsRamp", clipIds, ramp };
}

export function setSpeed(clipIds: string[], speed: number): EditCommand {
  return { type: "SetClipsSpeed", clipIds, speed };
}

/** Either fade, with the other left as it was. */
export function setFade(clipIds: string[], patch: { fadeIn?: number; fadeOut?: number }): EditCommand {
  return { type: "SetClipsFade", clipIds, fadeIn: patch.fadeIn ?? null, fadeOut: patch.fadeOut ?? null };
}

/**
 * A transition into these clips from the clip before each. Zero frames puts the cut
 * back. What is left out stays as it is, or for a new one is a centred cross dissolve.
 */
export function setTransition(
  clipIds: string[],
  frames: number,
  { kind, align }: { kind?: TransitionKind; align?: TransitionAlign } = {},
): EditCommand {
  return { type: "SetClipsTransition", clipIds, frames, kind, align };
}

/** Set part of the transform at one frame of a clip, making a keyframe there. */
export function setKeyframe(
  clipId: string,
  frame: number,
  patch: TransformPatch & { ease?: Ease; color?: Grade },
): EditCommand {
  return {
    type: "SetClipKeyframe",
    clipId,
    frame,
    position: null,
    scale: null,
    rotation: null,
    anchor: null,
    opacity: null,
    ease: null,
    color: null,
    ...patch,
  };
}

/** Take the keyframe at a frame off a clip, or with no frame every one. */
export function removeKeyframes(clipId: string, frame: number | null): EditCommand {
  return { type: "RemoveClipKeyframes", clipId, frame };
}

/**
 * Change part of a clip's transform from a control, which shows one value. A clip that
 * sits still has that one value changed. A clip with keyframes has no one value, so
 * the change is made where the playhead is, as a keyframe: the control was showing
 * what the clip does there, and that is what was dragged.
 */
export function moveClip(clip: Clip, clipIds: string[], playhead: number, patch: TransformPatch): EditCommand {
  return clip.keyframes.length > 0
    ? setKeyframe(clip.id, frameInClip(clip, playhead), patch)
    : setTransform(clipIds, patch);
}

/**
 * The same change made to several clips from one control, as one step to undo.
 *
 * Decided clip by clip and not from the first of them: a selection can hold a clip
 * that sits still beside one with keyframes, and the command that suits the one is
 * refused by the other. Clips that sit still share one command, as they always did.
 */
export function moveClips(clips: Clip[], playhead: number, patch: TransformPatch): EditCommand[] {
  const still = clips.filter((c) => c.keyframes.length === 0).map((c) => c.id);
  const keyed = clips.filter((c) => c.keyframes.length > 0);
  return [
    ...(still.length > 0 ? [setTransform(still, patch)] : []),
    ...keyed.map((c) => setKeyframe(c.id, frameInClip(c, playhead), patch)),
  ];
}

export function setBlend(clipIds: string[], mode: BlendMode): EditCommand {
  return { type: "SetClipsBlend", clipIds, mode };
}

export function setGain(clipIds: string[], gain: number): EditCommand {
  return { type: "SetClipsGain", clipIds, gain };
}

export function setEffect(clipIds: string[], effect: Effect): EditCommand {
  return { type: "SetClipsEffect", clipIds, effect };
}

export function removeEffect(clipIds: string[], kind: EffectKind): EditCommand {
  return { type: "RemoveClipsEffect", clipIds, kind };
}
