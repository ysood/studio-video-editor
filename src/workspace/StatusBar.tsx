import { isBrowserPreview } from "../preview/mode";
import { useEditor } from "../store";
import { ProgressBar, Segmented } from "../ui";
import type { WorkspaceName } from "./layout";

/**
 * The bar along the bottom of the window: what just happened on the left, which
 * workspace is on in the middle, and what is running on the right.
 *
 * The workspace switch is here, in the middle of the bottom edge, for the reason
 * Resolve's pages are: it changes the whole window, so it belongs to the window's own
 * frame rather than to any panel in it, and the bottom edge is the one place that is
 * the same in every workspace.
 */
export function StatusBar() {
  const status = useEditor((s) => s.status);
  const job = useEditor((s) => s.job);
  const snapshot = useEditor((s) => s.snapshot);
  const workspace = useEditor((s) => s.workspace);
  const setWorkspace = useEditor((s) => s.setWorkspace);

  return (
    <footer className="statusbar" data-surface="chrome">
      <div className="statusbar-side" role="status">
        {status && <span className={status.kind === "error" ? "error" : undefined}>{status.text}</span>}
      </div>
      <Segmented
        label="Workspace"
        value={workspace}
        onChange={(next) => setWorkspace(next as WorkspaceName)}
        options={[
          { value: "edit", label: "Edit", icon: "timeline" },
          { value: "color", label: "Color", icon: "grade" },
          { value: "assistant", label: "Assistant", icon: "chat" },
        ]}
      />
      <div className="statusbar-side" data-end>
        {job && (
          <>
            <span>{job.kind === "render" ? "Rendering" : "Packaging"}</span>
            <ProgressBar fraction={job.fraction} />
            <span className="numeric">{Math.round(job.fraction * 100)}%</span>
          </>
        )}
        {isBrowserPreview ? (
          <span>Browser preview with sample data</span>
        ) : (
          snapshot && (
            // Isolated, or flipping the element to cut it from the left also moves the
            // path's leading slash to its end.
            <span className="statusbar-path" title={snapshot.path ?? undefined}>
              <bdi>{snapshot.path ?? "Not saved yet"}</bdi>
            </span>
          )
        )}
        <a className="statusbar-link" href="#gallery">
          Design gallery
        </a>
      </div>
    </footer>
  );
}
