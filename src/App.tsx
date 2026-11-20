import { useEffect } from "react";
import { runAction } from "./actions";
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
    const subscriptions = [
      events.onJobProgress((p) => setJob({ kind: p.kind, fraction: p.fraction })),
      events.onJobFinished((f) => {
        setJob(null);
        const what = f.kind === "render" ? "Render" : "Package";
        if (f.ok) notify("info", `${what} finished: ${f.output}`);
        else if (f.cancelled) notify("info", `${what} cancelled`);
        else notify("error", `${what} failed: ${f.message ?? "unknown error"}`);
      }),
      events.onMenuAction((action) => runAction(action, "menu")),
      // The assistant edits the document from Rust, where no reply comes back to
      // this window. The event says only that it moved, so the picture of it is
      // asked for when it is not the one already shown.
      events.onDocumentChanged((change) => {
        const { snapshot, setSnapshot, fail } = useEditor.getState();
        if (change.source !== "agent" || snapshot?.history.revision === change.revision) return;
        void ipc
          .snapshot()
          .then((next) => {
            if (!next) return;
            setSnapshot(next);
            // Said, so that a timeline changing under the person watching it has a cause.
            if (change.label) useEditor.getState().notify("info", `Assistant: ${change.label}`);
          })
          .catch(fail);
      }),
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
