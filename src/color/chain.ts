// A clip's chain of colour nodes as a list, and every change that can be made to one,
// as plain functions: a list in, a list out, nothing about the page, the store or the
// shell. What the colour page's buttons, its keys, a preset and an agent all do to a
// grade is one of these, so they are here once and tested by themselves.

import type { ColorNode } from "../bindings/ColorNode";
import type { ColorOperation } from "../bindings/ColorOperation";
import type { ColorSpace } from "../bindings/ColorSpace";
import type { Gamma } from "../bindings/Gamma";
import { operationNames } from "./grade";

/** What a picture's numbers are: a colour space and the gamma they are on. */
export type Encoding = { space: ColorSpace; gamma: Gamma };

/** The most nodes a clip may have, as the document allows. */
export const MOST_NODES = 64;

/** A new node for an operation, named for its kind unless told otherwise. */
export function newNode(
  operation: ColorOperation,
  name: string = operationNames[operation.type],
  enabled = true,
): ColorNode {
  return { id: crypto.randomUUID(), name, enabled, operation };
}

/** The chain with a node put in at a place. */
export function inserted(nodes: ColorNode[], at: number, node: ColorNode): ColorNode[] {
  const place = Math.max(0, Math.min(nodes.length, at));
  return [...nodes.slice(0, place), node, ...nodes.slice(place)];
}

/** The chain with one node moved to another place, or null where that is no move. */
export function moved(nodes: ColorNode[], from: number, to: number): ColorNode[] | null {
  if (from < 0 || to < 0 || from === to || from >= nodes.length || to >= nodes.length) return null;
  const next = [...nodes];
  const [node] = next.splice(from, 1);
  next.splice(to, 0, node!);
  return next;
}

/** The chain without a node. */
export function without(nodes: ColorNode[], id: string): ColorNode[] {
  return nodes.filter((node) => node.id !== id);
}

/** The chain with a node replaced by one of the same id. */
export function replaced(nodes: ColorNode[], next: ColorNode): ColorNode[] {
  return nodes.map((node) => (node.id === next.id ? next : node));
}

/** A chain's nodes as new ones: the same grade, for another clip. */
export function copied(nodes: ColorNode[]): ColorNode[] {
  return nodes.map((node) => ({ ...node, id: crypto.randomUUID() }));
}

/**
 * What the numbers are after the first `count` nodes of a chain: what the last colour
 * space transform among them that is switched on produced, or what the clip was shot
 * in. It is what a corrector's exposure and white balance go by, and where a new
 * transform starts from.
 */
export function arrivingAt(nodes: ColorNode[], count: number, source: Encoding): Encoding {
  return nodes.slice(0, Math.max(0, count)).reduce<Encoding>(
    (encoding, node) =>
      node.enabled && node.operation.type === "conversion"
        ? { space: node.operation.outputSpace, gamma: node.operation.outputGamma }
        : encoding,
    source,
  );
}

/**
 * A colour space transform that changes nothing yet: from what the numbers are to the
 * same, with tone mapping on for when its output is chosen.
 */
export function passThrough(arriving: Encoding): ColorOperation {
  return {
    type: "conversion",
    inputSpace: arriving.space,
    inputGamma: arriving.gamma,
    outputSpace: arriving.space,
    outputGamma: arriving.gamma,
    toneMapping: "daVinci",
  };
}

/** A LUT node before its file is chosen, which passes the picture through. */
export function emptyLut(): ColorOperation {
  return { type: "look", file: null, intensity: 1000 };
}
