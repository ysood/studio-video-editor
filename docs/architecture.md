# Architecture

Last verified: 2026-11-25

## Layers

```
┌────────────────────────────── React UI (src/) ──────────────────────────────┐
│  Workspace (Dockview)  Media bin  Viewer  Timeline  Properties  Assistant    │
│  store/: document, viewport, shell, status: four stores, one way between     │
│  geometry.ts / resolve.ts / framing.ts: pure, tested mirrors of core rules   │
└───────────────▲──────────────────────────────────────────────┬──────────────┘
                │ Snapshot / events                              │ EditCommand, file commands
┌───────────────┴──────────── Tauri shell (src-tauri/) ─────────▼──────────────┐
│  commands.rs: validate paths, call core, spawn ffprobe/ffmpeg, emit job events│
│  preview/: the engine seam (trait, composition, AVFoundation)                 │
│  state.rs: Document, Jobs, ToolPolicy, Toolchain: four states, managed apart  │
│  peaks.rs: audio peaks, decoded once per file and cached outside the project  │
│  luts.rs: the lookup tables this installation has, beside its own config     │
│  scenes.rs: 3D layer bakes (cache, pipe to FFmpeg, resolve)  scene_protocol  │
│  agent.rs: the catalogue over IPC   chat/: sign-in, the model, the turn loop  │
└───────────────▲──────────────────────────────────────────────┬──────────────┘
                │                                                │
┌───────────────┴─────────── studio-agent (crates/) ───────────▼──────────────┐
│  tool.rs    what a tool is  schema.rs   per-command JSON Schema              │
│  queries.rs reading         commands.rs the edits, as tools                  │
│  delta.rs   what an edit did, including what nobody asked for                │
└───────────────▲──────────────────────────────────────────────┬──────────────┘
                │                                                │
┌───────────────┴──────────── studio-core (crates/) ───────────▼──────────────┐
│  model.rs   schema          edit/       commands, by the area they change     │
│  validate.rs invariants     history.rs  undo/redo snapshots, dirty tracking  │
│  persist.rs versioned JSON  probe.rs    ffprobe JSON to MediaAsset           │
│  query.rs   reading         select.rs   naming things in text, not uuids     │
│  units.rs   the fixed point scalar  compositing.rs where a picture lands      │
│  export/    otio.rs  fcp7.rs  render/ (FFmpeg plan)  package.rs (conform)   │
└──────────────────────────────────────────────────────────────────────────────┘
```

`crates/studio-mcp` sits beside the shell on the same two crates: the catalogue as a
Model Context Protocol server over stdio, for a caller with no window (see
`docs/agent-api.md`).

Both of them can serve, and which one does is decided by the project file rather than
by a setting: whoever holds the claim on a project serves calls about it, and the claim
says where its holder listens. So a client works the file itself until the app opens
that project, and from then on its calls happen in the window, until the window closes
it again. `src-tauri/src/attach.rs` is the app's side,
[ADR-0010](adr/0010-the-window-serves-the-open-project.md) the reasoning.

## Rules that hold the design together

1. **One owner.** Only `studio-core` changes a `Project`. The UI sends an `EditCommand` and
   renders the returned `Snapshot`. A future agent will call the same commands, so every
   agent action is undoable and validated by construction.
2. **One time unit.** Integer frames at the sequence rate everywhere in the document
   (`docs/schema.md`). Floats exist only in FFmpeg arguments and OTIO rates.
3. **One schema definition.** TypeScript types are generated from Rust by `ts-rs` into
   `src/bindings/`; `npm run check:bindings` fails on drift.
4. **Apply to a copy, validate, swap.** `edit::apply` never mutates in place, so a rejected
   command leaves nothing half-done, and undo is a stack of whole snapshots.
5. **Previews mirror, core decides.** Drag previews (`src/timeline/geometry.ts`) and
   playback resolution (`src/playback/resolve.ts`) replicate core rules for instant
   feedback. If they disagree, the core result wins on drop.

## Data flow of one edit

1. Pointer up on a trimmed clip edge.
2. `TimelinePanel` sends `{ type: "TrimClip", clipId, edge, frame }` through `ipc.edit`.
3. `commands::edit` locks the session and calls `Editor::apply`.
4. `edit::apply` clones the project, clamps and applies the trim to the link group,
   normalizes links, runs `Project::validate`, and returns the new project.
5. The editor pushes the old project onto the undo stack and returns a fresh `Snapshot`.
6. The document store replaces its snapshot; the viewport follows it, pruning the
   selection and keeping the open sequence; panels re-render.

## Color workspace

The Color page uses the sequence viewer, a chronological strip of video and still clips,
and an inspector for the selected serial node. Rust stores and validates the chain per
clip. Drawing its connections only requires the ordered list. See
[ADR-0008](adr/0008-serial-color-nodes.md) for the edit and rendering contract.

## App actions and menus

New, open, save, import, export, undo, redo and reset layout are `MenuAction`s, a Rust
enum exported to TypeScript. Every way of starting one ends in `runAction` in
`src/actions.ts`: the native menu, the in-window File menu, buttons and shortcuts.

- **macOS:** `src-tauri/src/menu.rs` installs the system menu bar (Studio, File, Edit,
  View, Window). Choosing an item emits `menu://action` and the UI runs the action. Each
  command that changes the session calls `menu::refresh` after releasing the session
  lock, so the Edit menu names the step to undo ("Undo Move clip") and Export is enabled
  only when the timeline has clips. Cut, copy, paste and select all are native items so
  text fields behave normally; Cmd+Z in a focused text field is passed back to that field.
- **Elsewhere:** the top bar draws a File menu instead, since a native menu there is a
  second bar inside the window. `STUDIO_NATIVE_MENU=1` forces the native menu for testing.
- A shortcut can reach both the web view and the native menu, so a menu event arriving
  within 300 ms of the keyboard running the same action is ignored.

## The assistant

A panel where you talk to a model that can see the timeline and change it. It floats
rather than docking, so it does not push the viewer off centre, and is opened from the
top bar. `docs/agent-api.md` covers the catalogue it drives; this is the path.

**Rust owns the credentials and the network. The webview never sees a token.** It sends a
message and renders events. A bug in the panel cannot leak a credential it was never
given, and the panel is the part most likely to have bugs.

- **Signing in** (`chat/oauth.rs`, `chat/callback.rs`) is Sign in with ChatGPT: OAuth with
  PKCE, registering this installation during the first sign-in, so there is no API key
  and no client secret. Endpoints come from the provider's OpenID configuration and are
  then required to be on the issuer's own origin; redirects are never followed, since a
  redirect on a token request resends the body; the ID token is verified rather than read.
  The browser comes back to a loopback listener on `127.0.0.1`, not `localhost`, which the
  provider requires and which cannot be pointed elsewhere by a resolver.
- **Credentials** (`chat/credentials.rs`) live beside `recents.json` at `0600`. A file
  that will not parse is left alone rather than overwritten: it holds the only copy of a
  refresh token, so a bug in reading it must not be a way to destroy it.
- **A turn** (`chat/turn.rs`) is not one request. The model answers; its answer may be
  "call this tool"; the tool runs through the same `agent::run` as any other caller; the
  result goes back; it answers again. The conversation is therefore a list of items, not
  messages, and everything the model produced goes back next turn, reasoning items
  included.
- **Approval.** A tool whose `destructive` annotation is set stops the turn. The panel
  shows the arguments, not a summary of them, and the answer resumes it. The whole queue
  of outstanding calls waits, because the provider will not take another turn until every
  call it made has come back with something.
- **Names.** Tools are `area.verb`; the provider accepts no dots. The map is built from
  the catalogue and checked both ways, because the substitution cannot be reversed by
  hand: an underscore in the result could have come from either side of the dot.

What is open is sent as standing guidance, rebuilt every turn, so an answer is never
given against a project that has since been closed or edited by hand. Nothing is stored
on the provider's side (`store: false`) and nothing is written to disk here.

## Media, playback and render

- **Import:** `ffprobe` (found via `STUDIO_FFPROBE`, PATH, or Homebrew paths) runs per file
  in parallel batches of four; output is parsed by `probe::parse`. Imported paths are added
  to the asset protocol scope, which starts empty.
- **Playback (macOS):** `preview/` is the engine seam: `composition.rs` flattens the
  timeline into segments, and `avf.rs` drives `viewer.rs`, which builds an
  `AVMutableComposition` from them and plays it with `AVPlayer` into an `AVPlayerLayer`,
  in a native view positioned over the viewer's matte by the web UI (ADR-0003). The
  highest enabled video track wins, matching `render.rs`; audio keeps one lane per track.
  The asset protocol is not on this path: it stalls on high bitrate H.264 (tauri#7355).
  AVFoundation is also the clock: a periodic time observer reports the player's own time
  and the UI sets the playhead from it, so the timecode always matches the picture.
- **Playback (elsewhere, and browser preview):** one muted `<video>` per visual clip
  through the asset protocol, re-seeked only beyond 120 ms of drift, with the playhead
  advanced from wall time because there is no player to follow.
- **Audio peaks:** `peaks.rs` decodes one mono stream with FFmpeg and keeps the loudest
  sample in each of 200 buckets a second, which the timeline draws inside its audio
  clips. Derived data, not document data: it is cached in the app cache directory under
  a key made from the file's path and the fingerprint taken at import, so a file replaced
  on disk misses and is decoded again without anything having to invalidate it. The
  window reads them once per asset and holds them for as long as it is open.
- **Render:** `export::render::plan` builds an FFmpeg argument vector (black canvas plus
  silent bed, one seeked input per clip, fit, transform, offset, overlay in track order,
  delayed and mixed audio). The shell spawns it, streams `-progress` to `job://progress`,
  and deletes partial output on failure or cancel.
- **3D layers:** a scene clip is baked to a movie and every backend below the document
  plays the movie ([ADR-0011](adr/0011-3d-layers.md)).
  - *Bake:* the window draws each frame in a hidden scene frame and sends it to
    `scenes.rs` as the raw body of `scene_bake_frame`. The shell pipes the RGBA frames to an
    FFmpeg argument vector that writes ProRes 4444 with alpha, tagged Rec. 709, under a
    temporary name, and renames it to `<key>.mov` only when whole. The key is
    `scene::bake::BakeKey`, so an edit misses the cache. The folder is `scenes` under the
    app cache (`studio_agent::host::scene_cache_dir`, overridable with
    `STUDIO_SCENE_CACHE`), which `studio-mcp` reads too. A request is honoured only when
    `bake_requests` of the open project asks for exactly it, and one bake runs at a time.
  - *Resolve:* `scenes::resolved` calls `scene::bake::baked` with a lookup into that
    folder. The preview, the exact frame, the colour paths and the review movie are given
    that project, and a layer with no bake yet is absent from them until `scenes://baked`
    tells the window to sync again. The render, the interchange files and the package are
    given `scenes::exportable`, which refuses while a layer of that sequence is unbaked.
  - *Bake mode:* `studio-app --bake <project>` (`bake_mode.rs`) is the app as a worker
    for a caller with no window. The project is loaded before any window exists, with no
    path and no claim, so the app takes no claim, serves no socket, records no recents,
    installs no menu, allows no media and saves nothing; the window is one point under
    the menu bar (a hidden one is suspended by WebKit) and mounts only the bake queue,
    which ends the process with `bake_done`. A watchdog stops it at
    `studio_agent::host::bake_allowance`. `studio-mcp` finds the app by `STUDIO_APP`, then
    the bundle or executable beside itself, then `/Applications`, and runs it from
    `FileHost::bake_scenes` on a private copy of the project.
  - *Script reports:* the window tells the shell what a frame found when it ran a
    script (`scene_script_report`), under a key the shell gave it for the same document
    revision (`scene_script_keys`). Any host, the stdio server included, reads that file
    through `Host::script_report`, which is how `query.scene` can say a script failed.
    The resolved project is never written back: it has synthetic media the document must
    not hold, and the snapshot the window sees is built from the document.
  - *Frame:* scene scripts are untrusted and run in an iframe served by the `scene://`
    protocol (`scene_protocol.rs`), which serves `scene-frame.html` and `assets/` from the
    bundle and nothing else, with its own CSP (no network, `sandbox allow-scripts`,
    workers from blobs only) and
    `Access-Control-Allow-Origin: *`. The app's CSP gains only `frame-src scene:`. What
    keeps the frame away from IPC is not a capability: Tauri treats a page on a scheme
    the app registered as local, and this app declares no app manifest, so the ACL does
    not gate its commands for a local page. What does is the per-run invoke key, which
    Tauri puts only in main-frame init scripts, and the frame's opaque origin, which
    leaves it no way to read the key from the window. Declaring an app manifest would add
    the ACL as a second lock.
- **Compositing:** a clip is overlaid at its own size, so whatever it does not cover shows
  the layer below (ADR-0005). Each clip is fitted to the frame first and its `Transform`
  applied in that space, which keeps an identity transform rendering what it always did.

## Handoff to Resolve and Premiere

See ADR-0002. OTIO JSON is canonical; FCP7 XML is the Premiere path; a conform package
copies used media next to both files plus a provenance manifest.

## Adding a clip type (generated, 3D, motion)

[ADR-0011](adr/0011-3d-layers.md) is the worked example (3D layers); follow it.

1. Put what the clip plays in the project (`Project.scenes` beside `media`), and add a
   `ClipSource` variant that holds a reference to it. Bump `SCHEMA_VERSION`, add a
   migration in `persist.rs`, and extend `validate.rs`.
2. Give it a baked media representation and a seam: `scene/bake.rs` names each movie
   the project needs (`bake_requests`) and swaps them in (`baked`), so `export/render/`,
   `otio.rs`, `fcp7.rs` and `package.rs` keep treating every clip as media. Code that
   reads the document handles a clip with no media (`ClipSource::media_id()` is an
   `Option`).
3. Add commands to the enum in `edit/mod.rs`, their bodies in the area module they
   belong to, and their tests in `edit/tests.rs`; then a `Spec` and any other tools in
   the matching area of `studio-agent`, and bump `CATALOGUE_VERSION`.
4. In the shell, fill the cache (`scenes.rs`) and route every place a project goes below
   the document through `scenes::resolved` or `scenes::exportable`. Anything that runs
   untrusted code gets its own origin and headers, as `scene_protocol.rs` does.
5. Regenerate bindings (`npm run check:bindings`), then add UI.

## Known limits (milestone 1)

- WebKit stops running a page whose window is not on screen, so a layer does not bake
  while the app is minimised or hidden: it bakes when the window is seen again. This is
  also why the bake-only mode keeps a one point window on screen instead of none.
- A 3D layer plays as a baked movie everywhere but the 3D workspace, so the edit
  workspace shows a layer a moment after an edit to it, once its bake has landed, and
  an export waits for the same thing. A script runs in a worker inside the scene frame
  (ADR-0011), so one that never returns cannot hang the window: its loops are stopped
  after a time budget, and a call that still does not come back gets the worker
  replaced after six seconds, with the script held back and the reason reported like
  any other script error. The editor's orbit camera starts over when that happens.
  In the browser preview, and on platforms without the native viewer, a 3D layer is
  not drawn in the edit workspace's viewer.
- Clips carry a transform (position, scale, rotation, anchor, opacity) and the stack
  composites, in the renderer and both previews. On macOS the picture comes
  from AVFoundation and plays 60 Mbps H.264 smoothly; the element path used everywhere
  else still cannot stream that bitrate through the asset protocol.
- Transforms travel in the handoff, but have not been round-tripped through Premiere or
  Resolve on a real machine. FCP7 XML writes `Basic Motion` and `Opacity`; OTIO carries
  the transform in `metadata.studio` because it has no schema for one. The unit
  conventions are taken from a Premiere export, not from a spec (ADR-0005), so the first
  real import is worth checking by eye. One transform per clip travels, not keyframes.
- `Basic Motion` holds one Scale, so a clip scaled differently across and down reaches
  Premiere as its width scale and the other is lost. Nothing in the format holds it.
- A clip can be dragged and scaled in the viewer, but not turned: rotation and the anchor
  stay in the Transform panel. During a drag only the outline moves and the picture
  follows on release, because showing it live would mean rebuilding the video composition
  per pointer move (ADR-0006).
- The handle box is the picture's fitted rectangle, worked out from the media's stored
  dimensions. Footage a camera recorded sideways reports the size it is stored at, so the
  box can sit wrong on that clip even though the picture is drawn correctly; the renderer
  and both previews get the real size from the decoder, and this does not.
- The playhead follows the player at 30 Hz, so on sequences faster than 30 fps the
  reported frame skips one between updates. Raise `OBSERVE_HZ` if that shows.
- Still images are skipped by the macOS preview; only clips with a decodable video or
  audio track reach the composition.
- No ripple edits, markers or keyframes: speed,
  fades, level and effects each hold one value for the whole clip.
- Picture effects are defined by the render. The browser preview approximates colour and
  blur and the native preview plays without them, then shows a paused frame exactly by
  rendering it (ADR-0007); `export.still` shows a frame exactly.
- A clip turned up past its recorded level is certain only in the render: AVFoundation
  documents volume up to one, and a browser element cannot exceed its file.
- A flip is not a negative scale: scale stays positive because FFmpeg's `scale` filter
  needs positive dimensions. A flip will be its own effect.
- FCP7 XML writes `in` and `out` at the sequence rate; mixed-rate footage may need conform.
- FFmpeg must be installed; bundling it as a Tauri sidecar is planned.
- Quitting (Cmd+Q) or closing the window does not yet ask about unsaved changes.
- The native menu is verified on macOS; `STUDIO_NATIVE_MENU=1` forces it elsewhere for testing.
- Files dragged in from Finder are not accepted yet (use Import); HTML drag and drop is
  used for bin to timeline.
