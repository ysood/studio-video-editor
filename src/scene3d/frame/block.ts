// A script that hung a worker is not run again by its replacement, because it would
// hang that one too. Only that exact text is held back: any edit is a new script.

export interface Block {
  script: string;
  reason: string;
}

/** The reason to show instead of running `script`, or null when it may run. */
export function blockedReason(block: Block | null, script: string): string | null {
  return block !== null && block.script === script ? block.reason : null;
}
