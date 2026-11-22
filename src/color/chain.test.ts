import { describe, expect, it } from "vitest";
import type { ColorNode } from "../bindings/ColorNode";
import type { Encoding } from "../bindings/Encoding";
import { arrivingAt, copied, emptyLut, inserted, moved, newNode, passThrough, replaced, without } from "./chain";

const lut = (name: string) => newNode(emptyLut(), name);
const names = (nodes: ColorNode[]) => nodes.map((n) => n.name);

describe("changes to a chain of nodes", () => {
  const [a, b, c] = [lut("a"), lut("b"), lut("c")];
  const chain = [a, b, c];

  it("names a new node for its kind unless it is given a name", () => {
    expect(newNode(emptyLut()).name).toBe("LUT");
    expect(newNode(emptyLut(), "Film").name).toBe("Film");
    expect(newNode(emptyLut()).id).not.toBe(newNode(emptyLut()).id);
  });

  it("puts a node in at a place, and at an end where the place is past one", () => {
    const x = lut("x");
    expect(names(inserted(chain, 1, x))).toEqual(["a", "x", "b", "c"]);
    expect(names(inserted(chain, 99, x))).toEqual(["a", "b", "c", "x"]);
    expect(names(inserted(chain, -3, x))).toEqual(["x", "a", "b", "c"]);
    expect(names(chain)).toEqual(["a", "b", "c"]);
  });

  it("moves a node, and says when a move is none", () => {
    expect(names(moved(chain, 0, 2)!)).toEqual(["b", "c", "a"]);
    expect(names(moved(chain, 2, 0)!)).toEqual(["c", "a", "b"]);
    expect(moved(chain, 1, 1)).toBeNull();
    expect(moved(chain, 0, 3)).toBeNull();
    expect(moved(chain, -1, 0)).toBeNull();
  });

  it("removes and replaces a node by its id", () => {
    expect(names(without(chain, b.id))).toEqual(["a", "c"]);
    expect(names(replaced(chain, { ...b, name: "B" }))).toEqual(["a", "B", "c"]);
  });

  it("copies a grade as new nodes, the same but for their ids", () => {
    const copy = copied(chain);
    expect(names(copy)).toEqual(names(chain));
    expect(copy.map((n) => n.id)).not.toEqual(chain.map((n) => n.id));
  });
});

describe("what the numbers are along a chain", () => {
  // A Sony log clip as the core lays it in: into DaVinci Wide Gamut, out to Rec.709-A.
  const sony = { space: "sGamut3Cine", gamma: "sLog3" } as const;
  const transform = (name: string, from: Encoding, to: Encoding) =>
    newNode(
      {
        type: "conversion",
        inputSpace: from.space,
        inputGamma: from.gamma,
        outputSpace: to.space,
        outputGamma: to.gamma,
        toneMapping: "daVinci",
      },
      name,
    );
  const graded = { space: "daVinciWideGamut", gamma: "daVinciIntermediate" } as const;
  const delivery = { space: "rec709", gamma: "rec709A" } as const;
  const chain = [transform("CST IN", sony, graded), transform("CST OUT", graded, delivery)];

  it("is what the clip was shot in before any transform, and its output after one", () => {
    expect(arrivingAt(chain, 0, sony)).toEqual({ space: "sGamut3Cine", gamma: "sLog3" });
    expect(arrivingAt(chain, 1, sony)).toEqual({ space: "daVinciWideGamut", gamma: "daVinciIntermediate" });
    expect(arrivingAt(chain, 2, sony)).toEqual({ space: "rec709", gamma: "rec709A" });
  });

  it("looks past a transform that is switched off", () => {
    const off = [{ ...chain[0]!, enabled: false }, chain[1]!];
    expect(arrivingAt(off, 1, sony)).toEqual(sony);
  });

  it("starts a new transform from there, changing nothing", () => {
    const op = passThrough(arrivingAt(chain, 1, sony));
    expect(op).toMatchObject({
      type: "conversion",
      inputSpace: "daVinciWideGamut",
      inputGamma: "daVinciIntermediate",
      outputSpace: "daVinciWideGamut",
      outputGamma: "daVinciIntermediate",
    });
  });
});
