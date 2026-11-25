import { useState } from "react";
import { PanelBody, PanelToolbar, Segmented } from "../ui";
import { ObjectPanel } from "./ObjectPanel";
import { ScriptPanel } from "./ScriptPanel";

const TABS = [
  { value: "object", label: "Object" },
  { value: "script", label: "Script" },
];

/**
 * The right panel's lower half: the selected node's properties, or the layer's script.
 * Both stay mounted and the other is hidden, because the script's unapplied text is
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
      <div className="scene-tabpane" data-shown={tab === "script" || undefined}>
        <PanelBody layout="sheet">
          <ScriptPanel />
        </PanelBody>
      </div>
    </section>
  );
}
