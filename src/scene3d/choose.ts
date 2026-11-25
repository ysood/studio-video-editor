// Which 3D layer the workspace opens on when it is shown with none open. Plain data in,
// a clip id or null out, so the order of preference is tested on its own.

import type { Clip } from "../bindings/Clip";
import type { Project } from "../bindings/Project";
import type { Sequence } from "../bindings/Sequence";

/** The clips of a sequence that are 3D layers with a scene the project has. */
function sceneClips(project: Project, sequence: Sequence): { clip: Clip; track: number }[] {
  const scenes = new Set(project.scenes.map((s) => s.id));
  return sequence.tracks.flatMap((track, index) =>
    track.clips
      .filter((clip) => clip.source.type === "scene" && scenes.has(clip.source.sceneId))
      .map((clip) => ({ clip, track: index })),
  );
}

/**
 * A selected 3D layer of the sequence; else the one under the playhead, the topmost
 * track first (the last track is drawn over the others); else the earliest to start;
 * else none.
 */
export function chooseSceneClip(
  project: Project,
  sequence: Sequence,
  selection: readonly string[],
  playhead: number,
): string | null {
  const all = sceneClips(project, sequence);
  const selected = all.find(({ clip }) => selection.includes(clip.id));
  if (selected) return selected.clip.id;
  const under = all
    .filter(({ clip }) => playhead >= clip.start && playhead < clip.start + clip.duration)
    .sort((a, b) => b.track - a.track)[0];
  if (under) return under.clip.id;
  const first = [...all].sort((a, b) => a.clip.start - b.clip.start || a.track - b.track)[0];
  return first?.clip.id ?? null;
}

/** Whether a clip is a 3D layer of this sequence, which is what keeps it open here. */
export function isSceneClipOf(project: Project, sequence: Sequence, clipId: string | null): boolean {
  return clipId !== null && sceneClips(project, sequence).some(({ clip }) => clip.id === clipId);
}
