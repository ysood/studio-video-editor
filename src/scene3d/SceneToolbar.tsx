import { useState } from "react";
import { useDocument } from "../store";
import { Button, Menu, PanelToolbar, Segmented, Spacer, TextInput, ToolbarRule, type MenuEntry } from "../ui";
import { editNodes } from "./dispatch";
import { ADDABLE, addNode, iconFor, newNode } from "./outline";
import type { Tool, ViewMode } from "./protocol";
import { useSession } from "./session";

const TOOLS = [
  { value: "select", label: "Select", icon: "toolSelect", iconOnly: true },
  { value: "translate", label: "Move (G)", icon: "toolMove", iconOnly: true },
  { value: "rotate", label: "Rotate (R)", icon: "toolRotate", iconOnly: true },
  { value: "scale", label: "Scale (S)", icon: "toolScale", iconOnly: true },
] as const;

const VIEWS = [
  { value: "editor", label: "Editor" },
  { value: "camera", label: "Camera" },
];

/**
 * The page's bar: the tool in hand, what to add, which way to look, and the layer's
 * name, which is the same thing the bin calls it and is renamed in the same place and
 * the same way as the project is in the top bar.
 */
export function SceneToolbar() {
  const { open, locked, tool, setTool, mode, setMode, select } = useSession();
  const { scene } = open;
  const edit = useDocument((s) => s.edit);
  const [renaming, setRenaming] = useState(false);

  const add = (entry: (typeof ADDABLE)[number]) => {
    // The id is made here and not by the core, so the new node can be selected.
    const id = newNode(entry.id, []).id;
    void editNodes(scene.id, (nodes) => addNode(nodes, entry.id, id).nodes).then((taken) => taken && select(id));
  };
  const entries: MenuEntry[] = ADDABLE.map((entry) => ({
    label: entry.label,
    icon: iconFor(newNode(entry.id, []).kind),
    onSelect: () => add(entry),
  }));

  return (
    <PanelToolbar>
      <Segmented
        label="Tool"
        value={tool}
        // Read only means looking: the move tools would drag a node the page will not change.
        onChange={(next) => !locked && setTool(next as Tool)}
        options={[...TOOLS]}
      />
      <ToolbarRule />
      <Menu trigger={<Button icon="plus" disabled={locked}>Add</Button>} entries={entries} />
      <ToolbarRule />
      <Segmented label="View" value={mode} onChange={(next) => setMode(next as ViewMode)} options={VIEWS} />
      <Spacer />
      <div className="scene-name">
        {renaming && !locked ? (
          <TextInput
            focused
            value={scene.name}
            ariaLabel="3D layer name"
            onCommit={(name) => name.trim() !== "" && void edit({ type: "RenameScene", sceneId: scene.id, name: name.trim() })}
            onDone={() => setRenaming(false)}
          />
        ) : (
          <strong
            className="scene-name-text"
            title={locked ? undefined : "Click to rename"}
            onClick={() => !locked && setRenaming(true)}
          >
            {scene.name}
          </strong>
        )}
      </div>
    </PanelToolbar>
  );
}
