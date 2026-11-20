import { useEffect } from "react";
import { runAction } from "./actions";
import { onDocumentChanged, onJobFinished } from "./documentEvents";
import { events, ipc } from "./ipc";
import { useGlobalShortcuts } from "./keyboard";
import { useEditor } from "./store";
import { ChatDialogs } from "./panels/ChatPanel";
import { ExportDialog } from "./workspace/ExportDialog";
import { HomeScreen } from "./workspace/HomeScreen";
import { MatchSequenceDialog } from "./workspace/MatchSequenceDialog";
import { NewProjectDialog } from "./workspace/NewProjectDialog";
import { StatusBar } from "./workspace/StatusBar";
import { TopBar } from "./workspace/TopBar";
import { Workspace } from "./workspace/Workspace";

export function App() {
  const init = useEditor((s) => s.init);
  const exportOpen = useEditor((s) => s.exportOpen);
  const setExportOpen = useEditor((s) => s.setExportOpen);
  const hasProject = useEditor((s) => s.snapshot !== null);
  const ready = useEditor((s) => s.ready);
  // In the store rather than here, so File > New project can reach it too.
  const newProjectOpen = useEditor((s) => s.newProjectOpen);
  const setNewProjectOpen = useEditor((s) => s.setNewProjectOpen);

  useEffect(() => {
    void init();
  }, [init]);

  // Events from Rust: background jobs and native menu choices.
  useEffect(() => {
    const { setJob, notify } = useEditor.getState();
    // Read each time, so that what is acted on is the document as it is when the
    // event arrives and not as it was when the listeners were put up.
    const asWindow = () => {
      const { snapshot, setSnapshot, notify, fail, edit } = useEditor.getState();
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
      <StatusBar />
      <ExportDialog open={exportOpen} onClose={() => setExportOpen(false)} />
      <MatchSequenceDialog />
      <NewProjectDialog open={newProjectOpen} onClose={() => setNewProjectOpen(false)} />
      <ChatDialogs />
    </div>
  );
}
