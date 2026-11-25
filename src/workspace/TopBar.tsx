import { useState } from "react";
import { runAction } from "../actions";
import { chord } from "../keyboard";
import { isBrowserPreview } from "../preview/mode";
import { useBake, useDocument, useShell, useStatus, useActiveSequence } from "../store";
import { Button, IconButton, Menu, type MenuEntry, ProgressBar, Segmented, TextInput } from "../ui";
import type { WorkspaceName } from "./layout";

export function TopBar() {
  const snapshot = useDocument((s) => s.snapshot);
  const nativeMenu = useShell((s) => s.nativeMenu);
  const edit = useDocument((s) => s.edit);
  const status = useStatus((s) => s.message);
  const job = useStatus((s) => s.job);
  const baking = useBake((s) => s.active);
  const workspace = useShell((s) => s.workspace);
  const setWorkspace = useShell((s) => s.setWorkspace);
  const sequence = useActiveSequence();
  // Renamed in place, the way the timelines in the bin are: the title itself becomes
  // the field, so there is no dialog to say what is being renamed.
  const [renaming, setRenaming] = useState(false);
  const history = snapshot?.history;
  const hasClips =
    sequence !== null && sequence.tracks.some((t) => t.clips.length > 0);

  const fileMenu: MenuEntry[] = [
    { label: "New project", icon: "file", shortcut: chord("N"), onSelect: () => runAction("newProject") },
    { label: "Open…", icon: "folder", shortcut: chord("O"), onSelect: () => runAction("openProject") },
    { label: "Close project", icon: "close", shortcut: chord("W"), onSelect: () => runAction("closeProject") },
    { type: "separator" },
    { label: "Save", shortcut: chord("S"), disabled: !snapshot, onSelect: () => runAction("save") },
    {
      label: "Save as…",
      shortcut: chord("S", { shift: true }),
      disabled: !snapshot,
      onSelect: () => runAction("saveAs"),
    },
    { type: "separator" },
    { label: "Import media…", icon: "plus", shortcut: chord("I"), onSelect: () => runAction("importMedia") },
    { label: "Export…", icon: "export", shortcut: chord("E"), disabled: !hasClips, onSelect: () => runAction("export") },
  ];

  return (
    <header className="topbar" data-surface="chrome">
      {/* Three cells, so the name is centred on the window and not on whatever happens
          to be left over between the two sides. On macOS the file commands live in the
          system menu bar, and the leading cell holds the pages alone. */}
      <div className="topbar-side">
        {!nativeMenu && <Menu trigger={<IconButton icon="file" label="File" />} entries={fileMenu} />}
        {/* The pages change the whole window, so they are in the window's own bar and
            not in any panel. Icons alone, each named by its tooltip. */}
        <Segmented
          label="Workspace"
          value={workspace}
          onChange={(next) => setWorkspace(next as WorkspaceName)}
          options={[
            { value: "edit", label: "Edit", icon: "timeline", iconOnly: true },
            { value: "color", label: "Color", icon: "grade", iconOnly: true },
            { value: "assistant", label: "Assistant", icon: "assistant", iconOnly: true },
            { value: "scene", label: "3D", icon: "cube", iconOnly: true },
          ]}
        />
      </div>
      <div className="topbar-title">
        {renaming && snapshot ? (
          <TextInput
            focused
            value={snapshot.project.name}
            ariaLabel="Project name"
            onCommit={(name) => void edit({ type: "RenameProject", name })}
            onDone={() => setRenaming(false)}
          />
        ) : (
          <strong
            className="topbar-name"
            title={snapshot ? "Click to rename" : undefined}
            onClick={() => snapshot && setRenaming(true)}
          >
            {snapshot?.project.name ?? "Studio"}
          </strong>
        )}
        {history?.dirty && <span className="dirty-dot" title="Unsaved changes" />}
      </div>
      <div className="topbar-side" data-end>
        <div className="topbar-status" role="status">
          {status && <span className={status.kind === "error" ? "error" : undefined}>{status.text}</span>}
          {job && (
            <>
              <span>{job.kind === "render" ? "Rendering" : "Packaging"}</span>
              <ProgressBar fraction={job.fraction} />
              <span className="numeric">{Math.round(job.fraction * 100)}%</span>
            </>
          )}
          {/* A 3D layer being drawn is a job like a render, shown the same way. It has
              no Cancel because an edit that makes it pointless is what stops it. */}
          {baking && !job && (
            <>
              <span>Baking {snapshot?.project.scenes.find((s) => s.id === baking.sceneId)?.name ?? "3D layer"}</span>
              <ProgressBar fraction={baking.fraction} />
              <span className="numeric">{Math.round(baking.fraction * 100)}%</span>
            </>
          )}
          {isBrowserPreview && !status && !job && !baking && <span>Browser preview</span>}
        </div>
        <div className="topbar-group">
        <IconButton
          icon="undo"
          label={history?.undoLabel ? `Undo ${history.undoLabel}` : "Undo"}
          shortcut={chord("Z")}
          disabled={!history?.canUndo}
          onClick={() => runAction("undo")}
        />
        <IconButton
          icon="redo"
          label={history?.redoLabel ? `Redo ${history.redoLabel}` : "Redo"}
          shortcut={chord("Z", { shift: true })}
          disabled={!history?.canRedo}
          onClick={() => runAction("redo")}
          />
        </div>
        <Button variant="solid" onClick={() => runAction("export")} disabled={!hasClips}>
          Export
        </Button>
      </div>
    </header>
  );
}
