# Modularity pass

A working record of one engineering pass over Studio's module boundaries, done after the
agent layer and the effects work landed. It exists so the pass can be picked up where it
was left: each row is one commit's worth of change, in the order the repository's own
rule asks for (core schema, then operations, then IPC, then UI).

Each row names the coupling, the seam that removes it, and what proves it gone. A row is
ticked only when its commit is in and the full check suite is green.

| # | Coupling | Seam | Proof | Done |
|---|----------|------|-------|------|
| 1 | `model` to `color` to `effect` back to `model`: a three module cycle in core, knotted by `Milli` living in `model.rs` while both of the others need it | A leaf `units` module owning the fixed point scalars, so the three become a chain | No `crate::` edge from `effect` or `color` back to `model` | [x] |
| 2 | One compositing convention written four times: `centre_offset` in `render.rs`, `placement` in `viewer.rs`, `placePoint` in `framing.ts`, and the interchange adapters. Each says in a comment that it mirrors the others; nothing holds them to it | A `compositing` module in core that resolves a clip's placement once, and a golden vector fixture both languages read | One JSON fixture, read by the Rust tests and by vitest; a changed convention fails both | [x] |
| 3 | `export/render.rs` carries six concerns in one file, and a new effect means editing a 235 line `video_chain` | `render/` split by concern, and one filter builder per effect kind so a kind lands in one place | A new `EffectKind` compiles only after its builder exists | [x] |
| 4 | `edit.rs` holds 35 command bodies in one module, the way `studio-agent` once held every tool | Bodies move to `edit/` by area, the way `studio-agent/src/areas/` already reads. The enum stays whole: the derived tool catalogue needs it in one place | `apply_in_place` dispatches and does nothing else | [x] |
| 5 | ADR-0003 says the viewer sits behind a trait. It does not: eleven `cfg(target_os)` pairs in `commands.rs` branch on the platform, and `segments`, which is pure, is inside the macOS only module | A `Preview` trait with an AVFoundation implementation and a null one, chosen once at startup | No `cfg(target_os)` in `commands.rs`, and ADR-0003 true as written | [x] |
| 6 | `AppState` is four unrelated concerns behind four mutexes, and every command that takes it can reach all of them | Four managed states, so a command's reach is in its signature | No command asks for more state than it touches | [x] |
| 7 | `useEditor` holds the document, the viewport and the window chrome together, so adding a dialog edits the document store | Three stores, as `chat-store.ts` already does it | No dialog flag in the document store | [x] |
| 8 | `src/ui/` is both the primitive layer and the colour widgets: seven of its files import `bindings/` or `color/` | Primitives stay domain free; the widgets move out to their own layer, with a check that holds the line | `check:design` fails on a domain import under `src/ui/` | [x] |
| 9 | A panel is declared in three places: the dock's component map, the default arrangement, and the list a saved arrangement is checked against | One registry the dock, the defaults and the staleness check all read | A panel in the registry with no component does not compile; the staleness list is derived from the layouts | [x] |
| 10 | Chat is one provider by construction, with its endpoints as constants and its turn shape in `turn.rs`, and no ADR saying that was the decision | Either a `Provider` trait, or an ADR recording one provider as deliberate | The decision is written down either way | [ ] |

## Notes found on the way

Row 3 set out to give each effect a filter builder. It found the ordering problem under
it: the chain named the effects in three matches, and which match an arm sat in was the
only record of when that effect ran. So the slots became a type, `render::effects::Stage`,
and each effect declares one. The slots turned out to be a coarser reading of the order
`EffectKind` already documents, which the document itself enforces, so a test now holds
the two orders together: a new effect inserted in the enum out of step with its slot
fails rather than rendering in the wrong place.

Row 2 named the interchange files as a fourth voice in the compositing convention. They
are not: `otio.rs` writes the transform as it stands, and `fcp7.rs` projects it onto
Basic Motion, which has one scale where Studio has two. That projection is the format's
limit rather than a second opinion, and it is already documented where it happens. So
the convention had three implementations, and now has one owner with two consumers in
Rust and one agreement in TypeScript.

## Order

Bottom up, because each row is easier once the one above it is in: the cycle before the
module that would inherit it, core before the shell, the shell before the window.
