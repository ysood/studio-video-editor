// A clip's chain of nodes as the colour page works on it: which node is selected, and
// everything that can be done to the chain, each of them one change from chain.ts
// written to the document. The page's menus, its keys and its inspector all go through
// here, so there is one place a grade is edited from.

import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState } from "react";
import type { Clip } from "../bindings/Clip";
import type { ColorNode } from "../bindings/ColorNode";
import type { ColorOperation } from "../bindings/ColorOperation";
import type { ScopeTrace } from "../bindings/ScopeTrace";
import type { Sequence } from "../bindings/Sequence";
import { ipc } from "../ipc";
import { clearExactFrame } from "../playback/exactFrame";
import { playsGraded } from "../playback/nativeViewer";
import { isBrowserPreview } from "../preview/mode";
import { useDocument, useStatus, useViewport } from "../store";
import {
  arrivingAt,
  copied,
  type Encoding,
  inserted,
  MOST_NODES,
  moved,
  newNode,
  replaced,
  without,
} from "./chain";
import { DraftQueue } from "./drafts";
import { defaultTimeline, newSerial, startingChain } from "./grade";

export type Chain = ReturnType<typeof useChain>;

export function useChain({
  sequence,
  clip,
  locked,
  source,
  detected,
  onScopes,
}: {
  sequence: Sequence | null;
  clip: Clip | undefined;
  /** Nothing may be changed: no clip, a locked track, or the picture is playing. */
  locked: boolean;
  /** What the clip was shot in, which a chain's CST IN starts from. */
  source: Encoding;
  /** Whether `source` is known yet, or its camera is still being asked. */
  detected: boolean;
  /** Hears the scopes of a grade while it is being dragged. */
  onScopes: (scopes: ScopeTrace) => void;
}) {
  const { edit } = useDocument.getState();
  const { fail } = useStatus.getState();
  const nodes = clip?.colorNodes ?? [];
  const managed = !!sequence?.timelineColor;

  // The selected node: the one chosen in this clip, else its first corrector.
  const [selected, setSelected] = useState<{ clip: string; id: string } | null>(null);
  const chosen = nodes.findIndex((n) => selected?.clip === clip?.id && n.id === selected?.id);
  const index =
    chosen >= 0 ? chosen : Math.max(0, nodes.findIndex((n) => n.operation.type === "serial"));
  const node = nodes[index];

  async function write(next: ColorNode[], focus?: string) {
    if (!clip || locked) return;
    const report = await edit({
      type: "SetClipColorNodes",
      clipId: clip.id,
      expected: nodes,
      nodes: next,
    });
    if (report && focus) setSelected({ clip: clip.id, id: focus });
  }

  // A grade being dragged is shown on the player from a table of its own, the newest
  // position only, and nothing still waiting once the value is set (see drafts.ts).
  // Each draft also brings back the scopes of the frame it was made at, from the same
  // table, so they move with the picture.
  const report = useRef(onScopes);
  report.current = onScopes;
  const drafts = useRef(
    new DraftQueue(
      async (draft: { sequenceId: string; clipId: string; nodes: ColorNode[]; frame: number }) => {
        const scopes = await ipc.viewerDraftTable(draft.sequenceId, draft.clipId, draft.nodes, draft.frame);
        if (scopes) report.current(scopes);
      },
    ),
  );
  /** Show a node as it would be, without writing it: for a control being dragged. */
  function preview(next: ColorNode) {
    if (!sequence || !clip || isBrowserPreview || !playsGraded(sequence)) return;
    const starts = drafts.current.push({
      sequenceId: sequence.id,
      clipId: clip.id,
      nodes: replaced(nodes, next),
      frame: useViewport.getState().playhead,
    });
    // The rendered still from before the drag would hide the drag's grade.
    if (starts) clearExactFrame();
  }
  function update(next: ColorNode) {
    // The set value is shown at once, the same table the commit is about to make.
    preview(next);
    void write(replaced(nodes, next));
  }

  /** Put a new node after the selected one, or first in an empty chain. */
  function insert(operation: ColorOperation, name?: string, enabled = true) {
    const next = newNode(operation, name, enabled);
    void write(inserted(nodes, node ? index + 1 : 0, next), next.id);
  }
  /** A new corrector beside the selected node, as DaVinci Resolve's Option-S and Shift-S. */
  function addSerial(where: "after" | "before") {
    if (nodes.length >= MOST_NODES) return;
    const next = newNode(newSerial());
    const at = !node ? nodes.length : where === "after" ? index + 1 : index;
    void write(inserted(nodes, at, next), next.id);
  }
  function move(from: number, to: number) {
    const next = locked ? null : moved(nodes, from, to);
    if (next) void write(next, nodes[from]!.id);
  }

  // A LUT's file, from the file picker: for the selected LUT node, or a new one.
  /** Use this file, whether it came from the library or from the picker. */
  async function useLut(path: string, replace: boolean) {
    try {
      // A LUT node holds the file and what was in it; it maps whatever reaches it.
      if (replace && node?.operation.type === "look") {
        const file = { path, sha256: await ipc.lutDigest(path) };
        update({ ...node, operation: { ...node.operation, file } });
      } else if (managed) {
        const file = { path, sha256: await ipc.lutDigest(path) };
        insert({ type: "look", file, intensity: 1000 }, "LUT");
      } else if (replace && node) {
        update({ ...node, operation: { type: "lut", path } });
      } else {
        insert({ type: "lut", path });
      }
    } catch (error) {
      fail(error);
    }
  }

  /** The picker, for a LUT that is not in the library. */
  async function chooseLut(replace: boolean) {
    try {
      const path = await open({
        title: "Choose a lookup table",
        multiple: false,
        filters: [{ name: "Lookup table", extensions: ["cube", "3dl"] }],
      });
      if (typeof path !== "string") return;
      await useLut(path, replace);
    } catch (error) {
      fail(error);
    }
  }

  const [clipboard, setClipboard] = useState<ColorNode[] | null>(null);

  // A clip arrives on the colour page with its CST IN and CST OUT already in place,
  // set from what its camera says, as a grade is begun in DaVinci Resolve. Once for
  // each clip in a session: a chain that is then emptied on purpose stays empty.
  const begun = useRef(new Set<string>());
  const sequenceId = sequence?.id;
  const clipId = clip?.id;
  const empty = nodes.length === 0;
  useEffect(() => {
    if (!sequenceId || !clipId || !empty || locked || !detected || isBrowserPreview) return;
    if (begun.current.has(clipId)) return;
    begun.current.add(clipId);
    void (async () => {
      if (
        !managed &&
        !(await edit({
          type: "SetSequenceColor",
          sequenceId,
          configuration: defaultTimeline,
        }))
      )
        return;
      await edit({
        type: "SetClipColorNodes",
        clipId,
        nodes: startingChain(source),
        expected: null,
      });
    })();
    // `source` follows `detected` and the clip; listing it would only rerun this.
  }, [sequenceId, clipId, empty, locked, detected, managed]);

  return {
    nodes,
    /** The selected node and where it is, where there is one. */
    node,
    index,
    select: (id: string) => clip && setSelected({ clip: clip.id, id }),
    /** What the numbers are where a new node would go. */
    arriving: arrivingAt(nodes, node ? index + 1 : 0, source),
    locked,
    full: nodes.length >= MOST_NODES,
    update,
    preview,
    insert,
    addSerial,
    move,
    chooseLut,
    useLut,
    remove: () => node && void write(without(nodes, node.id)),
    toggle: () => node && update({ ...node, enabled: !node.enabled }),
    duplicate: () => node && insert(node.operation, node.name, node.enabled),
    copy: () => setClipboard(nodes),
    paste: () => clipboard && void write(copied(clipboard)),
    canPaste: !!clipboard,
    /** Put the nodes a clip starts with back, in a chain that was emptied. */
    restore: () => void write(startingChain(source)),
  };
}
