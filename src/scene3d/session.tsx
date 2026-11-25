import { createContext, useContext } from "react";
import type { Rational } from "../bindings/Rational";
import type { OpenScene } from "./edits";
import type { Tool, ViewMode } from "./protocol";
import type { Range } from "./timing";

/**
 * What every part of the 3D page needs to know about the page it is part of. Nothing
 * here is the scene's own state: the scene, the clip and the track are the document's
 * objects, passed through as they are. The rest is view state: which node is selected,
 * which tool is in hand, and where the playhead puts the scene.
 */
export interface SceneSession {
  open: OpenScene;
  rate: Rational;
  /** The clip's range of the scene, which is all the page can show or key. */
  range: Range;
  /** The scene frame on screen, from the app's one playhead. */
  frame: number;
  /** How far into the clip the playhead is, in timeline frames: what the readout counts. */
  offset: number;
  /** The clip's track is locked: the page is read only. */
  locked: boolean;
  selectedId: string | null;
  select: (nodeId: string | null) => void;
  tool: Tool;
  setTool: (tool: Tool) => void;
  mode: ViewMode;
  setMode: (mode: ViewMode) => void;
  playing: boolean;
  togglePlay: () => void;
  /** Puts the playhead on a scene frame, and stops playing: the hand is on the bar now. */
  seek: (sceneFrame: number) => void;
  /** Moves the playhead by timeline frames, held inside the clip. */
  step: (frames: number) => void;
  /** The script's error from the frame's last build, or null. */
  scriptError: string | null;
}

export const SceneSessionContext = createContext<SceneSession | null>(null);

export function useSession(): SceneSession {
  const session = useContext(SceneSessionContext);
  if (!session) throw new Error("useSession outside a scene workspace");
  return session;
}
