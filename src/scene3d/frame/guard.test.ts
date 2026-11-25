import { describe, expect, it } from "vitest";
import { GUARD_NAME, guarded } from "./guard";

/** Guards the script, then runs it with a guard that counts, answering what it returned. */
function run(source: string, ctx: unknown = {}): { result: unknown; calls: number } {
  const g = guarded(source);
  if ("error" in g) throw new Error(g.error);
  let calls = 0;
  const body = new Function("ctx", g.guardName, g.code) as (c: unknown, guard: () => void) => unknown;
  return { result: body(ctx, () => calls++), calls };
}

const code = (source: string): string => {
  const g = guarded(source);
  if ("error" in g) throw new Error(g.error);
  return g.code;
};

describe("which loops are guarded", () => {
  it.each([
    ["for", "for (let i = 0; i < 3; i++) { x++; }"],
    ["for-in", "for (const k in { a: 1, b: 2, c: 3 }) { x++; }"],
    ["for-of", "for (const v of [1, 2, 3]) { x++; }"],
    ["while", "let n = 0; while (n++ < 3) { x++; }"],
    ["do-while", "let n = 0; do { x++; } while (++n < 3);"],
  ])("a %s loop calls the guard on every pass", (_, loop) => {
    expect(run(`let x = 0; ${loop} return x;`).calls).toBe(3);
  });

  it("guards nested loops, each on its own passes", () => {
    expect(run("for (let i = 0; i < 3; i++) { for (let j = 0; j < 4; j++) { } }").calls).toBe(3 + 12);
  });

  it("guards loops inside functions, arrows, methods and callbacks", () => {
    const source = `
      function f() { for (;;) { break; } }
      const a = () => { while (true) { break; } };
      class K { m() { do { break; } while (true); } }
      const o = { m() { for (const x of [1]) { } } };
      [1, 2].forEach(() => { for (const x in { p: 1 }) { } });
      f(); a(); new K().m(); o.m();
    `;
    expect(run(source).calls).toBe(1 + 1 + 1 + 1 + 2);
  });

  it("braces a single-statement body and leaves its behaviour alone", () => {
    const source = "let x = 0; let n = 0; while (n < 5) n++; for (let i = 0; i < 4; i++) x += i; if (x) for (const v of [1]) x++; return [n, x];";
    expect(run(source).result).toEqual([5, 7]);
    expect(run("let n = 0; while (n < 2) while (n < 2) n++; return n;").result).toBe(2);
    expect(code("while (a) b++;")).toContain("{");
  });

  it("keeps labelled break and continue working", () => {
    const source = `
      let hits = 0;
      outer: for (let i = 0; i < 5; i++) {
        for (let j = 0; j < 5; j++) {
          if (j === 2) continue outer;
          if (i === 3) break outer;
          hits++;
        }
      }
      return hits;
    `;
    expect(run(source).result).toBe(6);
  });

  it("leaves a loop in a string, a template literal or a comment alone", () => {
    const source = "const a = 'while (true) {}'; const b = `for (;;) { ${1} }`; // while (x) {}\n/* do { } while (1) */ return a + b;";
    expect(code(source)).toBe(source);
  });
});

describe("what stays the same", () => {
  it("keeps the line count, and each loop on its own line", () => {
    const source = "let x = 0;\nfor (let i = 0; i < 2; i++)\n  x++;\n\nwhile (x < 5) {\n  x++;\n}\nreturn x;\n";
    const out = code(source);
    expect(out.split("\n")).toHaveLength(source.split("\n").length);
    expect(out.split("\n")[1]).toContain(`for (let i = 0; i < 2; i++)\n`.trim());
    expect(out.split("\n")[2]).toContain("x++;");
    expect(out.split("\n")[4]).toContain("while");
    expect(out.split("\n")[4]).toContain(GUARD_NAME);
  });

  it("still returns the per-frame function from a top-level return", () => {
    const { result } = run("let n = 0; for (let i = 0; i < 3; i++) n++; return (frame) => frame + n;");
    expect(typeof result).toBe("function");
    expect((result as (f: number) => number)(10)).toBe(13);
  });

  it("makes no change to a script with no loop", () => {
    expect(code("return 1;")).toBe("return 1;");
  });
});

describe("a script that does not parse", () => {
  it("is reported with its line, and gives no code", () => {
    const g = guarded("const a = 1;\nconst b = 2;\nconst c = ;");
    expect(g).toMatchObject({ line: 3 });
    expect("code" in g).toBe(false);
    expect((g as { error: string }).error).not.toMatch(/\(\d+:\d+\)/);
  });
});

describe("the guard's name", () => {
  it("is the default when nothing in the script uses it", () => {
    const g = guarded("while (x) {}") as { guardName: string };
    expect(g.guardName).toBe(GUARD_NAME);
  });

  it("is another when the source contains the default text", () => {
    const source = `const ${GUARD_NAME} = 1; while (x) { break; }`;
    const g = guarded(source) as { guardName: string; code: string };
    expect(g.guardName).not.toBe(GUARD_NAME);
    expect(source.includes(g.guardName)).toBe(false);
    expect(g.code).toContain(`${g.guardName}();`);
  });
});
