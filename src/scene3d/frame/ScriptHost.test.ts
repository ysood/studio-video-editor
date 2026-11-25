import { Mesh } from "three";
import { describe, expect, it } from "vitest";
import { newScene, theme } from "../fixtures";
import { SceneGraph } from "./SceneGraph";
import { ScriptHost } from "./ScriptHost";

/** A world as the runtime makes one: a graph, and a host that belongs to it. */
function world(fps = 24) {
  const graph = new SceneGraph(theme.ambient);
  graph.update(newScene());
  graph.pose(0);
  return { graph, host: new ScriptHost(graph, fps) };
}

const meshes = (graph: SceneGraph) => graph.scene.children.filter((o) => o instanceof Mesh && !o.userData.nodeId);

const ADDS_A_TORUS = `
  const torus = new ctx.THREE.Mesh(new ctx.THREE.TorusGeometry(1, 0.2), new ctx.THREE.MeshBasicMaterial());
  torus.name = "torus";
  ctx.scene.add(torus);
  return (frame) => { torus.position.x = frame; ctx.nodes.Cube.rotation.y = frame / 10; };
`;

describe("running a script", () => {
  it("gives it the three.js scene, the nodes by name, the camera, the rate and THREE", () => {
    const { graph, host } = world(30);
    let seen: unknown;
    (globalThis as { probe?: (ctx: unknown) => void }).probe = (ctx) => (seen = ctx);
    expect(host.run("globalThis.probe(ctx);")).toBeNull();
    const ctx = seen as Record<string, unknown>;
    expect(ctx.scene).toBe(graph.scene);
    expect(ctx.nodes).toEqual(graph.named());
    expect(ctx.camera).toBe(graph.camera);
    expect(ctx.fps).toBe(30);
    expect(typeof ctx.THREE).toBe("object");
  });

  it("runs setup once and the returned function for each frame", () => {
    const { graph, host } = world();
    expect(host.run(ADDS_A_TORUS)).toBeNull();
    expect(meshes(graph)).toHaveLength(1);
    expect(host.frame(12)).toBeNull();
    expect(meshes(graph)[0]?.position.x).toBe(12);
    expect(graph.object("cube")?.rotation.y).toBeCloseTo(1.2);
  });

  it("treats an empty script as no error", () => {
    const { host } = world();
    expect(host.run("")).toBeNull();
    expect(host.run("  \n ")).toBeNull();
    expect(host.frame(3)).toBeNull();
  });

  it("is strict, so an undeclared assignment is an error and not a global", () => {
    const { host } = world();
    expect(host.run("oops = 1;")).toMatch(/ReferenceError/);
  });
});

describe("re-running", () => {
  it("does not leak: the world is replaced, and what the script made is freed", () => {
    const first = world();
    first.host.run(ADDS_A_TORUS);
    const torus = meshes(first.graph)[0] as Mesh;
    let freed = 0;
    torus.geometry.addEventListener("dispose", () => freed++);

    first.graph.dispose();
    expect(first.graph.scene.children).toHaveLength(0);
    expect(freed).toBe(1);

    const second = world();
    second.host.run(ADDS_A_TORUS);
    expect(meshes(second.graph)).toHaveLength(1);
    expect(second.graph.scene.children).toHaveLength(5);
  });
});

describe("errors", () => {
  it("reports a syntax error and builds nothing", () => {
    const { graph, host } = world();
    expect(host.run("const torus = ;")).toMatch(/^SyntaxError/);
    expect(meshes(graph)).toHaveLength(0);
    expect(host.frame(1)).toBeNull();
  });

  it("reports a throw in setup with its line, and contains it", () => {
    const { host } = world();
    const error = host.run("const a = 1;\nthrow new Error('boom');");
    expect(error).toBe("Error: boom (line 2)");
  });

  it("reports a throwing per-frame function once, then leaves it off", () => {
    const { graph, host } = world();
    host.run("let calls = 0; return (frame) => { calls++; ctx.nodes.Cube.position.x = calls; if (frame > 1) throw new Error('late'); };");
    expect(host.frame(0)).toBeNull();
    expect(host.frame(2)).toMatch(/^Error: late \(line 1\)$/);
    const x = graph.object("cube")?.position.x;
    expect(host.frame(3)).toBeNull();
    expect(graph.object("cube")?.position.x).toBe(x);
  });

  it("ignores a return value that is not a function", () => {
    const { host } = world();
    expect(host.run("return 5;")).toBeNull();
    expect(host.frame(1)).toBeNull();
  });
});

describe("the time budget", () => {
  /** Budgets of a few milliseconds, so a stopped loop costs a test no real time. */
  const tiny = { setupMs: 20, frameMs: 20 };
  const tinyWorld = () => {
    const graph = new SceneGraph(theme.ambient);
    graph.update(newScene());
    graph.pose(0);
    return { graph, host: new ScriptHost(graph, 24, tiny) };
  };

  it("stops an endless loop in setup, reports it, and stays usable", () => {
    const { graph, host } = tinyWorld();
    const error = host.run("ctx.scene.add(new ctx.THREE.Mesh());\nwhile (true) {}");
    expect(error).toMatch(/ran too long and was stopped/);
    expect(error).toMatch(/20 ms/);
    expect(error).toMatch(/\(line 2\)/);
    expect(host.frame(1)).toBeNull();
    // The next run is on a fresh graph in the app, and here on the same host it still works.
    expect(host.run(ADDS_A_TORUS)).toBeNull();
    expect(meshes(graph).length).toBeGreaterThan(0);
    expect(host.frame(4)).toBeNull();
  });

  it("stops an endless loop in the per-frame function once, and disables it", () => {
    const { graph, host } = tinyWorld();
    expect(host.run("return (frame) => { ctx.nodes.Cube.position.x = frame; if (frame > 1) { for (;;) {} } };")).toBeNull();
    expect(host.frame(1)).toBeNull();
    expect(host.frame(2)).toMatch(/ran too long and was stopped/);
    const x = graph.object("cube")?.position.x;
    expect(host.frame(3)).toBeNull();
    expect(graph.object("cube")?.position.x).toBe(x);
  });

  it("lets a long but finite loop under the budget finish", () => {
    const { host } = tinyWorld();
    expect(host.run("let n = 0; for (let i = 0; i < 100000; i++) n += i; globalThis.__sum = n;")).toBeNull();
    expect((globalThis as { __sum?: number }).__sum).toBe(4999950000);
  });

  it("still reports an ordinary throw with its own message and line", () => {
    const { host } = tinyWorld();
    expect(host.run("const a = 1;\nfor (let i = 0; i < 2; i++) {\n  throw new Error('boom');\n}")).toBe("Error: boom (line 3)");
  });

  it("reports a syntax error with its line and runs nothing", () => {
    const { graph, host } = tinyWorld();
    expect(host.run("ctx.scene.add(new ctx.THREE.Mesh());\nconst x = ;")).toMatch(/^SyntaxError: .* \(line 2\)$/);
    expect(meshes(graph)).toHaveLength(0);
  });
});
