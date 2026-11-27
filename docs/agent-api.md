# The agent API

Last verified: 2026-11-20

Studio is meant to be driven by an agent as well as by hand. This is how: a catalogue of
tools, a way of naming parts of the document in text, and a refusal shape that says what
to do instead. `crates/studio-agent` defines all three, and knows nothing about who is
calling or how they arrived.

The catalogue is an interface other programs are written against, so it has a version
(`CATALOGUE_VERSION`) and a snapshot test: it cannot change shape by accident. See
"Guardrails" below.

Read a clip's ordered `colorNodes` from its full summary and send the edited list to
`clip.set_color_nodes`. Supplying `expected` with the chain that was read rejects
concurrent changes to that clip's grade. The command makes one undo step.

A picture clip is laid in already converted: `clip.insert` gives it a `conversion` from
what the file was shot in to where it is graded and one out to Rec.709-A, so grading is
editing that chain rather than building one. Correctors and LUTs go between the two.
Nothing is converted that a node does not convert. The clip summary says `graded` only
once something other than those two transforms is on it, and `clip.reset_color` puts
them back. The sequence gets its timeline color space from the first node that needs one,
so `sequence.set_color` is for changing it, not for starting. The media summary says what
the file was shot in (`color.camera`, and `color.inputOverride` when the editor was told
otherwise); `media.set_input_profile` corrects it and moves the transforms on every clip
of that file nobody has graded yet. `export.still` and `export.render` draw the same
nodes.

## One way in

```rust
studio_agent::call(session, host, policy, name, arguments) -> Result<Reply, ToolError>
```

Every carrier goes through this one function: the pane in the window, the assistant's
function calls, and a protocol server. In order it checks that the tool exists, that it
is switched on under the policy, that the arguments name only what the tool's schema
names, and, for a tool that writes, that the document is still at the revision the
caller says it read. Only then does anything run. Because there is one path, no carrier
can skip a check another makes.

`Reply.result` is always a JSON object and always carries `revision`.

## Filed by kind

`src/areas/` has one module per `Area`: `query`, `timeline`, `clip`, `track`,
`sequence`, `media`, `scene`, `project`, `edit`, `history`, `export`. A tool lives with the
others of its kind, its name begins with its area, and a whole area can be read or
switched off in one place. Adding a tool means adding it to its area's module and
nowhere else; the contract tests hold the filing and the naming to be the same thing.

## What a tool is

Every tool is one thing a caller can do, described well enough to decide whether to.

```rust
Tool {
    name: "timeline.move_clip",      // area.verb, so a list reads grouped
    area: Area::Timeline,
    title: "Move a clip",            // for a person reading a list
    description: ...,                // from the command's own doc comment
    input_schema: ...,               // JSON Schema, generated from the Rust type
    annotations: Annotations { read_only, destructive, idempotent, open_world },
    surfaces: [Surface::InApp, ...],
    in_default_surface: true,
}
```

The description is not written twice. `EditCommand`'s variants carry doc comments, the
`schema` feature of `studio-core` turns the enum into JSON Schema, and the per-variant
branch is pulled out with its description intact. A command whose behaviour changes and
whose comment is updated has told every caller.

**Annotations are the Model Context Protocol's hints, and its defaults are pessimistic:
unsaid, a tool is taken to be destructive and to reach an open world.** Every tool here
says. `destructive` reads as "content can be lost", not "changes something": a command
that sets a field you could read back first is not destructive, or every setter would be
and the hint would stop carrying information. The chat panel's approval prompt hangs off
exactly this bit.

**Surfaces** say where a tool may be offered. A pane inside the app is driving the
document its own window is showing, with somebody watching, so it may undo. A caller in
another process is not: an undo there rewinds whatever that person was doing, and nothing
in the protocol says whose edit is being undone.

**`in_default_surface`** is the curation: the short list `Policy::new` offers, since a
long list is the usual way a caller gets worse rather than better, with every entry
costing it attention on every turn. `Policy { surface, also, except }` widens or narrows
it by tool or by area, and `Policy::everything` switches on everything a surface can
offer. The window and the stdio server both start from `everything`, because there is no
settings page in front of an outside caller and a tool it cannot see is a capability it
has to be told about in prose instead; a stored choice in `agent-tools.json` is read
against that, so a tool somebody switched off stays off, and `--disable` takes one off
for the stdio server. **A tool that is not switched on is not offered and cannot be called**, by name or
from inside a batch. The switches govern the assistant and outside callers. The window's
own panes reach the same tools through `pane_call_tool` with every tool allowed, since
somebody choosing a thing from a dialog has chosen it. `Policy::set(name, enabled)` switches one tool or one whole area;
the shell persists the choice in `agent-tools.json` beside the other app config and
exposes it as `agent_tool_settings` / `agent_set_tool_enabled`.

## Naming things without ids

Every id in the document is a uuid, which is right for the document and wrong for anyone
writing a command from a description. `studio-core`'s `select` turns the thought into
ids:

| What | Forms |
|---|---|
| Sequence | its id, or its name |
| Track | its id, `V1` / `a2`, or `video:1` (one based) |
| Time | a frame number, `00:00:12:00`, `start`, `end` |
| Clip | its id, `V1@00:00:12:00` (the clip covering that frame), `V1#3` (third along) |

**What is read can be said straight back.** Every clip in an answer carries `address`
(`V1#3`) and every track carries `address` (`V1`, or `video:2` when two tracks share a
name), produced by `select::clip_address` / `track_address`. A test asserts the round
trip: whatever a caller is told to call a thing, saying that back names the same thing.
An address is true at the revision it was read at, which is why every answer carries
one.

The limits are the point. Every form resolves to exactly one thing or it is an error.
**Ambiguity is never guessed**: two tracks can end up sharing a name, so asking for that
name is refused rather than answered with whichever came first. Nothing is relative,
because "the next clip" needs an origin a selector does not have. And the playhead is not
addressable: where somebody is looking is window state, not part of the document
(ADR-0004), and it means nothing to a caller in another process. A caller that has a
playhead passes the frame.

`end` is why appending needs no command of its own: it is `InsertMedia` starting there.

## Being refused

A refusal is not an exception. It is the other half of the API, and it is written for
whoever reads it.

```rust
ToolError { code, message, remedy, retryable, revision, details }
```

| Code | Means |
|---|---|
| `unknownTool` | No tool by that name. |
| `notAvailable` | The tool exists but is not offered here. |
| `badArguments` | The arguments did not fit the schema. |
| `badSelector` | What was named could not be found, or named more than one thing. |
| `staleRevision` | The document has moved since the caller last looked. |
| `notFound` | What was named is not in the document. |
| `trackLocked`, `wrongTrackKind`, `mediaInUse`, `invalidArgument` | The document's own rules. |
| `invalid` | The edit would have left the document invalid. |
| `host` | Something outside the document refused: a file, a tool, a running job. |
| `busy` | Something else is using the one thing this needs. |
| `tooLarge` | The answer would have been more than a caller can usefully read. |

`retryable` is false for everything the document refuses, because applying a command is
deterministic: the same command against the same document is refused again. `busy` is the
only code worth retrying. A caller that cannot tell these apart spends its turns retrying
a decision that will not change.

`revision` is on every refusal, so a caller holding a stale id knows the difference
between "that never existed" and "the document moved, look again".

## Revisions

`Editor::revision()` is a number that changes whenever the document does, and does not
when a command changes nothing. Every answer carries it. Every tool that writes takes an
optional `expectedRevision` argument (added to the schema of all of them in one place,
and to none of the tools that only read): left out, the edit applies to whatever the
document is now, which is right for a caller that has just read it and wrong for one
acting on something it read a while ago. Given, and different, the call is refused with
`staleRevision` and nothing happens.

## Reading, sized for a reader

- **Detail.** One word, the same word everywhere: `detail`, which is `concise` unless a
  caller asks for `full`. `query.timeline`, `query.at` and `query.clips` describe a clip
  in a handful of fields (`address`, `name`, frames and timecodes, `mediaName`); ids,
  link groups and source offsets are the full form. Every editing tool takes it too, and
  answers concisely by default: see below.
- **Limits.** A list stops at 100 clips unless `limit` says otherwise, 500 at most, and
  says how to get the rest: `query.timeline` cuts by time, so every track is told up to
  the same frame, and returns `truncated.continueFrom`.
- **A ceiling.** No answer exceeds `MAX_RESULT_BYTES` (72 KB, at most about 25k tokens at three bytes a token, which is what JSON full of ids costs). Past it
  the call is refused with `tooLarge` and a remedy.
- **Objects only.** No answer is a bare array, because an object can say it was cut short.

A listing that stops at its limit (`query.media`, `query.clips`) says how many there are
and carries `nextOffset`; calling again with that as `offset` reads on from the last
one, so a long bin can be walked a page at a time. `query.timeline` does the same by
time, with `continueFrom`.

Over the protocol every tool also states an `outputSchema`: an object with `revision`.
It is deliberately the least that is true of every answer, the refusals included, so a
client that checks an answer against it never rejects a good one. What else an answer
holds is in the tool's description.

## What an edit says back

Concise, unless asked otherwise:

```json
{ "revision": 25, "did": "Move clip", "changed": ["V2#1 shot.mov 400..448 moved"] }
```

A line per thing that changed, each naming the clip the way the next call would name
it. That is 76 bytes where the full account of the same edit is 495, and the difference
is ids a caller addressing clips as `V2#1` never reads. `detail: "full"` gives the
`delta` in full, with `clipsCreated`, `clipsRemoved`, `clipsChanged` and their change
words, the ids, and the counts; it is what to ask for when an edit has to be chained
against something the timeline cannot name.

Either way the answer carries `notes` where what the document now holds is not quite
what was asked: a value brought inside its range, fades shortened to fit, an effect
whose settings change nothing and so was not kept, a slowed clip with no room to grow.
A slider can see where it landed; a caller that sent a number cannot. And `concise`
still names a new sequence or asset by id, because nothing else does.

Each list in a full delta names at most 40 clips and counts the rest under `more`. Once
an edit has been made, the answer is never a refusal: if the account of it is still too
large, the answer says the edit was done and where to read the result, because a caller
told "that failed" after it succeeded would do it again.

## What the catalogue costs

Everything a tool says is paid for in the caller's context, and the largest single cost
is the list itself: a client reads all of it before it calls anything. Measured on a
24-clip timeline, with the default tools switched on:

| | bytes | about |
|---|---:|---|
| `tools/list`, the 22 default tools | 54,399 | 13k tokens, paid once per conversation |
| `tools/list`, all 64 | 139,928 | 35k tokens |
| `query.timeline` | 5,921 | the usual read before an edit |
| an edit, concise | 76 | the usual answer |
| an edit, full | 495 | with ids and counts |

The whole-list budget went from 127 KiB to 136 KiB for the 3D layer tools; `scene.set_nodes` alone
is 5.4 KB, nearly all of it the schema of a node. It went to 137 KiB for `scene.set_background`
(1.4 KB, most of it the schema of a colour). `tests/contract.rs` holds the first two to a budget and fails when they grow, because
they grow a sentence at a time and nobody notices. Raising a budget is a decision: the
cheaper answers are to say a thing once in the server's instructions rather than in
every tool's schema, or to leave a tool out of the default set.

Over the protocol, the specification asks a server that returns `structuredContent` to
also put the same JSON in a text block for clients that read only text. That is a second
copy of every answer, and the escaped one: `query.timeline` goes from 5,921 bytes to
13,006 over the wire. `studio-mcp --structured-only` sends the structure alone, for a
client known to read it, and brings the same answer back to 5,972.

## 3D layers

A 3D layer is a scene in the bin (ADR-0011), and an agent builds one with seven command
tools and one read, none of them default: `scene.add`, `scene.remove`, `scene.rename`,
`scene.set_nodes`, `scene.set_script`, `scene.set_background`, `timeline.insert_scene`
and `query.scene`. A layer is transparent over what is under its clip unless
`scene.set_background` gives it a colour; `color: null` takes it away again. A
scene is named by the name it has in the bin, as a sequence is. `query.overview` lists
the scenes with their node and clip counts, a scene clip in `query.timeline` carries a
`scene` field where a file clip has `mediaName`, and `query.scene` answers one scene's
nodes and script whole, which is what to read before replacing either. Concise leaves
the ids out; a node sent to `scene.set_nodes` without one is given one, and `full` keeps
them for a caller that wants a node to stay the same node. Positions and scales are in
thousandths of a unit, rotations in thousandths of a degree.

`query.scene` also says whether the script runs: `scriptState` is `ok`, `error` or
`notRun`, and `scriptError` carries the message, with its line, only for `error`. Only a
window can run a script, so `scene.set_script` answers with `next` pointing at the read,
and the answer is whatever a window has found for exactly this script (a script is named
by a hash of its nodes and code, `ScriptKey`, so an edit starts again). `notRun` means no
window has run it yet: the layer is on no timeline and its workspace has not been opened,
or no window is open. An empty script is `ok` without a lookup. The window writes
`<key>.script.json` beside the bakes and any host reads it from there (`Host::script_report`),
so `studio-mcp` sees what the app learned.

The script is the body of a function called once with `ctx`: `ctx.THREE` is three.js,
`ctx.scene` the `THREE.Scene`, `ctx.nodes` the nodes by name as `Object3D`s, `ctx.camera`
the camera and `ctx.fps` the frame rate. It may add anything to the scene and may return
`(frame) => void`, called before each frame is drawn with the scene's frame number. The
scene must depend only on `frame` because it is baked to a movie, and it runs in a
sandbox with no network, inside a worker: there is no `window` or `document` (a canvas
for a texture is an `OffscreenCanvas`). A loop that runs too long is stopped, and so is
a call that never returns; either way `scriptState` is `error` and says which.

Exports never see a scene. `export.render`, `export.still`, `export.interchange`,
`export.package` and `export.copy` run the project through `scene::bake::baked`, which
swaps each scene clip for the baked movie `Host::baked_scene` finds for it, and plan from
that. A sequence that plays a layer with no bake is refused, naming how many, and a layer
in another sequence does not hold it up. The default `Host::baked_scene` finds nothing, so
a host with no cache refuses every export of a layer until it has one. Before refusing,
an export asks its host once to bake what is missing (`Host::bake_scenes`): the stdio
server runs the app as a bake-only worker (`studio-app --bake`, found through
`STUDIO_APP`, then beside the server, then `/Applications`), so a headless caller no
longer waits for a person to open the project. The app's own window bakes by itself and
keeps the default, which does nothing.

## Several edits as one

`edit.batch { steps: [{ tool, arguments }] }` applies a run of editing tools to a copy,
each step against the document as the steps before it left it, and commits the copy only
if every step worked (`Editor::commit`). A refused step leaves the document untouched and
says which step and why. The run is one entry to undo. Only command tools can be batched,
and a batch cannot reach a tool that is switched off.

## Export and history

`export.render`, `export.copy`, `export.still`, `export.interchange`, `export.package`,
`export.status` and `export.cancel` are the delivery half; `media.make_proxy`,
`media.contact_sheet` and `media.copy_range` write a file about one clip and go through
the same checks. The split is always the same: the catalogue builds
a plan (FFmpeg arguments, files to copy, the text of an interchange file) and a `Host`
does the writing. A destination from a caller is checked harder than one from the window:
absolute, no `..`, inside a folder the host allows (`Host::writable`: the person's home,
`/Volumes` and the temporary folder in the app, the folders given with `--export-dir` for the
MCP server), the extension the format produces, and no existing file unless `overwrite`
is set. One thing `overwrite` never covers: a path that is one of the project's own
media files is refused outright, because everything else an export writes can be made
again and footage cannot. The comparison is of the path as written, without regard to
case, and of the name the file is written under on the way. It does not follow
symlinks or know that `/tmp` is `/private/tmp`, so it catches a path copied from
`query.media`, which is the mistake a model makes, and not a determined one. `export.copy` also writes a list and a few encoded parts
beside its output and removes them afterwards; it refuses to start if any of those
names is already taken. A render is refused before it starts when a lookup table or a
subtitle file it needs is not there.

A render is written beside its destination as `name.partial.ext` and moved into place
only when it is whole, so one that fails or is cancelled leaves nothing behind and never
destroys a file that was already there. A still, a contact sheet and a copied range are
written the same way: beside the destination, then moved into place by `Host::settle`,
which takes the part away instead when the job failed. `export.copy` clears its own
working files the same way when a part will not encode or the job will not start; once
the job has started they are the job's to remove. `media.make_proxy` names the proxy in the document when the render
starts, not when it ends; the viewer ignores a proxy whose file is missing. In the app the window takes
the name back out when that render fails or is cancelled (`src/documentEvents.ts`); a
caller of the MCP server that cancels a proxy clears it with `media.set_proxy`. A package cannot be
cancelled once started.

In the app, a tool that only reads the media or only writes a file for somebody else
(the export area, `media.contact_sheet` and `media.copy_range`) runs against `Editor::detached()`, a copy of the document at its revision, with the
session released: measuring a long clip does not hold the window's lock.

`history.undo` and `history.redo` are offered in the app only.

## What an edit did

`EditReport` says what a command created, which is what the interface needs to select the
new thing. It is not what a caller driving the document needs, because several commands
change clips they were never given: placing a clip clears the room it needs, moving one
does the same where it lands, removing a track takes its clips, and a link whose other
half has gone is dissolved.

So `delta(before, after)` compares the two documents rather than asking the command what
it meant to do. It reports clips created, removed and changed, with `Change::Moved`,
`Trimmed`, `Reslipped`, `Retracked`, `Renamed`, `Toggled`, `Transformed`, `Unlinked`,
`Linked`. `touched_beyond(named)` answers the question a caller actually has: did this
reach past what I asked about?

## The two callers

**The window**, through `agent_list_tools` and `agent_call_tool` in
`src-tauri/src/agent.rs`. An edit made this way goes through the same session, the same
validation and the same undo stack as one made by clicking, because it is the same
command. The only thing the IPC layer adds is a name to call it by and a `Host` for the
few tools that reach outside the document.

**The assistant**, through `src-tauri/src/chat/`, which calls the same `agent::run`.
See the "The assistant" section of `architecture.md`. What it does is shown as it does
it: each tool call is a row put up as it starts (`chat://tool` with `running`) and
finished in place, and the summary of the model's reasoning that the provider streams
(`reasoning.summary: "auto"`, `response.reasoning_summary_text.delta`) is shown as one
changing line while it works and kept folded in the transcript once it acts.

## The Model Context Protocol

`studio_agent::mcp` renders the catalogue in the protocol's shapes: `descriptor(tool)` for
`tools/list` (name, title, description, `inputSchema`, all four hints said rather than
left to their pessimistic defaults), `result(...)` for `tools/call` (`structuredContent`
with the same JSON as text beside it, `isError` for a refusal), and `handle(...)`, which
answers one JSON-RPC message. Nothing in it opens a socket: a server is whatever reads
lines and passes them to `handle`, which is why there are two of them.

`answer(runner, ...)` is `handle` with the running of a call left to the server, as a
`Runner`: which tools are in play, and how to run one. The stdio server owns an editor
and saves the file; the app runs the very call its pane runs. `studio_agent::serve`
holds what both need around that: reading one message per line, answering `ping` and
noting a cancellation while a long call is still going, and writing answers one at a
time.

`crates/studio-mcp` is the first server, over stdio, with no window:

```sh
studio-mcp --project /abs/path/cut.studio [--new "Name"] [--enable NAME]... [--disable NAME]...
```

It opens (or with `--new` makes) one project file, answers one JSON-RPC message per line,
and saves the file after every call that changed it. Its policy starts from the external
surface, so undo is never offered, and `--enable` / `--disable` take a tool or a whole
area exactly as the app's settings do. FFmpeg and ffprobe are found by `STUDIO_FFMPEG` /
`STUDIO_FFPROBE` or on the path. To use it from Claude Code:

```sh
claude mcp add studio -- /abs/path/to/studio-mcp --project /abs/path/cut.studio
```

Left without `--project`, the server holds no file at all and is a way through to the
app: every call goes to whichever project the app has open, live, and follows the person
when they open another. The client is told of that change once, by a refusal that names
the new project, before anything is done to it. With no app running, or no project open
in it, the handshake and the tool list are still answered, and a call is refused with
what to do. This is how the repository's own `.mcp.json` registers it, so a session
started here drives the app with nothing to set up but a build of `studio-mcp`:

```sh
claude mcp add studio -- /abs/path/to/studio-mcp --structured-only
```

Add `--structured-only` for a client that reads `structuredContent`, which is most of
them: the specification says a server should also send the same JSON as escaped text,
and on a 24-clip timeline that second copy is more than half the answer.

### Whoever holds the project serves it

One rule, about the file rather than about modes, and applied per call. Usually the
project named on the command line is the stdio server's to open. When the app has that
same project open it holds the claim on it, the claim says where the app answers, and
the call goes there: it happens in the window, live, on the undo stack the person is
using, offered the tools they switched on. Close the window and the next call is served
with no window again. There is no flag, because the project already decides it.

So the claim is taken for the length of a call, not the length of the process. Opening
the project in the app is then all a person has to do, and the stdio server reloads its
copy when the file changed while it did not have the claim.

The app's side is `src-tauri/src/attach.rs`: a socket in the app's own config folder at
mode 0600, named in the claim so a client finds it by being refused the file rather than
by guessing a path. A client greets it with the project it means, and a window that has
since closed that project says so rather than editing another one. A call that changed
something is saved before it is answered. Cancellations and progress notices do not
cross the socket; `export.status` is how an attached client follows a render.
[ADR-0010](adr/0010-the-window-serves-the-open-project.md) has the reasoning and what it
costs.

Two names. The catalogue's `area.verb` is a valid protocol name. Model providers'
function calling is narrower (no dots, 64 characters), so `Tool::wire_name()` gives
`area_verb` and `find_by_wire` maps back by lookup, never by substitution.

## Guardrails

`crates/studio-agent/tests/contract.rs` holds every tool, present and future, to:

- a name that is `area.verb`, filed under that area, unique, and valid for both carriers
- a description long enough to choose by and short enough to carry
- an input schema that is a closed object (`additionalProperties: false`) with every
  argument described and camelCase, every `$ref` resolving inside it
- hints that agree with each other and with the area (a query only reads; only the bin
  and exports reach outside the document)
- `expectedRevision` on exactly the tools that write
- undo never offered to another process, and a default surface of at most 22 tools
- a snapshot of the whole published surface, which fails on any change until
  `CATALOGUE_VERSION` is bumped and the snapshot regenerated with
  `STUDIO_UPDATE_SNAPSHOT=1`

- every object a caller can write closed at every depth, not only the top: `settings`
  on a render and `effect` on a clip refuse a field they do not name
- no definition carried that the tool's schema does not reach. Each command's schema
  used to bring every shared type with it, which made the published catalogue five times
  the size it needed to be; `schema::prune_defs` keeps only what is referenced

The contract tests also hold that no description speaks Rust (a field "left `None`", an
argument in snake_case), that a tool which takes somewhere to write says it reaches
outside the document and one that removes says it is destructive, and that every tool
which takes an address can be told which sequence the address is in.

`call` is the entry that checks the policy. `act`, `ask` and `import` are the pieces it
is made of, public for a host and for tests that hold a document and nothing else; a
carrier that offers tools to a caller goes through `call`.

At run time `call` adds: an argument the schema does not name is refused with the
spelling it probably meant (`clip_id` -> "it is spelled clipId") rather than dropped, and
a number where thousandths are wanted is refused rather than rounded, with a remedy
that says what the unit is ("1.5 is written 1500").

### What `destructiveHint` means here (decided)

`destructiveHint` marks a tool that loses what was there with no way to name it back:
a removal, a ripple. A setter that replaces a value in place, such as
`clip.set_color_nodes`, is not marked. In the app it is one step of undo, and marking
it would put an approval in front of every slider the assistant moves, which is the
friction the in-app approval exists to avoid. The guardrail for a setter is the
revision instead: every tool that writes takes `expectedRevision`, and a caller working
from a document that has since changed is refused. An outside caller has no undo, so it
should pass `expectedRevision` and read before it replaces a value it cares about.

### Measured against the Model Context Protocol, and what is still short of it

A read of the layer against the 2025-11-25 specification and Anthropic's guidance on
tools for agents found the shape sound: version negotiation, closed input schemas,
explicit hints, tool failures as `isError` results with text beside the structured
answer, no answer to a notification, and a policy no outside caller can get round.
What it found short, and what was done:

- A message that is not one request (a batch, a bare value, one without `jsonrpc`) was
  met with silence. It is answered with -32600 and a null id.
- A change the MCP server could not save was reported as a success. The answer is now
  an `isError` result saying the change is in memory and not on disk.
- An export wrote over a file of the caller's that happened to have its working name
  (`name.partial.ext`). That name has to be free now. An interchange file is written
  whole or not at all, as a render is.
- `export.cancel` answered only `cancelled: false` for a package it could not stop. It
  says what is running and why.

Known and not yet done, so a caller can allow for them:

- `notifications/cancelled` and `ping` are heard while a tool runs: a thread reads
  standard input, answers `ping` at once and marks the named request cancelled. A
  cancelled analysis or still has its FFmpeg stopped and gets no response, as the
  specification asks; a cancel for a request that is not running is ignored. Other
  requests are still handled one at a time, in order, so a request queued behind a long
  call waits for it (unless it is cancelled, in which case it never starts). Cancelling
  does not reach a render or package, which are jobs: use `export.cancel`. A caller
  that puts a `progressToken` in a request's `_meta` is sent `notifications/progress`
  once a second while that call's FFmpeg runs, counting seconds (an analysis does not
  know how far along it is); one that does not is sent none.
- Revisions are within one process, so two programs on one project file would each
  save over the other. A program that opens a project claims it with a hidden file
  beside it (`.Name.studio.lock`, `persist::ProjectLock`): an operating system lock on
  that file, which the system lets go however the program ends, so there is never a
  stale claim. The app and the MCP server each refuse a project the other has open,
  saying which has it. The hidden file stays beside the project after it is closed:
  removing it while another program has it open would let that one lock a file nobody
  else can see.
- `outputSchema` promises only `revision`. The rest of each answer is described in the
  tool's description, not typed.
- The footage guard compares paths as written (see Export and history).

## Evaluating the tools

`crates/studio-agent/tests/workflows.rs` is the task set: requests the way a person
types them ("Cut the dead air out of the interview"), each with a verifier that judges
the document rather than the calls. The model's part is played by a scripted reference
solution, which costs nothing to run and proves what a model run cannot prove cheaply:
every task is solvable, with only the tools offered by default, inside the assistant's
step budget, and every verifier fails on an untouched document. To evaluate a model, give
it each `prompt` and the default surface, let it drive `studio_agent::call` (or connect it
to `studio-mcp`), and apply `verify`. Add a task whenever a tool is added.

## Looking inside the media

`media.find_silence`, `media.find_cuts`, `media.find_black` and `media.measure_loudness`
take a clip and answer in timeline frames, mapped through the clip's position and speed
(`src/analyse.rs`). A stretch that runs to the edge of the clip says so
(`fromClipStart`, `toClipEnd`), because only what the clip shows was looked at and the
media may carry on. Loudness is reported as recorded and as played, with the clip's own
level added. In a read, a clip's effects are their names when brief and their full
settings when `detail` is `full`, so a caller can read what something is set to before
changing it.
