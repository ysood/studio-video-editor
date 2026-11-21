// The controls that know what they are controlling.
//
// `src/ui` is the primitive layer: a button, a slider, a field. Nothing there knows
// what a clip is, which is what lets it be read and changed without knowing the
// document. These do know: a balance wheel is three numbers of a grade, a timecode
// field is a frame at a rate, a scope is a measurement of a picture. They are built
// out of the primitives and sit above them.
//
// Keeping them apart is not tidiness. A primitive layer that imports the document
// types grows document logic, and the next person reasonably follows the precedent.
// `npm run check:design` fails on a domain import under `src/ui`, so the line holds
// without anyone having to remember it.

export { BalanceWheel } from "./BalanceWheel";
export { CurveEditor } from "./CurveEditor";
export { CustomCurve } from "./CustomCurve";
export { HueCurve, type CurveAxis } from "./HueCurve";
export { Timecode } from "./Timecode";
export { VideoScopes } from "./VideoScopes";
