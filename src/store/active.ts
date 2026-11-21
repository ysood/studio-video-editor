// The sequence the window is showing: a question for the document and the viewport
// together, so it lives with neither.
//
// Here rather than in `document` because the document does not record which sequence is
// open (ADR-0004), and the viewport does; and because a function in `document` that
// read the viewport would make the two modules import each other.

import type { Sequence } from "../bindings/Sequence";
import { activeSequence } from "../sequences";
import { useDocument } from "./document";
import { useViewport } from "./viewport";

/**
 * The sequence this window is showing, or null before a project has loaded. Components
 * read the timeline through this rather than reaching into the project, so switching
 * sequences is one place rather than thirty.
 */
export function useActiveSequence(): Sequence | null {
  const snapshot = useDocument((s) => s.snapshot);
  const id = useViewport((s) => s.activeSequenceId);
  return snapshot ? activeSequence(snapshot.project, id) : null;
}
