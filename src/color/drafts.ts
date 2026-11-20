// A grade that is still being dragged, shown on the player one table at a time.
//
// A table takes tens of milliseconds and a drag reports far more often than that, so
// only the newest position is ever sent, and the ones that arrive while one is being
// made are dropped for it. The value that is finally set is pushed as the last one, so
// the picture lands on it at once instead of waiting for the committed table, and a
// position from before it (a double click puts a slider back past where the drag left
// it) is never shown after it.

export class DraftQueue<T> {
  private busy = false;
  private waiting: T | null = null;

  constructor(private readonly send: (value: T) => Promise<unknown>) {}

  /**
   * Show this value as soon as the one being made is done. Says whether it starts a
   * drag, with nothing already waiting or on its way, which is when a caller has
   * anything to put away first.
   */
  push(value: T): boolean {
    const starts = !this.busy && this.waiting === null;
    this.waiting = value;
    void this.pump();
    return starts;
  }

  private async pump(): Promise<void> {
    if (this.busy || this.waiting === null) return;
    this.busy = true;
    const value = this.waiting;
    this.waiting = null;
    try {
      await this.send(value);
    } catch {
      // A draft that could not be shown leaves the picture as it was; the value set
      // on release is what matters, and it is shown by its own path.
    } finally {
      this.busy = false;
    }
    void this.pump();
  }
}
