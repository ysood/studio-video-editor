import { describe, expect, it } from "vitest";
import { sourceOf, startingChain } from "./grade";

const transforms = (profile: Parameters<typeof sourceOf>[0]) =>
  startingChain(sourceOf(profile)).map((node) => {
    if (node.operation.type !== "conversion") throw new Error("a chain starts as two transforms");
    return { name: node.name, ...node.operation };
  });

describe("the nodes a clip starts with", () => {
  it("takes Sony log into DaVinci Wide Gamut / Intermediate and back out to Rec.709-A", () => {
    const [into, out] = transforms("sonySLog3SGamut3Cine");
    expect(into).toMatchObject({
      name: "CST IN",
      inputSpace: "sGamut3Cine",
      inputGamma: "sLog3",
      outputSpace: "daVinciWideGamut",
      outputGamma: "daVinciIntermediate",
      toneMapping: "daVinci",
    });
    expect(out).toMatchObject({
      name: "CST OUT",
      inputSpace: "daVinciWideGamut",
      inputGamma: "daVinciIntermediate",
      outputSpace: "rec709",
      outputGamma: "rec709A",
      toneMapping: "daVinci",
    });
  });

  it("leaves a clip that says nothing where it is: both transforms change nothing", () => {
    for (const node of transforms(null)) {
      expect(node).toMatchObject({
        inputSpace: "rec709",
        inputGamma: "rec709A",
        outputSpace: "rec709",
        outputGamma: "rec709A",
        toneMapping: "daVinci",
      });
    }
  });

  it("hands CST OUT what CST IN produced", () => {
    for (const profile of ["sonySLog3SGamut3", "finishedRec709", null] as const) {
      const [into, out] = transforms(profile);
      expect([out!.inputSpace, out!.inputGamma]).toEqual([into!.outputSpace, into!.outputGamma]);
    }
  });
});
