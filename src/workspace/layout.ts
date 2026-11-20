// The workspaces: which panels are on screen and how they are arranged, saved per
// workspace. Separate from Workspace.tsx so actions and the bar that switches between
// them can reach the dock without importing Dockview; only its type is imported here,
// which compiles away.
//
// A workspace is a whole arrangement for one way of working, the way Resolve's pages
// are.
//
//   edit       the bin, the viewer, the properties and the timeline: every control
//              there is, for cutting by hand
//   color      a sequence viewer, a shot strip, and the selected shot's settings and serial nodes
//   assistant  the conversation down the left, and beside it only what the assistant
//              is changing, the picture and the timeline. The controls are put away
//              because in this mode they are not what is doing the work.
//
// Each keeps its own saved arrangement, so making the conversation wider here does not
// rearrange the edit workspace.

import type { DockviewApi } from "dockview-react";

export type WorkspaceName = "edit" | "assistant" | "color";

export const WORKSPACES: WorkspaceName[] = ["edit", "color", "assistant"];

// Bump when a default layout changes in a way a saved one cannot be read as.
const LAYOUT_VERSION = "v7";
const WORKSPACE_KEY = "studio.workspace";

const layoutKey = (name: WorkspaceName) => `studio.layout.${LAYOUT_VERSION}.${name}`;

/** The panels each default layout places. A saved layout missing one of them is stale. */
const REQUIRED: Record<WorkspaceName, readonly string[]> = {
  color: ["color"],
  edit: ["bin", "viewer", "inspector", "timeline"],
  assistant: ["chat", "viewer", "timeline"],
};

/**
 * Both side panels of the edit workspace, so the viewer sits in the middle of the
 * window rather than being pushed off centre by whichever side happens to be wider. It
 * is wide enough for the bin's pills to sit in one row beside its view buttons, and for
 * the properties panel to show a label and its value side by side without the value
 * wrapping.
 */
const SIDE_PANEL = 400;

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

let dock: DockviewApi | null = null;
let showing: WorkspaceName = "edit";
/** Set while one workspace is being swapped for another, so the half-built dock in
 *  between is not saved as anybody's arrangement. */
let switching = false;

function timelineHeight(api: DockviewApi): number {
  return Math.round((api.height > 0 ? api.height : HEIGHT_FALLBACK) * TIMELINE_SHARE);
}

const DEFAULTS: Record<WorkspaceName, (api: DockviewApi) => void> = {
  edit(api) {
    api.addPanel({ id: "viewer", component: "viewer", title: "Viewer" });
    api.addPanel({
      id: "timeline",
      component: "timeline",
      title: "Timeline",
      position: { direction: "below" },
      initialHeight: timelineHeight(api),
    });
    api.addPanel({
      id: "bin",
      component: "bin",
      title: "Media",
      position: { referencePanel: "viewer", direction: "left" },
      initialWidth: SIDE_PANEL,
    });
    // The inspector, the picture and the sound are one panel with a pill between them,
    // so there is nothing to add for the others: they answer different questions about
    // the same selection and never wanted room of their own.
    api.addPanel({
      id: "inspector",
      component: "inspector",
      title: "Inspector",
      position: { referencePanel: "viewer", direction: "right" },
      initialWidth: SIDE_PANEL,
    });
  },
  color(api) {
    api.addPanel({ id: "color", component: "color", title: "Color" });
  },
  assistant(api) {
    api.addPanel({ id: "viewer", component: "viewer", title: "Viewer" });
    api.addPanel({
      id: "timeline",
      component: "timeline",
      title: "Timeline",
      position: { direction: "below" },
      initialHeight: timelineHeight(api),
    });
    // With no panel to be placed beside, "left" is the left of the whole dock, so the
    // conversation runs the full height of the window rather than only beside the
    // viewer.
    api.addPanel({
      id: "chat",
      component: "chat",
      title: "Assistant",
      position: { direction: "left" },
      initialWidth: Math.max(CHAT_MIN, Math.round((api.width > 0 ? api.width : WIDTH_FALLBACK) * CHAT_SHARE)),
    });
  },
};

function remembered(): WorkspaceName {
  try {
    const saved = localStorage.getItem(WORKSPACE_KEY);
    return WORKSPACES.find((w) => w === saved) ?? "edit";
  } catch {
    return "edit";
  }
}

/** Fill the dock with one workspace: its saved arrangement if that still holds, or its default. */
function fill(api: DockviewApi, name: WorkspaceName) {
  let restored = false;
  try {
    const saved = localStorage.getItem(layoutKey(name));
    if (saved) {
      api.fromJSON(JSON.parse(saved));
      // Only the panels the default layout places. Checking every registered component
      // would make a saved layout stale the moment a panel exists that is opened on
      // demand, and throw away an arrangement somebody chose.
      restored = REQUIRED[name].every((id) => api.getPanel(id));
    }
  } catch {
    restored = false;
  }
  if (!restored) {
    api.clear();
    DEFAULTS[name](api);
  }
}

function save(api: DockviewApi) {
  if (switching) return;
  try {
    localStorage.setItem(layoutKey(showing), JSON.stringify(api.toJSON()));
  } catch {
    // Storage can be unavailable; the default layout is fine.
  }
}

/**
 * Handed the dock once it is ready. Fills it with the workspace last left open and
 * starts saving its arrangement. Returns that workspace, for whoever shows which is on.
 */
export function holdDock(api: DockviewApi): WorkspaceName {
  dock = api;
  showing = remembered();
  switching = true;
  fill(api, showing);
  switching = false;
  api.onDidLayoutChange(() => save(api));
  return showing;
}

/** The workspace on screen now. */
export function currentWorkspace(): WorkspaceName {
  return dock ? showing : remembered();
}

/**
 * Put another workspace on screen. The one being left keeps the arrangement it had.
 */
export function showWorkspace(name: WorkspaceName) {
  if (!dock || name === showing) return;
  save(dock);
  switching = true;
  showing = name;
  dock.clear();
  fill(dock, name);
  switching = false;
  try {
    localStorage.setItem(WORKSPACE_KEY, name);
  } catch {
    // Remembering is a convenience; the switch itself has happened.
  }
  save(dock);
}

/** Put every workspace back to its default arrangement. */
export function resetLayout() {
  try {
    for (const name of WORKSPACES) localStorage.removeItem(layoutKey(name));
  } catch {
    // Storage can be unavailable; reloading still restores the default layout.
  }
  window.location.reload();
}
