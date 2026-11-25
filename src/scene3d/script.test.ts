import { describe, expect, it } from "vitest";
import { changedUnderneath, edited, isDirty, reconcile, reverted, scriptBytes, startDraft, usage } from "./script";

describe("script draft", () => {
  it("starts as the document's script and is not dirty", () => {
    const draft = startDraft("a");
    expect(isDirty(draft, "a")).toBe(false);
  });

  it("is dirty once typed in, and clean again when typed back", () => {
    const draft = edited(startDraft("a"), "ab");
    expect(isDirty(draft, "a")).toBe(true);
    expect(isDirty(edited(draft, "a"), "a")).toBe(false);
  });

  it("follows the document while unedited (an undo, an agent)", () => {
    expect(reconcile(startDraft("a"), "b")).toEqual({ text: "b", base: "b" });
  });

  it("keeps the person's text when the document changes underneath it, and says so", () => {
    const draft = edited(startDraft("a"), "mine");
    const next = reconcile(draft, "theirs");
    expect(next.text).toBe("mine");
    expect(changedUnderneath(next, "theirs")).toBe(true);
    expect(isDirty(next, "theirs")).toBe(true);
  });

  it("is up to date when the document now has exactly what was typed (it was applied)", () => {
    const next = reconcile(edited(startDraft("a"), "mine"), "mine");
    expect(next).toEqual({ text: "mine", base: "mine" });
    expect(changedUnderneath(next, "mine")).toBe(false);
  });

  it("does not say the script changed when it did not", () => {
    expect(changedUnderneath(edited(startDraft("a"), "mine"), "a")).toBe(false);
    expect(reconcile(startDraft("a"), "a")).toEqual(startDraft("a"));
  });

  it("revert goes back to the document's script", () => {
    expect(reverted("b")).toEqual({ text: "b", base: "b" });
  });
});

describe("usage", () => {
  it("counts UTF-8 bytes as the core does, not characters", () => {
    expect(scriptBytes("é")).toBe(2);
  });

  it("is quiet until 80 percent of 64 KiB and over past it", () => {
    expect(usage("x".repeat(100))).toMatchObject({ near: false, over: false });
    expect(usage("x".repeat(52_429))).toMatchObject({ near: true, over: false });
    expect(usage("x".repeat(65_537))).toMatchObject({ near: true, over: true });
    expect(usage("x".repeat(65_536)).over).toBe(false);
  });
});
