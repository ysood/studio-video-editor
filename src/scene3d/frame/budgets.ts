// How long a script may run, kept apart from ScriptHost so the frame's shell (which has
// no three.js) can size its watchdog from the same numbers without bundling the runtime.

/**
 * How long one entry into the script may run before its loops are stopped. Setup builds
 * geometry, so it gets room for a heavy script on a slow machine. A frame is drawn up to
 * sixty times a second: one that takes a second has already made the layer unusable and
 * impossible to bake, so it is stopped much sooner.
 */
export const SETUP_BUDGET_MS = 3000;
export const FRAME_BUDGET_MS = 1000;
