# ADR-0011: 3D layers are scenes the project owns, baked to a movie

Status: accepted, 2026-11-25

## Context

A 3D layer is a three.js scene that sits on the timeline like any other clip: it is
moved, trimmed and split in the edit workspace, and double clicking it opens the 3D
workspace, where the scene is built. An agent has to be able to build one too, without
the catalogue growing a tool per kind of object.

Three things constrain the design.

- The Rust core owns the document, and everything in it is integers so that undo can
  compare whole projects.
- On macOS the picture is an `AVPlayerLayer` in a native view above the webview
  (ADR-0003), so a live WebGL canvas cannot be composited between two video tracks. The
  render is FFmpeg, which cannot draw a scene at all.
- A scene carries code. A project file is untrusted input, and so is whatever an agent
  sends, and the webview that would run that code can reach every IPC command.

## Decision

**One object.** A `Scene` lives in `Project.scenes`, beside `media` and `sequences`, and
is shown in the bin. A clip plays one through `ClipSource::Scene { sceneId, sourceStart }`.
The clip holds a reference and nothing else, so the 3D workspace, the bin and every clip
of a scene edit the same object, and a split leaves two clips of one scene the way it
leaves two clips of one file.

**The clip owns time.** A scene has no length. Like a still, a clip of it can be any
length, and frame `n` of the scene is source frame `n` of the clip. The 3D workspace is
opened on a clip, and its time strip covers exactly that clip's source range: a key
cannot be placed outside it. How long the layer is, is decided on the timeline only.

**A scene is a list of nodes and a script.** `nodes` is what the workspace's panels
edit: primitives, lights and a camera, each with a transform, a colour and keyframes, in
thousandths like every other number in the document. `script` is three.js code that runs
after the nodes are built and may return a function called once per frame. The two are
the whole scene, and a scene is a pure function of the frame number, which is what makes
it bakeable. An agent gets `scene.set_script` and `scene.set_nodes`, each replacing its
half whole, rather than a tool per object: six tools for the feature.

**Baked to play.** Every backend below the document keeps seeing media. `scene::baked`
takes a project and the bakes there are and answers a project in which each scene clip
is a media clip of a baked movie (ProRes 4444, with alpha, at the sequence's size and
rate). The preview engine, the FFmpeg render, the review movie and the handoff all take
that project, so none of them learns what a scene is. A bake is named by a hash of the
scene, the format and the length, so an edit misses the cache and nothing has to
invalidate anything. The window bakes: a hidden scene frame draws each frame and the
shell pipes them to FFmpeg. There is no render engine; the look is three.js's own
lit, flat materials, the same in the workspace and in the bake.

**Sandboxed to run.** The scene runtime (three.js, the node builder, the script, the
editor gizmos) runs in an iframe served by a custom protocol with its own response
headers: `sandbox allow-scripts` and a content security policy with no network. It has
an opaque origin, no IPC and no access to the window around it. It is spoken to with
`postMessage` and typed messages (`src/scene3d/protocol.ts`). The same frame is the
workspace viewport and the baker.

## Consequences

- `ClipSource::media_id()` answers an `Option`. Code that reads the document handles a
  clip with no media; code below `scene::baked` skips one, which only happens when a
  bake is missing.
- A caller with no window (`studio-mcp` on a file) can edit scenes but cannot bake one.
  It renders with whatever bakes the app left in the cache, and says which layers it
  had to leave out.
- A script that never returns hangs the frame it runs in, and the frame shares the
  window's thread. Errors are caught and shown; an endless loop is not. Moving the
  script to a worker with an `OffscreenCanvas` is the fix when it matters.
- Nodes are a flat list. Parenting, imported models and materials beyond a colour are
  further `NodeKind`s and fields, each a schema version.
- The scene has no sound.
