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
| `areas/scene.rs`: six command tools, `Names::Scene` | done |
| Scenes in `query.overview`, a scene clip in `query.timeline`, `query.scene` | done |
| Catalogue version and snapshot, `docs/agent-api.md` | done |

## L4 Shell: baking and resolving

| Task | Status |
| --- | --- |
| `scenes.rs`: bake cache, begin, frame, finish, cancel | todo |
| Preview, render, review and handoff read `scene::baked` | todo |
| The `scene://` protocol that serves the sandboxed frame | todo |
| `studio-mcp` reads the same cache | todo |

## L5 UI: the scene runtime

| Task | Status |
| --- | --- |
| `three` dependency, a second Vite entry for the frame | todo |
| `protocol.ts`, `SceneGraph`, `ScriptHost`, keyframe evaluation | todo |
| `SceneView`: the host side of the frame | todo |

## L6 UI: the layer in the edit workspace

| Task | Status |
| --- | --- |
| Bin: new 3D layer, scene tiles, drag to the timeline | todo |
| Timeline: drawing a scene clip, double click opens the 3D workspace | todo |
| Baker: bake what the document needs, show progress | todo |

## L7 UI: the 3D workspace

| Task | Status |
| --- | --- |
| The fourth page, its layout, opened on a clip | todo |
| Viewport: orbit, select, move, turn and scale gizmos | todo |
| Outliner, add menu, properties | todo |
| Time strip bound to the clip, node keyframes | todo |
| Script editor with errors | todo |

## L8 Proof

| Task | Status |
| --- | --- |
| Every check in `AGENTS.md` | todo |
| The real app: make a layer, build a scene, play it, render it | todo |
| The sandbox: no IPC, no network from inside the frame | todo |
| `docs/architecture.md`, `docs/design-system.md`, `docs/ffmpeg-matrix.md` | todo |
