// Saving and restoring the dock: which workspace is on screen, and the arrangement
// each one was left in.
//
// What a workspace is made of is `panels.ts`. This is only the machinery around it, so
// the bar that switches workspaces and the menu that resets them can reach the dock
// without importing Dockview; only its type is imported here, which compiles away.

import type { DockviewApi } from "dockview-react";

import { LAYOUTS, placeDefaults, WORKSPACES, type WorkspaceName } from "./panels";

export { WORKSPACES, type WorkspaceName };

// Bump when a default layout changes in a way a saved one cannot be read as.
const LAYOUT_VERSION = "v7";
const WORKSPACE_KEY = "studio.workspace";

const layoutKey = (name: WorkspaceName) => `studio.layout.${LAYOUT_VERSION}.${name}`;

let dock: DockviewApi | null = null;
let showing: WorkspaceName = "edit";
/** Set while one workspace is being swapped for another, so the half-built dock in
 *  between is not saved as anybody's arrangement. */
let switching = false;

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
      // Only the panels this workspace's default places, which is what `LAYOUTS` says.
      // Checking every registered panel would make a saved layout stale the moment one
      // exists that is opened on demand, and throw away an arrangement somebody chose.
      restored = LAYOUTS[name].every((panel) => api.getPanel(panel.id));
    }
  } catch {
    restored = false;
  }
  if (!restored) {
    api.clear();
    placeDefaults(api, name);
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
