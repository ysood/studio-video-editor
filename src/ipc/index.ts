// Typed wrappers over the Tauri commands in src-tauri/src/commands.rs. Every type comes
// from src/bindings, which is generated from Rust, so a schema change that is not
// reflected here fails `npm run typecheck`.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AgentReply } from "../bindings/AgentReply";
import type { ChatDelta } from "../bindings/ChatDelta";
import type { ChatError } from "../bindings/ChatError";
import type { ChatModel } from "../bindings/ChatModel";
import type { ChatSettings } from "../bindings/ChatSettings";
import type { ChatToolRun } from "../bindings/ChatToolRun";
import type { ChatStatus } from "../bindings/ChatStatus";
import type { TurnEnd } from "../bindings/TurnEnd";
import type { ColorNode } from "../bindings/ColorNode";
import type { NodeThumbs } from "../bindings/NodeThumbs";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import type { CommandError } from "../bindings/CommandError";
import type { DocumentChanged } from "../bindings/DocumentChanged";
import type { EditCommand } from "../bindings/EditCommand";
import type { EditResponse } from "../bindings/EditResponse";
import type { ImportResponse } from "../bindings/ImportResponse";
import type { InterchangeFormat } from "../bindings/InterchangeFormat";
import type { JobFinished } from "../bindings/JobFinished";
import type { JobProgress } from "../bindings/JobProgress";
import type { Lut } from "../bindings/Lut";
import type { MenuAction } from "../bindings/MenuAction";
import type { BakeRequest } from "../bindings/BakeRequest";
import type { BakeStatus } from "../bindings/BakeStatus";
import type { Baked } from "../bindings/Baked";
import type { SceneBaked } from "../bindings/SceneBaked";
import type { SceneScriptKey } from "../bindings/SceneScriptKey";
import type { ScriptKey } from "../bindings/ScriptKey";
import type { Filmstrip } from "../bindings/Filmstrip";
import type { GradedThumb } from "../bindings/GradedThumb";
import type { Encoding } from "../bindings/Encoding";
import type { Peaks } from "../bindings/Peaks";
import type { Recent } from "../bindings/Recent";
import type { RenderSettings } from "../bindings/RenderSettings";
import type { SequenceFormat } from "../bindings/SequenceFormat";
import type { Snapshot } from "../bindings/Snapshot";
import type { Tool } from "../bindings/Tool";
import type { ToolSetting } from "../bindings/ToolSetting";
import type { ToolsStatus } from "../bindings/ToolsStatus";
import type { ViewerOverlay } from "../bindings/ViewerOverlay";
import type { ViewerPointer } from "../bindings/ViewerPointer";

/**
 * A chat failure rather than a document one. The two look alike from here, so the
 * discriminator is the field only one of them has: `retryable` is the whole reason the
 * chat errors are a separate shape.
 */
export function isChatError(value: unknown): value is ChatError {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    "retryable" in value
  );
}

export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    "message" in value
  );
}

/** A readable message for anything a command can throw. */
export function errorMessage(error: unknown): string {
  if (isCommandError(error)) return error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}

export const ipc = {
  lutDigest: (path: string) => invoke<string>("lut_digest", { path }),
  /** The lookup tables this installation has to hand, the person's own first. */
  lutLibrary: () => invoke<Lut[]>("lut_library"),
  /** Where a person's own lookup tables go. Made if it is not there yet. */
  lutFolder: () => invoke<string | null>("lut_folder"),
  /** Show that folder in the file manager. */
  lutReveal: () => invoke<void>("lut_reveal"),
  /** Null until a project is made or opened. */
  snapshot: () => invoke<Snapshot | null>("session_snapshot"),
  /** Whether this process is only baking 3D layers (`studio-app --bake`). Asked once. */
  bakeMode: () => invoke<boolean>("bake_mode"),
  /** The last word of a bake-only process, which exits on it. `error` is why it failed. */
  bakeDone: (error: string | null) => invoke<void>("bake_done", { error }),
  toolsStatus: () => invoke<ToolsStatus>("tools_status"),
  newProject: (name: string, format: SequenceFormat) =>
    invoke<Snapshot>("project_new", { name, format }),
  openProject: (path: string) => invoke<Snapshot>("project_open", { path }),
  saveProject: (path: string | null) => invoke<Snapshot>("project_save", { path }),
  edit: (command: EditCommand) => invoke<EditResponse>("edit", { command }),
  /** Several commands as one step to undo: all of them are made, or none is. */
  editAll: (commands: EditCommand[]) => invoke<Snapshot>("edit_all", { commands }),
  undo: () => invoke<Snapshot>("undo"),
  redo: () => invoke<Snapshot>("redo"),
  importMedia: (paths: string[]) => invoke<ImportResponse>("media_import", { paths }),
  /**
   * The shape of one asset's sound, decoded on the first ask and cached on disk after
   * that. Null when the media has no audio, which is an answer and not a failure.
   */
  mediaPeaks: (mediaId: string) => invoke<Peaks | null>("media_peaks", { mediaId }),
  /** The colour space and gamma a video was shot in, which a clip's CST IN starts from. */
  mediaSourceEncoding: (mediaId: string) =>
    invoke<Encoding>("media_source_encoding", { mediaId }),
  /**
   * A strip of frames across one video, for its bin tile, drawn by FFmpeg on the first
   * ask and cached on disk after that. Null for anything that is not a video.
   */
  mediaFilmstrip: (mediaId: string) => invoke<Filmstrip | null>("media_filmstrip", { mediaId }),
  /** A shot as its colour nodes grade it, for the shot strip; null without nodes. */
  clipGradedThumb: (sequenceId: string, clipId: string) =>
    invoke<GradedThumb | null>("clip_graded_thumb", { sequenceId, clipId }),
  // Each export names the sequence it is for: the top bar passes the one on screen,
  // and the bin will pass the one that was right-clicked.
  exportInterchange: (sequenceId: string, format: InterchangeFormat, path: string) =>
    invoke<void>("export_interchange", { sequenceId, format, path }),
  exportPackage: (sequenceId: string, folder: string) =>
    invoke<void>("export_package", { sequenceId, folder }),
  renderStart: (sequenceId: string, path: string, settings: RenderSettings) =>
    invoke<void>("render_start", { sequenceId, path, settings }),
  renderCancel: () => invoke<void>("render_cancel"),
  /**
   * Start making a smaller copy of one media file for the viewer to play, and name it
   * as that media's proxy. Progress arrives as a render's does.
   */
  mediaMakeProxy: (mediaId: string, path: string) => invoke<Snapshot>("media_make_proxy", { mediaId, path }),
  // The projects this machine has opened, newest first.
  closeProject: () => invoke<void>("project_close"),
  recentsList: () => invoke<Recent[]>("recents_list"),
  recentsForget: (path: string) => invoke<void>("recents_forget", { path }),
  nativeMenuActive: () => invoke<boolean>("native_menu_active"),
  // Native preview surface (ADR-0003). No-ops off macOS.
  viewerSetRect: (x: number, y: number, width: number, height: number) =>
    invoke<void>("viewer_set_rect", { x, y, width, height }),
  viewerReview: (sequenceId: string | null, token: number) => invoke<string | null>("viewer_review", {sequenceId, token}),
  /**
   * Show a clip's grade as it would be with these nodes, without writing them to the
   * document: for a control that is still being dragged. Given the frame, answers the
   * scopes of that frame as the draft makes it.
   */
  viewerDraftTable: (sequenceId: string, clipId: string, nodes: ColorNode[], frame: number | null = null) =>
    invoke<ScopeTrace | null>("viewer_draft_table", { sequenceId, clipId, nodes, frame }),
  /** The scopes of the picture at a frame as the document grades it, worked out live. */
  /**
   * The scopes of the picture the player is showing. `frame` is where the picture
   * should be when it is at rest, null while it plays; null comes back while the
   * player has not got there yet.
   */
  viewerScopes: (sequenceId: string, frame: number | null) =>
    invoke<ScopeTrace | null>("viewer_scopes", { sequenceId, frame }),
  /** A small picture of a clip after each of its nodes, at a frame, for the node graph. */
  viewerNodeThumbs: (sequenceId: string, clipId: string, frame: number) =>
    invoke<NodeThumbs | null>("viewer_node_thumbs", { sequenceId, clipId, frame }),
  /** The font families installed on this machine, for a title to choose from. */
  fontFamilies: () => invoke<string[]>("font_families"),
  /**
   * Lay the colour table of the clip under a frame over the player's picture, or with
   * `live` false take it away. Answers whether a table is laid.
   */
  viewerTable: (sequenceId: string, frame: number, live: boolean) =>
    invoke<boolean>("viewer_table", { sequenceId, frame, live }),
  viewerSync: (sequenceId: string, frame: number, reviewKey: string | null = null) =>
    invoke<void>("viewer_sync", {sequenceId, frame, reviewKey}),
  viewerSetHidden: (hidden: boolean) => invoke<void>("viewer_set_hidden", { hidden }),
  /** Where to draw the handles, or null to take them away (ADR-0006). */
  viewerSetOverlay: (overlay: ViewerOverlay | null) =>
    invoke<void>("viewer_set_overlay", { overlay }),
  /**
   * Lay one frame over the native picture, rendered as the export would draw it, or
   * with no sequence take it away. `token` rises with every call; a frame overtaken by
   * a later call is never shown.
   */
  /** `show` false renders the frame for its scopes without laying it over the picture. */
  viewerExactFrame: (sequenceId: string | null, frame: number, token: number, bypassClip: string | null = null, scopes = false, show = true) =>
    invoke<import("../bindings/ExactFrame").ExactFrame>("viewer_exact_frame", {
      sequenceId,
      frame,
      token,
      options: { bypassClip, scopes, show },
    }),
  viewerPlay: () => invoke<void>("viewer_play"),
  viewerPause: () => invoke<void>("viewer_pause"),
  viewerSeek: (sequenceId: string, frame: number) =>
    invoke<void>("viewer_seek", { sequenceId, frame }),

  // Baking a 3D layer to a movie (ADR-0011). The window draws each frame and the shell
  // pipes them to FFmpeg: one bake is open at a time, and it is begun, fed and finished
  // in that order.
  /** The movies the open project needs, and whether each is already in the cache. */
  sceneBakes: () => invoke<BakeStatus[]>("scene_bakes"),
  /** Open the movie for one request that `sceneBakes` returned, exactly as returned. */
  sceneBakeBegin: (request: BakeRequest) => invoke<void>("scene_bake_begin", { request }),
  /**
   * One frame of the open bake: `width * height * 4` bytes of RGBA, top row first,
   * straight alpha. Sent as the raw body, because pixels as JSON are digits. Resolves
   * when FFmpeg has taken the frame.
   */
  sceneBakeFrame: (pixels: Uint8Array) => invoke<void>("scene_bake_frame", pixels),
  sceneBakeFinish: () => invoke<Baked>("scene_bake_finish"),
  sceneBakeCancel: () => invoke<void>("scene_bake_cancel"),
  /** What each scene's script is called in the document as it is now. */
  sceneScriptKeys: () => invoke<SceneScriptKey[]>("scene_script_keys"),
  /**
   * What a frame found when it ran the script named `key`: its error, or null when it ran
   * clean. This is how an agent that wrote the script hears whether it works.
   */
  sceneScriptReport: (key: ScriptKey, error: string | null) =>
    invoke<void>("scene_script_report", { key, error }),

  /** What can be done from inside the app, as the catalogue describes it. */
  agentListTools: () => invoke<Tool[]>("agent_list_tools"),
  /** Every tool there is, and whether each is switched on for the assistant. */
  agentToolSettings: () => invoke<ToolSetting[]>("agent_tool_settings"),
  /**
   * Switch one tool, or a whole area by its name, on or off, and remember it. Answers
   * with the whole list again, because an area moves every tool in it.
   */
  agentSetToolEnabled: (name: string, enabled: boolean) =>
    invoke<ToolSetting[]>("agent_set_tool_enabled", { name, enabled }),
  /**
   * Do one of them. `expectedRevision` says which state the caller was looking at, so
   * an edit aimed at a document that has since moved is refused rather than applied to
   * the wrong one. Leave it out only when the document was read a moment ago.
   */
  agentCallTool: (name: string, args?: unknown, expectedRevision?: number) =>
    invoke<AgentReply>("agent_call_tool", {
      name,
      arguments: args ?? null,
      expectedRevision: expectedRevision ?? null,
    }),

  /**
   * Do one of the catalogue's tools for the person at the window. The assistant's tool
   * switches do not apply: they say what the assistant may do, not what a menu may.
   */
  paneCallTool: (name: string, args?: unknown) =>
    invoke<AgentReply>("pane_call_tool", { name, arguments: args ?? null }),

  /** Who is signed in, from what is stored. Answers without touching the network. */
  chatStatus: () => invoke<ChatStatus>("chat_status"),
  /**
   * Sign in, or make an existing sign-in usable again. Opens a browser only when there
   * is nothing left to refresh, so this is also the right call for "it stopped working".
   */
  chatSignIn: () => invoke<ChatStatus>("chat_sign_in"),
  chatSignOut: () => invoke<ChatStatus>("chat_sign_out"),
  /**
   * Ask. Resolves when the assistant has either answered or stopped to ask whether to
   * go ahead with something. The answer's text also arrives piece by piece as
   * `chat://delta`, and anything it does arrives as `chat://tool`, while this runs.
   */
  /**
   * `view` is what the window has in front of the person: the open sequence, the
   * playhead and the selection, which is what "here" and "this clip" mean.
   */
  chatSend: (message: string, view: { sequenceId: string | null; playhead: number; selected: string[] }) =>
    invoke<TurnEnd>("chat_send", { message, view }),
  /** Say whether to go ahead. The turn carries on either way. */
  chatApprove: (approved: boolean) => invoke<TurnEnd>("chat_approve", { approved }),
  chatReset: () => invoke<void>("chat_reset"),
  /** The models this account may use, in the order the service ranks them. */
  chatModels: () => invoke<ChatModel[]>("chat_models"),
  chatSettings: () => invoke<ChatSettings>("chat_settings"),
  /**
   * Choose a model, an effort, or neither. Null for either means "whatever the service
   * thinks", which is not the same as a choice and has to stay expressible.
   */
  chatSetSettings: (model: string | null, effort: string | null) =>
    invoke<ChatSettings>("chat_set_settings", { model, effort }),
};

export const events = {
  onJobProgress: (handler: (p: JobProgress) => void): Promise<UnlistenFn> =>
    listen<JobProgress>("job://progress", (e) => handler(e.payload)),
  onJobFinished: (handler: (f: JobFinished) => void): Promise<UnlistenFn> =>
    listen<JobFinished>("job://finished", (e) => handler(e.payload)),
  onMenuAction: (handler: (action: MenuAction) => void): Promise<UnlistenFn> =>
    listen<MenuAction>("menu://action", (e) => handler(e.payload)),
  /** Microseconds from the native player's own clock (ADR-0003). */
  onViewerTime: (handler: (micros: number) => void): Promise<UnlistenFn> =>
    listen<number>("viewer://time", (e) => handler(e.payload)),
  /**
   * Mouse events over the picture. The native surface sits above the webview, so
   * nothing over it is heard unless it is reported (ADR-0006).
   */
  onViewerPointer: (handler: (pointer: ViewerPointer) => void): Promise<UnlistenFn> =>
    listen<ViewerPointer>("viewer://pointer", (e) => handler(e.payload)),
  /**
   * That the document moved, and who moved it. Carries no document: the reply to
   * whoever asked already has the new state, and this goes to every webview.
   */
  onDocumentChanged: (handler: (change: DocumentChanged) => void): Promise<UnlistenFn> =>
    listen<DocumentChanged>("document://changed", (e) => handler(e.payload)),
  /** That a baked movie has landed in the cache, which a preview built without it lacks. */
  onSceneBaked: (handler: (baked: SceneBaked) => void): Promise<UnlistenFn> =>
    listen<SceneBaked>("scenes://baked", (e) => handler(e.payload)),
  /** More of an answer, while it is being written. */
  onChatDelta: (handler: (delta: ChatDelta) => void): Promise<UnlistenFn> =>
    listen<ChatDelta>("chat://delta", (e) => handler(e.payload)),
  /** That the assistant did something, as it happens. */
  /** The model's reasoning summary as it is written, before it acts or answers. */
  onChatThinking: (handler: (delta: ChatDelta) => void): Promise<UnlistenFn> =>
    listen<ChatDelta>("chat://thinking", (e) => handler(e.payload)),
  onChatTool: (handler: (run: ChatToolRun) => void): Promise<UnlistenFn> =>
    listen<ChatToolRun>("chat://tool", (e) => handler(e.payload)),
};
