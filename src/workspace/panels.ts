// Every panel a workspace can hold, and where each one goes by default.
//
// A panel used to be declared in three places: the dock's component map, the default
// arrangement that places it, and the list of panels a saved arrangement must still
// have to count as current. Three lists of the same ids, and nothing that failed when
// they disagreed: a panel missing from the third quietly made every saved layout
// look valid.
//
// Deliberately free of React. `layout.ts` reads this, and the stores read `layout.ts`,
// so a component imported here would put the whole panel tree, and the stores it uses,
// into that cycle. The components are mapped in `Workspace.tsx`, which is the one
// module that renders them, and the map is typed by `PanelId` so a panel declared here
// without a component does not compile.

import type { DockviewApi } from "dockview-react";

/** What each panel is called in its tab. */
export const PANELS = {
  viewer: "Viewer",
  timeline: "Timeline",
  bin: "Media",
  inspector: "Inspector",
  chat: "Assistant",
  color: "Color",
  scene: "3D",
} as const;

export type PanelId = keyof typeof PANELS;

/**
 * A workspace is a whole arrangement for one way of working, the way Resolve's pages
 * are.
 *
 *   edit       the bin, the viewer, the properties and the timeline: every control
 *              there is, for cutting by hand
 *   color      a sequence viewer, a shot strip, and the selected shot's settings and
 *              serial nodes
 *   assistant  the conversation down the left, and beside it only what the assistant
 *              is changing, the picture and the timeline. The controls are put away
 *              because in this mode they are not what is doing the work.
 *   scene      one 3D layer, opened from its clip on the timeline, which is built in
 *              the one panel that fills the window
 */
export type WorkspaceName = "edit" | "assistant" | "color" | "scene";

export const WORKSPACES: WorkspaceName[] = ["edit", "color", "assistant", "scene"];

/**
 * Both side panels of the edit workspace, so the viewer sits in the middle of the
 * window rather than being pushed off centre by whichever side happens to be wider. It
 * is wide enough for the bin's pills to sit in one row beside its view buttons, and for
 * the properties panel to show a label and its value side by side without the value
 * wrapping.
 */
export const SIDE_PANEL = 400;

/**
 * The timeline takes the bottom of the workspace and the panels above it share the top.
 * A share rather than a pixel count, because what the timeline needs is a share of
 * whatever the window is: 360px was a third of a laptop and a quarter of a desk
 * display, and the tracks are what suffers either way.
 */
const TIMELINE_SHARE = 0.4;

/**
 * The conversation takes a quarter of the window and what it is working on takes the
 * rest, so the split is one to three. Never narrower than a readable column of text.
 */
const CHAT_SHARE = 0.25;
const CHAT_MIN = 360;

/** Used only if the dock has not been measured yet, which it has by the time this runs. */
const HEIGHT_FALLBACK = 900;
const WIDTH_FALLBACK = 1440;

function height(api: DockviewApi): number {
  return api.height > 0 ? api.height : HEIGHT_FALLBACK;
}

function width(api: DockviewApi): number {
  return api.width > 0 ? api.width : WIDTH_FALLBACK;
}

/** One panel in a default arrangement: which, and where it goes as the dock fills. */
export interface Placement {
  id: PanelId;
  /** Everything but the id and the title: where it sits, and how large it starts. */
  where?: (api: DockviewApi) => Record<string, unknown>;
}

/**
 * What each workspace places when it has no saved arrangement, in order.
 *
 * This is also what a saved arrangement is checked against: one missing a panel that
 * belongs to its workspace is from before that panel existed, and is replaced rather
 * than restored.
 */
export const LAYOUTS: Record<WorkspaceName, Placement[]> = {
  edit: [
    { id: "viewer" },
    {
      id: "timeline",
      where: (api) => ({
        position: { direction: "below" },
        initialHeight: Math.round(height(api) * TIMELINE_SHARE),
      }),
    },
    {
      id: "bin",
      where: () => ({
        position: { referencePanel: "viewer", direction: "left" },
        initialWidth: SIDE_PANEL,
      }),
    },
    // The inspector, the picture and the sound are one panel with a pill between them,
    // so there is nothing to add for the others: they answer different questions about
    // the same selection and never wanted room of their own.
    {
      id: "inspector",
      where: () => ({
        position: { referencePanel: "viewer", direction: "right" },
        initialWidth: SIDE_PANEL,
      }),
    },
  ],
  color: [{ id: "color" }],
  scene: [{ id: "scene" }],
  assistant: [
    { id: "viewer" },
    {
      id: "timeline",
      where: (api) => ({
        position: { direction: "below" },
        initialHeight: Math.round(height(api) * TIMELINE_SHARE),
      }),
    },
    // With no panel to be placed beside, "left" is the left of the whole dock, so the
    // conversation runs the full height of the window rather than only beside the
    // viewer.
    {
      id: "chat",
      where: (api) => ({
        position: { direction: "left" },
        initialWidth: Math.max(CHAT_MIN, Math.round(width(api) * CHAT_SHARE)),
      }),
    },
  ],
};

/** Fill an empty dock with one workspace's default arrangement. */
export function placeDefaults(api: DockviewApi, name: WorkspaceName) {
  for (const panel of LAYOUTS[name]) {
    api.addPanel({
      id: panel.id,
      component: panel.id,
      title: PANELS[panel.id],
      ...panel.where?.(api),
    } as Parameters<DockviewApi["addPanel"]>[0]);
  }
}
