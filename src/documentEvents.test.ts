import { describe, expect, it, vi } from "vitest";
import type { Snapshot } from "./bindings/Snapshot";
import { onDocumentChanged, onJobFinished, type Window } from "./documentEvents";

const snapshot = (revision: number, proxy: string | null = null): Snapshot =>
  ({
    project: { media: [{ id: "m1", name: "a.mov", proxy }] },
    history: { revision },
  }) as unknown as Snapshot;

function window(over: Partial<Window> = {}): Window {
  return {
    snapshot: snapshot(4),
    setSnapshot: vi.fn(),
    notify: vi.fn(),
    fail: vi.fn(),
    edit: vi.fn(async () => null),
    read: vi.fn(async () => snapshot(5)),
    ...over,
  };
}

describe("onDocumentChanged", () => {
  it("fetches and shows the document when the assistant moved it, and says what was done", async () => {
    const w = window();
    await onDocumentChanged({ revision: 5, label: "Split clips", source: "agent" }, w);
    expect(w.read).toHaveBeenCalledOnce();
    expect(w.setSnapshot).toHaveBeenCalledWith(snapshot(5));
    expect(w.notify).toHaveBeenCalledWith("info", "Assistant: Split clips");
  });

  it("does nothing for the window's own edit, which it already has", async () => {
    const w = window();
    await onDocumentChanged({ revision: 5, label: "Split clips", source: "app" }, w);
    expect(w.read).not.toHaveBeenCalled();
  });

  it("does nothing when it is already showing that revision", async () => {
    const w = window();
    await onDocumentChanged({ revision: 4, label: null, source: "agent" }, w);
    expect(w.read).not.toHaveBeenCalled();
  });

  it("reports a document that could not be read and leaves what is shown alone", async () => {
    const w = window({ read: vi.fn(async () => Promise.reject(new Error("gone"))) });
    await onDocumentChanged({ revision: 5, label: null, source: "agent" }, w);
    expect(w.fail).toHaveBeenCalledOnce();
    expect(w.setSnapshot).not.toHaveBeenCalled();
  });
});

describe("onJobFinished", () => {
  const failed = { kind: "render" as const, ok: false, cancelled: true, output: "/p/a.proxy.mp4", message: null };

  it("takes back a proxy whose render did not finish", async () => {
    const w = window({ snapshot: snapshot(4, "/p/a.proxy.mp4") });
    await onJobFinished(failed, w);
    expect(w.edit).toHaveBeenCalledWith({ type: "SetMediaProxy", mediaId: "m1", path: null });
  });

  it("leaves a proxy that was made, and a failed render that was not a proxy", async () => {
    const made = window({ snapshot: snapshot(4, "/p/a.proxy.mp4") });
    await onJobFinished({ ...failed, ok: true, cancelled: false }, made);
    expect(made.edit).not.toHaveBeenCalled();

    const other = window({ snapshot: snapshot(4, "/p/a.proxy.mp4") });
    await onJobFinished({ ...failed, output: "/out/cut.mp4" }, other);
    expect(other.edit).not.toHaveBeenCalled();
  });
});
