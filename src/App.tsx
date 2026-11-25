import { useEffect } from "react";
import { runAction } from "./actions";
import { onDocumentChanged, onJobFinished } from "./documentEvents";
import { events, ipc } from "./ipc";
import { useGlobalShortcuts } from "./keyboard";
import { useDocument, useShell, useStatus } from "./store";
import { useBaker } from "./scene3d/useBaker";
import { ChatDialogs } from "./panels/ChatPanel";
import { ExportDialog } from "./workspace/ExportDialog";
import { HomeScreen } from "./workspace/HomeScreen";
import { MatchSequenceDialog } from "./workspace/MatchSequenceDialog";
import { NewProjectDialog } from "./workspace/NewProjectDialog";
import { TopBar } from "./workspace/TopBar";
import { Workspace } from "./workspace/Workspace";

export function App() {
  const init = useDocument((s) => s.init);
  const initShell = useShell((s) => s.init);
  const exportOpen = useShell((s) => s.exportOpen);
  const setExportOpen = useShell((s) => s.setExportOpen);
  const hasProject = useDocument((s) => s.snapshot !== null);
  const ready = useDocument((s) => s.ready);
  // In the store rather than here, so File > New project can reach it too.
  const newProjectOpen = useShell((s) => s.newProjectOpen);
  const setNewProjectOpen = useShell((s) => s.setNewProjectOpen);

  useEffect(() => {
    void init();
    void initShell();
  }, [init, initShell]);

  // Events from Rust: background jobs and native menu choices.
  useEffect(() => {
    const { setJob, notify } = useStatus.getState();
    // Read each time, so that what is acted on is the document as it is when the
    // event arrives and not as it was when the listeners were put up.
    const asWindow = () => {
      const { snapshot, setSnapshot, edit } = useDocument.getState();
  const { notify, fail } = useStatus.getState();
      return { snapshot, setSnapshot, notify, fail, edit, read: ipc.snapshot };
    };
    const subscriptions = [
      events.onJobProgress((p) => setJob({ kind: p.kind, fraction: p.fraction })),
      events.onJobFinished((f) => {
        setJob(null);
        const what = f.kind === "render" ? "Render" : "Package";
        if (f.ok) notify("info", `${what} finished: ${f.output}`);
        else if (f.cancelled) notify("info", `${what} cancelled`);
        else notify("error", `${what} failed: ${f.message ?? "unknown error"}`);
        void onJobFinished(f, asWindow());
      }),
      events.onMenuAction((action) => runAction(action, "menu")),
      events.onDocumentChanged((change) => void onDocumentChanged(change, asWindow())),
    ];
    return () => {
      for (const s of subscriptions) void s.then((unlisten) => unlisten());
    };
  }, []);

  useGlobalShortcuts();
  useBaker();

  // Nothing until the first snapshot has been asked for, so the home screen does not
  // appear for a frame on the way into a project.
  if (!ready) return <div className="app" />;

  if (!hasProject) {
    return (
      <>
        <HomeScreen onNew={() => setNewProjectOpen(true)} />
        <NewProjectDialog open={newProjectOpen} onClose={() => setNewProjectOpen(false)} />
      </>
    );
  }

  return (
    <div className="app">
      <TopBar />
      <Workspace />
      <ExportDialog open={exportOpen} onClose={() => setExportOpen(false)} />
      <MatchSequenceDialog />
      <NewProjectDialog open={newProjectOpen} onClose={() => setNewProjectOpen(false)} />
      <ChatDialogs />
    </div>
  );
}
