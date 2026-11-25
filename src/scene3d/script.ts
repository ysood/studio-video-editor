// The script editor's text, and what becomes of it when the document's script changes
// underneath it. The document owns the script: this holds only what is typed and has not
// been applied, plus the script that text was started from, which is how a change
// underneath is told apart from the person's own.

import { LIMITS } from "./validate";

export interface ScriptDraft {
  text: string;
  /** The document's script when `text` was last the same as it, or was started from. */
  base: string;
}

export const startDraft = (script: string): ScriptDraft => ({ text: script, base: script });

export const edited = (draft: ScriptDraft, text: string): ScriptDraft => ({ ...draft, text });

/** Whether there is typed text the document does not have. */
export function isDirty(draft: ScriptDraft, script: string): boolean {
  return draft.text !== script;
}

/**
 * The draft after the document's script is `script`. Unedited, it follows (an undo, an
 * agent's change). Edited, it keeps the person's text and remembers the script it was
 * started from, so `changedUnderneath` can say the layer's script moved. When what the
 * document now has is exactly the text (it was just applied), the draft is up to date.
 */
export function reconcile(draft: ScriptDraft, script: string): ScriptDraft {
  if (draft.base === script) return draft;
  if (draft.text === draft.base || draft.text === script) return startDraft(script);
  return draft;
}

/** The document's script moved while there is unsaved text that started from the old one. */
export function changedUnderneath(draft: ScriptDraft, script: string): boolean {
  return isDirty(draft, script) && draft.base !== script;
}

/** Revert: back to what the document has. */
export const reverted = (script: string): ScriptDraft => startDraft(script);

/** The size of a script as the core counts it, in UTF-8 bytes. */
export function scriptBytes(text: string): number {
  return new TextEncoder().encode(text).length;
}

/** How close the text is to the limit: shown from 80 percent, and over when it cannot be applied. */
export function usage(text: string): { bytes: number; limit: number; near: boolean; over: boolean } {
  const bytes = scriptBytes(text);
  const limit = LIMITS.script;
  return { bytes, limit, near: bytes >= limit * 0.8, over: bytes > limit };
}
