// The panels that answer questions about the selection, as one panel. The switch
// between them is the same centred control the bin uses to choose a bin, because it is
// the same question: which view of this panel am I looking at.
//
// Three views, in the order Resolve and Premiere both put them: what the thing is, then
// its picture, then its sound.

import { useEffect, useState } from "react";
import { useViewport } from "../store";
import { Panel, PanelBody, PanelToolbar, Segmented } from "../ui";
import { ClipAudioBody } from "./ClipAudioPanel";
import { ClipVideoBody } from "./ClipVideoPanel";
import { InspectorBody } from "./InspectorPanel";

type Properties = "inspector" | "video" | "audio";

export function PropertiesPanel() {
  const [showing, setShowing] = useState<Properties>("inspector");
  // Clicking a transition is asking for its settings, which the inspector shows. On
  // the Video or Audio view the click would otherwise seem to have done nothing.
  const transition = useViewport((s) => s.transition);
  useEffect(() => {
    if (transition !== null) setShowing("inspector");
  }, [transition]);
  return (
    <Panel>
      <PanelToolbar>
        <Segmented
          align="center"
          label="Properties"
          value={showing}
          onChange={(next) => setShowing(next as Properties)}
          options={[
            { value: "inspector", label: "Inspector" },
            { value: "video", label: "Video" },
            { value: "audio", label: "Audio" },
          ]}
        />
      </PanelToolbar>
      <PanelBody layout="sheet">
        {showing === "inspector" && <InspectorBody />}
        {showing === "video" && <ClipVideoBody />}
        {showing === "audio" && <ClipAudioBody />}
      </PanelBody>
    </Panel>
  );
}
