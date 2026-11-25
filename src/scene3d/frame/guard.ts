// A loop guard for a scene's script, which is untrusted code. The script is parsed and
// every loop body (for, for-in, for-of, while, do-while, at any depth, inside functions,
// arrows, methods and classes too) is made to call a guard first. The host gives the guard a deadline before it enters the script,
// and the guard throws once the deadline has passed, so `while (true) {}` ends in an
// error that is reported like any other, with the script's own line number, instead of
// costing a worker restart every time the project is opened or the layer is baked.
//
// What this does NOT cover, and nothing in this module can: a single call that never
// returns without looping in the script's own code. A catastrophic regular expression,
// `"x".repeat(2 ** 30)`, a huge `new Array(n).fill()`, or a loop whose body is itself
// one very slow call all run to the end before a guard gets a turn. Those are the
// worker's to catch: the runtime lives in one, and the shell terminates it when it stops
// answering (see Supervisor.ts), which is slower and has no line number. Unbounded
// recursion is not covered either, but it is not a hang: it ends in a stack overflow
// error, which the host already catches. The guard also looks at the clock only every few hundred
// iterations (see the host), so a loop whose body is slow is stopped late, not never.
// The sandbox is what protects the user's machine; the guard keeps a mistake, the
// common case, cheap and precise. The worker is the backstop for what it cannot stop.
//
// Text is only ever inserted, never removed or reflowed, and no insertion contains a
// newline, so every line of the guarded code is the same line of the original and the
// line numbers in errors stay the script's own.

import { parse, type Node } from "acorn";

/** Loops whose body runs again and again. */
const LOOPS = new Set(["ForStatement", "ForInStatement", "ForOfStatement", "WhileStatement", "DoWhileStatement"]);

/** What the guard is called until a script uses the same text for something of its own. */
export const GUARD_NAME = "__studioLoopGuard";

export type Guarded = { code: string; guardName: string } | { error: string; line?: number };

/** A name the source does not contain, so no identifier of the script can shadow it. */
function freeName(source: string): string {
  let name = GUARD_NAME;
  for (let n = 1; source.includes(name); n++) name = `${GUARD_NAME}${n}`;
  return name;
}

/** Answers the script with a guard call at the top of every loop body, or why it does not parse. */
export function guarded(source: string): Guarded {
  let tree: Node;
  try {
    // A script is a function body, so a top-level `return` is allowed.
    tree = parse(source, { ecmaVersion: "latest", sourceType: "script", allowReturnOutsideFunction: true });
  } catch (error) {
    const e = error as { message?: string; loc?: { line: number } };
    // Acorn appends "(line:column)" to its message; the line is reported on its own.
    const message = String(e.message ?? error).replace(/\s*\(\d+:\d+\)$/, "");
    return e.loc ? { error: message, line: e.loc.line } : { error: message };
  }

  const guardName = freeName(source);
  const call = `${guardName}();`;
  const inserts: { at: number; text: string }[] = [];
  visit(tree, (node) => {
    if (!LOOPS.has(node.type)) return;
    const body = (node as unknown as { body: Node }).body;
    if (body.type === "BlockStatement") {
      inserts.push({ at: body.start + 1, text: call });
    } else {
      // `while (x) y++;` has no braces to put a call in. Nested braceless loops insert
      // identical text at the same offset, so the order among them cannot matter.
      inserts.push({ at: body.start, text: `{${call}` }, { at: body.end, text: "}" });
    }
  });

  // From the end backwards, so an insert does not move the offsets still to come.
  let code = source;
  for (const { at, text } of inserts.sort((a, b) => b.at - a.at)) code = code.slice(0, at) + text + code.slice(at);
  return { code, guardName };
}

/** Calls `fn` for the node and every node below it, whatever field it hangs from. */
function visit(node: Node, fn: (node: Node) => void): void {
  fn(node);
  for (const value of Object.values(node)) {
    if (Array.isArray(value)) {
      for (const item of value) if (isNode(item)) visit(item, fn);
    } else if (isNode(value)) {
      visit(value, fn);
    }
  }
}

function isNode(value: unknown): value is Node {
  return typeof value === "object" && value !== null && typeof (value as Node).type === "string";
}
