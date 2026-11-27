import { useState } from "react";
import { PanelBody, PanelToolbar, Segmented } from "../ui";
import { ObjectPanel } from "./ObjectPanel";
import { ScenePanel } from "./ScenePanel";
import { ScriptPanel } from "./ScriptPanel";

const TABS = [
  { value: "object", label: "Object" },
  { value: "scene", label: "Scene" },
  { value: "script", label: "Script" },
];

/**
 * The right panel's lower half: the selected node's properties, the layer's own, or its
 * script. All stay mounted and the others are hidden, because the script's unapplied text is
 * held in its editor and switching to Object and back must not throw it away.
 */
export function InspectorTabs() {
  const [tab, setTab] = useState("object");
  return (
    <section className="scene-inspector" aria-label="Properties">
      <PanelToolbar>
        <Segmented align="center" label="Properties" value={tab} onChange={setTab} options={TABS} />
      </PanelToolbar>
      <div className="scene-tabpane" data-shown={tab === "object" || undefined}>
        <PanelBody layout="sheet">
          <ObjectPanel />
        </PanelBody>
      </div>
      <div className="scene-tabpane" data-shown={tab === "scene" || undefined}>
        <PanelBody layout="sheet">
          <ScenePanel />
        </PanelBody>
      </div>
      <div className="scene-tabpane" data-shown={tab === "script" || undefined}>
        <PanelBody layout="sheet">
          <ScriptPanel />
        </PanelBody>
      </div>
    </section>
  );
}
