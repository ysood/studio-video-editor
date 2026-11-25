import { useState } from "react";
import type { SceneNode } from "../bindings/SceneNode";
import { ContextMenu, EmptyState, Icon, IconButton, List, type MenuEntry, PanelToolbar, Row, Spacer, TextInput } from "../ui";
import { editNodes } from "./dispatch";
import { deleteNode, duplicateNode, freshId, iconFor, renameNode, setVisible } from "./outline";
import { useSession } from "./session";

/**
 * Every node of the scene, one row each, in the order the document keeps them. A click
 * selects (and the frame shows it selected); an eye hides it; the menu renames,
 * duplicates and deletes. Every one of those is an edit built from the scene as it is
 * when the control is used.
 */
export function Outliner() {
  const { open, locked, selectedId, select } = useSession();
  const { scene } = open;
  // Which node's name is the field, the way the bin renames: the row's own text becomes it.
  const [renaming, setRenaming] = useState<string | null>(null);

  const duplicate = (node: SceneNode) => {
    const id = freshId();
    void editNodes(scene.id, (nodes) => duplicateNode(nodes, node.id, id)?.nodes ?? null).then(
      (taken) => taken && select(id),
    );
  };
  const remove = (node: SceneNode) => void editNodes(scene.id, (nodes) => deleteNode(nodes, node.id));

  const menuFor = (node: SceneNode): MenuEntry[] => [
    { label: "Rename", icon: "pencil", disabled: locked, onSelect: () => setRenaming(node.id) },
    { label: "Duplicate", icon: "plus", disabled: locked, onSelect: () => duplicate(node) },
    { type: "separator" },
    { label: "Delete", icon: "trash", tone: "danger", disabled: locked, onSelect: () => remove(node) },
  ];

  return (
    <section className="scene-outliner" aria-label="Outliner">
      <PanelToolbar>
        <h2 className="text-heading text-fg-heading">Outliner</h2>
        <Spacer />
        <span className="text-fg-muted numeric">{scene.nodes.length}</span>
      </PanelToolbar>
      {scene.nodes.length === 0 ? (
        <EmptyState>Nothing in this scene yet. Add a shape, a light or a camera.</EmptyState>
      ) : (
        <List className="scene-outliner-list" label="Nodes">
          {scene.nodes.map((node) => (
            <ContextMenu key={node.id} entries={menuFor(node)}>
              <Row
                selected={node.id === selectedId}
                className="scene-node"
                data-hidden={!node.visible || undefined}
                onClick={() => select(node.id)}
                onContextMenu={() => select(node.id)}
                onDoubleClick={() => !locked && setRenaming(node.id)}
              >
                <Icon name={iconFor(node.kind)} />
                <span className="scene-node-name">
                  {renaming === node.id && !locked ? (
                    <TextInput
                      focused
                      value={node.name}
                      ariaLabel="Node name"
                      onCommit={(name) => void editNodes(scene.id, (nodes) => renameNode(nodes, node.id, name))}
                      onDone={() => setRenaming(null)}
                    />
                  ) : (
                    node.name
                  )}
                </span>
                <IconButton
                  size="small"
                  icon={node.visible ? "eye" : "eyeOff"}
                  label={node.visible ? "Hide" : "Show"}
                  disabled={locked}
                  onClick={(e) => {
                    e.stopPropagation();
                    void editNodes(scene.id, (nodes) => setVisible(nodes, node.id, !node.visible));
                  }}
                />
              </Row>
            </ContextMenu>
          ))}
        </List>
      )}
    </section>
  );
}
