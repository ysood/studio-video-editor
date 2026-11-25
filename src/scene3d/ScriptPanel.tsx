import { useState } from "react";
import { Button, CodeArea, Note } from "../ui";
import { editScene } from "./dispatch";
import { useSession } from "./session";
import { changedUnderneath, edited, isDirty, reconcile, reverted, startDraft, usage } from "./script";

/**
 * The layer's script. What is typed is a draft held here; the script itself is the
 * document's, changed only by Apply. If the document's script changes underneath an
 * untouched editor (an undo, an agent) the editor follows; if there is unapplied text
 * it is kept and the person is told the layer's script has moved.
 */
export function ScriptPanel() {
  const { open, locked, scriptError } = useSession();
  const { scene } = open;
  const [draft, setDraft] = useState(() => startDraft(scene.script));
  // Settled while drawing, not in an effect: an effect would draw the old text for a
  // frame first, and a change underneath arrives as a new scene.
  const settled = reconcile(draft, scene.script);
  if (settled !== draft) setDraft(settled);

  const dirty = isDirty(settled, scene.script);
  const size = usage(settled.text);
  const apply = () => {
    if (!dirty || locked || size.over) return;
    void editScene(scene.id, (current) => ({ type: "SetSceneScript", sceneId: current.id, script: settled.text }));
  };

  return (
    <div className="scene-script">
      <p className="scene-script-help">
        Runs once after the nodes are built. <code>ctx.THREE</code>, <code>ctx.scene</code>, <code>ctx.nodes</code> (by
        name), <code>ctx.camera</code> and <code>ctx.fps</code> are there. Return <code>(frame) =&gt; {"{}"}</code> to
        animate, and depend only on <code>frame</code>: the layer is baked to a movie.
      </p>
      <CodeArea
        className="scene-script-editor"
        value={settled.text}
        disabled={locked}
        ariaLabel="Script"
        onChange={(text) => setDraft(edited(settled, text))}
        onSubmit={apply}
      />
      {scriptError && (
        <p className="scene-script-error text-danger" role="alert">
          {scriptError}
        </p>
      )}
      {changedUnderneath(settled, scene.script) && (
        <Note>This layer's script has changed since you started. Apply keeps yours; Revert takes the layer's.</Note>
      )}
      <div className="scene-script-bar">
        <Button variant="solid" disabled={!dirty || locked || size.over} onClick={apply}>
          Apply
        </Button>
        <Button disabled={!dirty || locked} onClick={() => setDraft(reverted(scene.script))}>
          Revert
        </Button>
        <span className="scene-script-state" data-over={size.over || undefined}>
          {size.near
            ? `${(size.bytes / 1024).toFixed(1)} of ${size.limit / 1024} KiB`
            : dirty
              ? "Edited, not applied"
              : "Applied"}
        </span>
      </div>
    </div>
  );
}
