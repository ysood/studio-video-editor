import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Snapshot } from "../bindings/Snapshot";
import { sampleSnapshot } from "../preview/sampleProject";
import { useDocument, useViewport } from "./index";

/** The sample project with a second, empty sequence added. */
function twoSequences(): Snapshot {
  const snapshot = sampleSnapshot();
  const first = snapshot.project.sequences[0]!;
  const second = { ...first, id: "sequence-2", name: "Sequence 2", tracks: [] };
  return { ...snapshot, project: { ...snapshot.project, sequences: [first, second] } };
}

describe("switching sequences", () => {
  beforeEach(() => {
    // These tests run under node, where there is no localStorage. The store treats it
    // as a convenience and works without it, but remembering is what we are checking.
    const saved = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => saved.get(key) ?? null,
      setItem: (key: string, value: string) => void saved.set(key, value),
      removeItem: (key: string) => void saved.delete(key),
      clear: () => saved.clear(),
    });
    useViewport.setState({ activeSequenceId: null, views: {}, playhead: 0, zoom: 4, scrollX: 0 });
  });

  it("keeps each sequence's playhead and zoom", () => {
    const snapshot = twoSequences();
    const doc = useDocument.getState();
    doc.setSnapshot(snapshot);

    // Move about in the first, then switch away and back.
    useViewport.getState().setPlayhead(120);
    useViewport.getState().setZoom(12);
    useViewport.getState().setActiveSequence("sequence-2");

    expect(useViewport.getState().playhead).toBe(0);
    expect(useViewport.getState().zoom).toBe(4);

    useViewport.getState().setActiveSequence(snapshot.project.sequences[0]!.id);
    expect(useViewport.getState().playhead).toBe(120);
    expect(useViewport.getState().zoom).toBe(12);
  });

  it("stays put when asked for the sequence already open", () => {
    const snapshot = twoSequences();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().setPlayhead(42);
    // Null means the first sequence, so naming it is not a switch.
    useViewport.getState().setActiveSequence(snapshot.project.sequences[0]!.id);
    expect(useViewport.getState().playhead).toBe(42);
  });

  it("reopens the project on the sequence it was left on", () => {
    const snapshot = twoSequences();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().setActiveSequence("sequence-2");

    // A fresh session: the store forgets, local storage does not.
    useViewport.setState({ activeSequenceId: null, views: {} });
    useDocument.getState().setSnapshot(snapshot);
    expect(useViewport.getState().activeSequenceId).toBe("sequence-2");
  });

  it("falls back when the remembered sequence has been deleted", () => {
    const snapshot = twoSequences();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().setActiveSequence("sequence-2");

    const without = {
      ...snapshot,
      project: { ...snapshot.project, sequences: [snapshot.project.sequences[0]!] },
    };
    useViewport.setState({ activeSequenceId: null, views: {} });
    useDocument.getState().setSnapshot(without);
    expect(useViewport.getState().activeSequenceId).toBeNull();
  });
});

describe("the clip the 3D workspace is open on", () => {
  const sceneClipId = (snapshot: Snapshot) =>
    snapshot.project.sequences[0]!.tracks.flatMap((t) => t.clips).find((c) => c.source.type === "scene")!.id;

  beforeEach(() => {
    useViewport.setState({ sceneClip: null, selection: [] });
  });

  it("is opened by clip", () => {
    const snapshot = sampleSnapshot();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().openScene(sceneClipId(snapshot));
    expect(useViewport.getState().sceneClip).toBe(sceneClipId(snapshot));
  });

  it("is let go when the clip is deleted", () => {
    const snapshot = sampleSnapshot();
    useDocument.getState().setSnapshot(snapshot);
    const id = sceneClipId(snapshot);
    useViewport.getState().openScene(id);
    const without = {
      ...snapshot,
      project: {
        ...snapshot.project,
        sequences: snapshot.project.sequences.map((q) => ({
          ...q,
          tracks: q.tracks.map((t) => ({ ...t, clips: t.clips.filter((c) => c.id !== id) })),
        })),
      },
    };
    useDocument.getState().setSnapshot(without);
    expect(useViewport.getState().sceneClip).toBeNull();
  });

  it("is kept through an edit that leaves the clip where it was", () => {
    const snapshot = sampleSnapshot();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().openScene(sceneClipId(snapshot));
    useDocument.getState().setSnapshot({ ...snapshot, project: { ...snapshot.project } });
    expect(useViewport.getState().sceneClip).toBe(sceneClipId(snapshot));
  });

  it("is let go when the project is closed", () => {
    const snapshot = sampleSnapshot();
    useDocument.getState().setSnapshot(snapshot);
    useViewport.getState().openScene(sceneClipId(snapshot));
    useViewport.setState({ activeSequenceId: snapshot.project.sequences[0]!.id });
    useDocument.setState({ snapshot: null });
    expect(useViewport.getState().sceneClip).toBeNull();
  });
});
