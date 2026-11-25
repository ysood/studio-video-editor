import { describe, expect, it } from "vitest";
import { ElementProxy } from "./ElementProxy";

describe("ElementProxy", () => {
  it("calls the element's listeners and then the document's", () => {
    const proxy = new ElementProxy();
    const seen: string[] = [];
    proxy.addEventListener("pointermove", () => seen.push("element"));
    proxy.ownerDocument.addEventListener("pointermove", () => seen.push("document"));
    proxy.dispatch({ type: "pointermove" });
    expect(seen).toEqual(["element", "document"]);
  });

  it("only calls listeners of the event's own type", () => {
    const proxy = new ElementProxy();
    let calls = 0;
    proxy.addEventListener("wheel", () => calls++);
    proxy.dispatch({ type: "pointerdown" });
    expect(calls).toBe(0);
  });

  it("stops calling a listener that was removed, and survives one removing itself", () => {
    const proxy = new ElementProxy();
    let calls = 0;
    const once = () => {
      calls++;
      proxy.ownerDocument.removeEventListener("pointerup", once);
    };
    proxy.ownerDocument.addEventListener("pointerup", once);
    proxy.dispatch({ type: "pointerup" });
    proxy.dispatch({ type: "pointerup" });
    expect(calls).toBe(1);

    const gone = () => calls++;
    proxy.addEventListener("keydown", gone);
    proxy.removeEventListener("keydown", gone);
    proxy.dispatch({ type: "keydown" });
    expect(calls).toBe(1);
  });

  it("reports the size it was resized to, with its corner at the origin", () => {
    const proxy = new ElementProxy();
    proxy.resize(640, 360);
    expect(proxy.clientWidth).toBe(640);
    expect(proxy.clientHeight).toBe(360);
    expect(proxy.getBoundingClientRect()).toEqual({ left: 0, top: 0, width: 640, height: 360 });
  });

  it("gives the event the methods the controls call", () => {
    const proxy = new ElementProxy();
    let prevented = false;
    proxy.addEventListener("wheel", (e: { preventDefault(): void; stopPropagation(): void }) => {
      e.preventDefault();
      e.stopPropagation();
      prevented = true;
    });
    proxy.dispatch({ type: "wheel" });
    expect(prevented).toBe(true);
  });

  it("is its own document and root node, and nothing holds the pointer lock", () => {
    const proxy = new ElementProxy();
    expect(proxy.getRootNode()).toBe(proxy.ownerDocument);
    expect(proxy.ownerDocument.pointerLockElement).toBeNull();
  });
});
