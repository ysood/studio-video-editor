// The window's state, in four stores: what the document is, where the window is
// looking, what the window itself is doing, and what it is telling the person.
//
// One store held all of it. It worked, and it meant that adding a dialog edited the
// same object that holds the project, that every panel subscribing to anything
// subscribed to everything, and that nothing recorded which parts of the state belong
// to the document and which are this window's own view of it.
//
// The dependencies run one way: `status` is a leaf, `document` reports to it, `viewport`
// follows `document` through a subscription, and `shell` knows about none of them.

export { useActiveSequence } from "./active";
export { useDocument } from "./document";
export { useShell, type PendingInsert } from "./shell";
export { useStatus, fail, notify, type JobState, type StatusMessage } from "./status";
export { useViewport, ZOOM_MAX, ZOOM_MIN } from "./viewport";
