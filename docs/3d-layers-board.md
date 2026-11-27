# 3D layers: task board

The design is [ADR-0011](adr/0011-3d-layers.md). Built one layer at a time, each a
commit that is green on its own. A layer is not started until the one under it is
reviewed and its checks pass.

Status: `todo`, `doing`, `review`, `done`.

## L1 Core: the scene in the document

| Task | Status |
| --- | --- |
| `scene.rs`: `Scene`, `SceneNode`, `NodeKind`, `Transform3`, `NodeKeyframe`, `SceneId`, `NodeId` | done |
| `Project.scenes`, `ClipSource::Scene`, `media_id()` answers an `Option` everywhere | done |
| Validation: unique ids, limits, a scene clip names a scene and sits on a video track | done |
| Schema 27, migration, `docs/schema.md`, bindings | done |

## L2 Core: commands and the bake seam

| Task | Status |
| --- | --- |
| `AddScene`, `RemoveScene`, `RenameScene`, `SetSceneNodes`, `SetSceneScript`, `InsertScene` | done |
| `scene::bake`: `bake_requests`, `BakeKey`, `baked(project, bakes)` | done |
| Tests for each command and for the seam | done |

## L3 Agent: the tools

| Task | Status |
| --- | --- |
| `areas/scene.rs`: seven command tools, `Names::Scene` | done |
| Scenes in `query.overview`, a scene clip in `query.timeline`, `query.scene` | done |
| Catalogue version and snapshot, `docs/agent-api.md` | done |

## L4 Shell: baking and resolving

| Task | Status |
| --- | --- |
| `scenes.rs`: bake cache, begin, frame, finish, cancel | done |
| Preview, render, review and handoff read `scene::baked` | done |
| The `scene://` protocol that serves the sandboxed frame | done |
| `studio-mcp` reads the same cache | done |

## L5 UI: the scene runtime

| Task | Status |
| --- | --- |
| `three` dependency, a second Vite entry for the frame | done |
| `protocol.ts`, `SceneGraph`, `ScriptHost`, keyframe evaluation | done |
| `SceneView`: the host side of the frame | done |

## L6 UI: the layer in the edit workspace

| Task | Status |
| --- | --- |
| Bin: new 3D layer, scene tiles, drag to the timeline | done |
| Timeline: drawing a scene clip, double click opens the 3D workspace | done |
| Baker: bake what the document needs, show progress | done |

## L7 UI: the 3D workspace

| Task | Status |
| --- | --- |
| The fourth page, its layout, opened on a clip | done |
| Viewport: orbit, select, move, turn and scale gizmos | done |
| Outliner, add menu, properties | done |
| Time strip bound to the clip, node keyframes | done |
| Script editor with errors | done |
| Report a script's error back to the agent that set it | done: the frame's `status` is filed as `<key>.script.json` beside the bakes and `query.scene` reads it as `scriptState` |

## L8 Proof

| Task | Status |
| --- | --- |
| Every check in `AGENTS.md` | done |
| The real app: make a layer, build a scene, play it, render it | done |
| The sandbox: no IPC, no network from inside the frame | done |
| `docs/architecture.md`, `docs/design-system.md`, `docs/ffmpeg-matrix.md` | done |

What the real app showed (debug bundle, 2026-11-25, a project built over `studio-mcp`):
a layer bakes when the project opens and composites over the track under it with its
alpha, in the native viewer and in an H.264 render; an edit made through the stdio
server while the window is open bakes again and the viewer follows; a gizmo move, a
key and an auto key write to the one scene and undo; a script's error is shown under
the editor. A probe script found no Tauri globals, no parent window, no storage and no
network inside the frame. WebKit's message handler is there, and useless: the shell
drops a message without the invoke key, which only the main frame is given.

The path a person takes was then walked by hand in the same build: the bin's plus makes
"3D layer 1" and leaves its name ready to type over, a double click on the tile places
it at the playhead, the clip moves to another track and along it, its tail trims
shorter and longer, a double click opens the workspace on it, the Add menu adds a
sphere and Delete removes a node. A drag from the bin could not be started by the
tools that drive the app in the background (they cannot start one for footage either),
so the drop was driven with drag events in the browser preview instead: dropped on V2
or on V1 it sends `InsertScene` for that track at the frame under the pointer. That walk
found that a tile placed by double click landed on the first track and overwrote the
footage there; a layer now goes on a track above what is playing, or a new one. It
also found the bin's plus sitting on top of the last pill: the seventh pill filled the
bar the button was parked at the edge of, at any width the bin is likely to be. The
button, and the one that makes a timeline, are now at the end of the bin's bottom bar.
Both fixes were seen in a fresh build: the plus makes a layer, and a double click puts
it on V2 over the footage on V1. With the real mouse, the last two were then done in that
build: a tile dragged from the bin shows its ghost on the track under the pointer and
drops there as a clip, which starts to bake, and a right click on a node in the
outliner opens Rename, Duplicate and Delete, where Duplicate made "Cube 2".

Three defects were found there and fixed before the workspace was committed: a gizmo
drag saved the script's motion with the node's own, the playhead moved after the
workspace opened, and the 3D page was empty when opened from the top bar.

## Later

| Task | Why it waits |
| --- | --- |
| Run the script in a worker with an `OffscreenCanvas` | done: the whole runtime is in a worker the frame's page supervises (`frame/Supervisor.ts`), and one that stops answering is replaced with the script held back |
| Draw a 3D layer live in the edit workspace of the browser preview | The baked movie covers the native app |
| Bake without a window, for `studio-mcp` | done: `studio-app --bake <project>` is a bake-only worker (no claim, no socket, no recents, a one point window under the menu bar) and an export from the stdio server starts it when a layer has no bake |
| Parenting, imported models, materials beyond a colour | Each is a `NodeKind` or a field, and a schema version |

The headless path was run against the debug bundle (2026-11-25): `studio-mcp` over stdio,
an empty scene cache, and `export.render` of a sequence with a cube layer over a test
movie baked the layer, rendered, and left a grey cube over the pattern at the middle of
the movie, with `scriptState` `ok`; a throwing script was baked again and answered
`error` with its message. A window that is hidden or beyond the screen stopped baking
after about two seconds (WebKit suspends the page), which is why the worker's window is
on the screen and one point square. `while (true) {}` was stopped by the loop guard and
the bake still finished with the error recorded, and no process was left behind.

The worker was run in the debug bundle (2026-11-25). Headless, a script whose setup is one
call that never returns (`Array.prototype.forEach.call({ length: 2 ** 53 - 1 }, () => {})`,
no loop for the guard) baked the nodes alone in about eight seconds and answered
`scriptState` `error` with "did not return"; the same call at frame 20 failed the bake
with that reason and recorded it; `while (true)` was still stopped by the guard with
its own message; a clean script baked and rendered. In the window, the viewport drew
through the worker, a drag orbited, a click selected the cube, the move gizmo wrote a
new height to the document, and the camera view fitted. With the workspace open, the
never-returning script was set over `studio-mcp`: the app stayed usable, the error
appeared under the editor, and the new viewport kept the view, the tool and the
selection and took a drag.
