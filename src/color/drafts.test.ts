import { describe, expect, it } from "vitest";
import { DraftQueue } from "./drafts";

/** A send that waits until the test lets it finish, and remembers what it was given. */
function controlled() {
  const sent: number[] = [];
  let finish: () => void = () => {};
  const send = (value: number) => {
    sent.push(value);
    return new Promise<void>((resolve) => {
      finish = resolve;
    });
  };
  return { sent, send, finish: () => finish() };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("DraftQueue", () => {
  it("sends the first position at once and only the newest of those that arrive meanwhile", async () => {
    const io = controlled();
    const queue = new DraftQueue(io.send);
    expect(queue.push(1)).toBe(true);
    expect(queue.push(2)).toBe(false);
    expect(queue.push(3)).toBe(false);
    expect(io.sent).toEqual([1]);
    io.finish();
    await settled();
    expect(io.sent).toEqual([1, 3]);
    io.finish();
    await settled();
    expect(io.sent).toEqual([1, 3]);
  });

  it("ends on the value that is set, never on a position from before it", async () => {
    // A drag to 5, then a double click that sets 0: 5 is waiting when 0 is pushed.
    const io = controlled();
    const queue = new DraftQueue(io.send);
    queue.push(1);
    queue.push(5);
    queue.push(0);
    io.finish();
    await settled();
    io.finish();
    await settled();
    expect(io.sent).toEqual([1, 0]);
  });

  it("keeps going after a draft that could not be shown", async () => {
    const sent: number[] = [];
    const queue = new DraftQueue((value: number) => {
      sent.push(value);
      return value === 1 ? Promise.reject(new Error("no table")) : Promise.resolve();
    });
    queue.push(1);
    queue.push(2);
    await settled();
    await settled();
    expect(sent).toEqual([1, 2]);
    expect(queue.push(3)).toBe(true);
  });
});
