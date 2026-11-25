import { describe, expect, it } from "vitest";
import { blockedReason } from "./block";

describe("blockedReason", () => {
  const block = { script: "hang();", reason: "stopped" };

  it("holds back the exact script that hung", () => {
    expect(blockedReason(block, "hang();")).toBe("stopped");
  });

  it("lets any other text run, even a small edit", () => {
    expect(blockedReason(block, "hang(); ")).toBeNull();
    expect(blockedReason(block, "")).toBeNull();
  });

  it("blocks nothing before a hang", () => {
    expect(blockedReason(null, "hang();")).toBeNull();
  });
});
