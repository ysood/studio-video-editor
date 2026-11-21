import {
  DockviewReact,
  themeDark,
  type DockviewReadyEvent,
  type IDockviewPanelProps,
} from "dockview-react";
import "dockview-react/dist/styles/dockview.css";
import { useMemo, type FunctionComponent } from "react";
import { ColorWorkspace } from "../color/ColorWorkspace";
import { ChatPanel, chatMenu } from "../panels/ChatPanel";
import { MediaBinPanel } from "../panels/MediaBinPanel";
import { TimelinePanel } from "../panels/TimelinePanel";
import { useTheme } from "../theme";
import { PropertiesPanel } from "../panels/PropertiesPanel";
import { ViewerPanel } from "../panels/ViewerPanel";
import { useEditor } from "../store";
import { holdDock, resetLayout } from "./layout";
import { makeHeaderActions, PanelTab } from "./PanelHeader";


const components: Record<string, FunctionComponent<IDockviewPanelProps>> = {
  color: ColorWorkspace,
  bin: MediaBinPanel,
  viewer: ViewerPanel,
  inspector: PropertiesPanel,
  timeline: TimelinePanel,
  chat: ChatPanel,
};

function onReady(event: DockviewReadyEvent) {
  // Which workspace that turned out to be is the store's to know: the bar that
  // switches between them shows it.
  useEditor.getState().setWorkspace(holdDock(event.api), { arrange: false });
}

// The headless panels have no entries: both of their actions already live somewhere
// better. Importing is on the File menu, on the shortcut and on the empty bin's own
// button; adding a track is the plus in the timeline's toolbar. The assistant keeps its
// header, so its two rare actions go here rather than taking a row of a small panel.
const HeaderActions = makeHeaderActions(
  { chat: chatMenu },
  () => [{ label: "Reset layout", icon: "grid", onSelect: resetLayout }],
);

export function Workspace() {
  // The panels are cards with the window showing between them; the gap is the theme's.
  const gap = useTheme().space[3];
  const theme = useMemo(() => ({ ...themeDark, gap }), [gap]);
  return (
    <div className="dock" data-surface="chrome">
      <DockviewReact
        components={components}
        defaultTabComponent={PanelTab}
        rightHeaderActionsComponent={HeaderActions}
        onReady={onReady}
        theme={theme}
      />
    </div>
  );
}
