// A stand-in for the canvas in a worker, where there is no DOM. OrbitControls,
// TransformControls and the Picker are written against an element: they add listeners,
// ask for its size and rectangle, and (for OrbitControls) listen on its document. The
// shell forwards the real canvas's events as plain data and `dispatch` replays them
// here, so the controls cannot tell the difference.

// A listener is typed by whoever registers it (a PointerEvent handler, a KeyboardEvent
// handler), so the table of them cannot name one event type.
type Listener = (event: any) => void;

/** The part of an event target the controls use: listeners, and nothing else. */
export class Listeners {
  private readonly table = new Map<string, Set<Listener>>();

  /** Options (capture, passive) are ignored: there is one target and nothing to capture. */
  addEventListener(type: string, listener: Listener, _options?: unknown): void {
    let set = this.table.get(type);
    if (!set) this.table.set(type, (set = new Set()));
    set.add(listener);
  }

  removeEventListener(type: string, listener: Listener, _options?: unknown): void {
    this.table.get(type)?.delete(listener);
  }

  emit(event: { type: string }): void {
    // A copy, because a listener may remove itself (OrbitControls does on pointerup).
    for (const listener of [...(this.table.get(event.type) ?? [])]) listener(event);
  }
}

/** The document: where OrbitControls listens for the pointer once a drag has begun. */
export class DocumentProxy extends Listeners {
  /** TransformControls asks, and a worker never has the pointer locked. */
  readonly pointerLockElement = null;
}

export class ElementProxy extends Listeners {
  readonly style: Record<string, string> = {};
  readonly document = new DocumentProxy();
  clientWidth = 1;
  clientHeight = 1;

  get ownerDocument(): DocumentProxy {
    return this.document;
  }

  getRootNode(): DocumentProxy {
    return this.document;
  }

  /** The canvas's own corner is the origin, because the shell sends coordinates that way. */
  getBoundingClientRect(): { left: number; top: number; width: number; height: number } {
    return { left: 0, top: 0, width: this.clientWidth, height: this.clientHeight };
  }

  /** The shell holds the capture on the real canvas; there is nothing to do here. */
  setPointerCapture(_pointerId: number): void {}
  releasePointerCapture(_pointerId: number): void {}

  resize(width: number, height: number): void {
    this.clientWidth = width;
    this.clientHeight = height;
  }

  /** Replays an event the shell forwarded: the element's listeners first, then the document's. */
  dispatch(data: { type: string }): void {
    const event = { ...data, target: this, currentTarget: this, preventDefault() {}, stopPropagation() {} };
    this.emit(event);
    this.document.emit(event);
  }
}
