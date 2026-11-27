# Project schema

The project document is defined once, in Rust (`crates/studio-core/src/model.rs`).
TypeScript types in `src/bindings/` are generated from it by `ts-rs` and must never be
edited by hand. This page explains the shape and the invariants that
`Project::validate` enforces. When the code and this page disagree, the code is right and
this page is a bug.

Current `SCHEMA_VERSION`: **28**

## Shape

```
Project
├── schemaVersion, id, name
├── media: MediaAsset[]          (the bin)
│     id, name, path, kind (video | audio | image), durationUs,
│     video? { width, height, rotation?, frameRate, codec, color? },
│     audio? { sampleRate, channels, codec },
│     fingerprint { sizeBytes, modifiedUnixMs }
├── scenes: Scene[]              (3D layers; shown in the bin; see "Scenes")
│     id, name, script,
│     nodes: SceneNode[]
│           id, name, visible, color, transform: Transform3,
│           kind (tagged by type: cube | sphere | plane | cylinder | cone | torus |
│                 empty | camera { fov } | light { light, intensity }),
│           keyframes: { at, transform: Transform3 }[]
└── sequences: Sequence[]      (at least one; shown in the bin)
      id, name, timelineColor? { space, gamma },
      format { width, height, frameRate: Rational, sampleRate },
      tracks: Track[]
            id, kind (video | audio), name, enabled, locked,
            clips: Clip[]
                  id, name, start, duration, enabled, link?,
                  transform { position: Offset, scale: Scale, rotation,
                              anchor: Offset, opacity }
                  speed, fadeIn, transitionIn, fadeOut, gain,
                  colorNodes: ColorNode[]
                  effects: Effect[]   (tagged by type; see "Effects")
                  source: ClipSource
                        { type: "media", mediaId, sourceStart }
                      | { type: "scene", sceneId, sourceStart }
```

## Time

- `Frame` is an integer count of frames at the frame rate of the sequence the clip is
  in. Each sequence carries its own format, so the same count means different wall time
  in different sequences. Every timeline
  `start`, `duration` and `sourceStart` uses it. There are no float times in the document.
- `Rational { num, den }` holds exact rates such as `24000/1001`.
- Media duration is stored as microseconds (`durationUs`) because that is what ffprobe
  reports. It converts to sequence frames with a floor, so a clip built from it never reads
  past the end of the file.
- Floats appear only when leaving the document: FFmpeg seek arguments and OTIO rates.

## Transform

Every clip carries a `Transform`: where its picture sits in the sequence frame and how
opaque it is. It is the document's half of compositing; the other half is track order.

- Values are **thousandths of their unit** (`Milli`, an `i32`), so `MILLI` (1000) is one
  pixel, one degree or a factor of one. The document holds no floats here for the same
  reason it holds none for time: undo and dirty tracking compare whole documents, and a
  float dragged in from a slider makes that comparison unreliable. One divisor reads
  every field, and `units()` applies it at the tool boundary.
- `position` and `anchor` are `Offset`s: pixels right and down from the **centre** of the
  frame, the way Resolve measures pan and tilt rather than Premiere's absolute Position.
  Zero is therefore the identity, and a centred clip stays centred when the sequence is
  resized, so no default has to be recomputed when the format changes.
- `scale` is a factor of the **fitted** picture, not of the source. Every backend first
  fits the clip into the frame (scaled to fit without cropping, centred), exactly as it
  did before transforms existed, then applies the transform. So the same numbers mean the
  same picture whatever the source resolution is, and `Transform::IDENTITY` renders
  byte-identically to the old behaviour.
- Order is scale, then rotation, both about `anchor`, then translation by `position`.
  Rotation is clockwise.
- `scale` is always positive: a flip is a separate effect, not a negative scale, because
  FFmpeg's `scale` filter needs positive dimensions.

## Speed, fades and level

- `speed` is thousandths of the media's own rate: `MILLI` is normal, 2000 twice as fast.
  `duration` is always the length on the timeline, so a clip reads
  `source_frames(duration, speed)` frames of media, rounded **up**, and a stretch of
  media fills `timeline_frames(source, speed)` frames of timeline, rounded **down**. The
  two roundings are chosen so they can never disagree about whether a clip fits inside
  its media. Every place that used to add `duration` to `sourceStart` now goes through
  `Clip::source_end` or `Clip::source_frame_at`. The sound of a retimed clip keeps its
  pitch.
- `fadeIn` and `fadeOut` are frames over which the clip comes up from nothing at its
  head and goes down to nothing at its tail: the picture on its alpha, so what is under
  it shows through, and the sound on its level. `normalize_fades` runs after every edit
  and keeps them inside the clip, the fade in winning when both no longer fit. A fade
  belongs to its edge: a split or an overwrite that cuts an edge away takes that edge's
  fade with it.
- `transitionIn` says the fade in is a transition from the clip before it on the same
  track rather than a fade up from nothing: `{ kind, cut }`, or null. Nothing in the
  document overlaps to make one. The renderer holds the earlier clip on past its own
  end, from its unused media, for as long as the later clip's fade in lasts, and where
  that media runs out its last frame is held. A `crossDissolve` then needs no filter:
  the later clip fades in on its alpha over the earlier. Every other `kind` is one of
  FFmpeg's `xfade` transitions (`TransitionKind::xfade` names which), run over the two
  clips each drawn on a frame of its own. The sound is cross faded whatever the kind.
- The document holds a transition one way: the later clip begins where the transition
  begins. A transition centred on a cut is made by rolling the edit point back by half
  its length, and `cut` is how many frames into the fade in the cut it was put on is:
  zero when it starts on the cut, `fadeIn` when it ends on it. Taking the transition off
  rolls the edit forward by `cut`, and an interchange file writes the cut there. It is
  only ever there on a clip that has a fade in and begins exactly where another ends,
  and `normalize_fades` turns it back into a plain fade when an edit parts the two,
  rather than refusing the edit. Version 25 replaced the boolean `dissolveIn` with it:
  a dissolve from before is a `crossDissolve` with `cut` zero.
- `gain` is thousandths of a decibel from the level as recorded. It is zero on a clip on
  a video track for the same reason an audio clip's transform is the identity.

## Speed ramps

`ramp` (version 12) is how a clip's speed changes across it, in thousandths from -900 to
900. Nought is one steady speed. Otherwise `speed` is the average, and the clip starts
at `speed * (1 - ramp)` and ends at `speed * (1 + ramp)`, changing steadily between.

The clip reads the same stretch of media in the same number of frames whatever its
ramp is. That is the whole of the design: `duration`, `source_duration` and
`source_end` do not know a ramp exists, so trims, the room a retime may take, and the
check that a clip stays inside its media are exactly what they were. What changes is
`Clip::source_frame_at`, which every reader already asks: after a share `u` of the
clip it has covered `u + r(u² - u)` of its media. `Clip::timeline_offset_for` is that
turned round, for the analysis tools, and the frontend's `sourceFrameAt` is the same
arithmetic.

A piece of a ramp is a ramp, so an edit that cuts a clip down (`retimed_within`) gives
each piece the speed and the ramp that play its stretch as the whole did, to within
the one frame that rounding a speed to a thousandth can cost. Linked clips share a
ramp as they share a speed. A still has none.

## Color nodes

A sequence with a `timelineColor` is graded with color nodes, on the model of an
unmanaged DaVinci Resolve project (DaVinci YRGB): the numbers a clip's file decodes to go
through the clip's `colorNodes` in order, and what leaves the last node is what goes in
the file. Nothing is converted that a node does not convert. A sequence without one
renders its older color effects as it always did.

`timelineColor` is `{ space, gamma }`, usually `daVinciWideGamut` and
`daVinciIntermediate`. It converts nothing. A corrector's exposure and white balance are
defined on light, so those two go by what the numbers are: the output of the last
`conversion` before the corrector, or `timelineColor` where there is none. Every other
tool works on the numbers as they arrive.

A color space (`sGamut3Cine`, `sGamut3`, `daVinciWideGamut`, `rec709`) is a set of
primaries. A gamma (`sLog3`, `daVinciIntermediate`, `cineonFilmLog`, `rec709A`,
`gamma24`, `srgb`) is the curve the numbers are on. They are never one value.

Node operations:

- `conversion`, a color space transform: `inputSpace`, `inputGamma`, `outputSpace`,
  `outputGamma` and `toneMapping` (`none`, or `daVinci`, which rolls highlights off into
  the output's white along the curve DaVinci Resolve's default was measured to follow).
- `serial`, a corrector: exposure (thousandths of a stop), `temperature` (kelvin, 1000 to
  15000, 6500 changing nothing), `tint` (-150 to 150, positive magenta), contrast pivot,
  `grade`, `tone` (`highlights`, `shadows`, `whites`, `blacks`, tenths from -1000 to
  1000, and `fadedFilm`, 0 to 1000), master and R, G, B `curves` (thousandths, 2 to 32
  points, increasing x, ends at 0 and 1000), `hueCurves` (each empty or 2 to 16 points,
  500 changing nothing), `rangeWheels` and four log `wheels`. `grade.brightness` is the
  ASC CDL offset.
- `look`, a LUT: `file` (`path` and `sha256`, or null before one is chosen, when the node
  passes the picture through) and `intensity` (0 to 1000). A LUT maps whatever numbers
  reach it; what it is fed is the chain's job.

Media `video.color` holds the file's color tags, an optional `inputOverride`, and
`camera`, what the camera wrote into the file (Sony's XAVC cameras name their log and
gamut in NonRealTimeMeta, where the standard tags are empty), read once when the file was
probed. None of them converts anything. What a clip was shot in is the override, else
`camera`, else Rec.709 / Rec.709-A, and that is where the first transform of a clip of
that file starts.

A picture clip is laid in with that chain already on it: `CST IN` from what it was shot in
to where it is graded, and `CST OUT` from there to Rec.709-A (version 26). Log footage is
graded in DaVinci Wide Gamut / Intermediate; footage that is already what it will be
delivered as converts a space to itself in both, so the picture is untouched, nothing is
baked for it, and a cut that is only a trim is still copied rather than encoded. A
sequence is given a `timelineColor` by the edit that first puts a node on one of its
clips that needs one: a `serial` corrector, a `look`, or a `conversion` that converts
something. `ResetClipColor` lays those two transforms back on a clip, and being told what
a file was shot in (`SetMediaInputProfile`) moves them on every clip of it that nobody
has graded yet. A clip from a project older than version 26 keeps its empty chain, which
passes the picture through just the same. See
[the node semantics](adr/0008-serial-color-nodes.md).

Versions 14 to 22 built this up under a color-managed ACES pipeline (`managedColor`),
which version 23 replaced. The migration turns a managed sequence into one graded in
DaVinci Wide Gamut / Intermediate, gives each `conversion` a color space and gamma on
both sides (an input that followed what arrived becomes what the node before produced),
drops what a LUT said it expected and produced, and maps spaces that are no longer
offered to DaVinci Wide Gamut / Intermediate. Grades are not kept looking the same
across it, since the picture path itself changed. Version 24 replaces the `simple` tone
mapping with `daVinci`; a transform that used the first uses the second.

## Serial color nodes

Version 13 adds `colorNodes` to every clip. Older clips start with an empty list,
preserving the entire input picture including keyed grades. A video clip can have
up to 64 nodes, each with a clip-local UUID, a printable name (1 to 64 characters),
an enabled flag and one operation: primary correction, tonal balance, curves or a LUT.
A balance wheel holds a hue in degrees (0 to 359, red at zero) and a strength from 0 to
1000. Shadows, midtones and highlights move the corresponding RGB curve knots. Audio
clips have an empty list. Enabled nodes process the input in list order before keying,
masks and titles. Neutral nodes are saved. OTIO carries the list in Studio metadata.

## Effects

`effects` holds at most one `Effect` of each `EffectKind`, **sorted by kind**, which is
also the order they apply in: `colorSpace`, `deinterlace`, `denoise`, `stabilize`,
`color`, `curves`, `lut`, `blur`, `sharpen`, `chromaKey`, `mask`, `text` on a picture;
`pan`, `loudness` on a sound. The order is fixed rather than editable: put the source's
colours right, clean up, grade, soften, cut holes (the key, then the mask, on the same
alpha), and draw lettering last so it is not graded, softened, keyed or masked.

`colorSpace` names what a source was recorded in when that is not Rec. 709: two kinds
of standard definition, Rec. 2020, and the two high dynamic range transfers, which are
tone mapped. `curves` moves the shadows, midtones and highlights separately, each from
-1000 to 1000, as a curve through five points. `mask` shows only a rectangle or an
ellipse of the picture, placed and sized in thousandths of the picture, with a feather
and an invert.

Version 10 added two things to those. `curves` has a `red`, a `green` and a `blue`, each
with its own shadows, midtones and highlights, applied after the master curve: a cast
taken out of the shadows, or the highlights warmed. And a `mask` may be a `polygon`,
drawn point by point: `points` holds from 3 to 16 corners in order round it, in
thousandths of the picture, and is empty for the other two shapes. A polygon is where
its points are, with a hard edge; it does not use the centre, size or feather.

Version 15 lets a `text` effect name its `font`: the family of an installed font, such
as `Futura`. It is optional and nothing already written changes; a title without one is
drawn in the default font. A name is up to 100 characters with none of `' \ : , ; [ ] = %`,
which would end the option it is written into or be read as a pattern. A family that is
not installed where the render runs is drawn in whatever FFmpeg substitutes, so a
project moved between machines keeps the name and may change its look.

## Keyframes

`keyframes` (version 8) is the transform at chosen frames of a clip, for a picture that
moves, grows, turns or fades over time. Each is `{ at, transform }`, with `at` counted
in frames from the clip's first. Between two keyframes every number of the transform
goes from one to the other in a straight line at a steady rate; before the first and
after the last it holds. `Clip::transform_at` is that rule, in whole thousandths like
everything else, and the frontend's `transformAt` is the same arithmetic.

- Empty on a clip that sits still, which is most clips; then `transform` is the whole
  story. Otherwise `transform` is kept equal to the first keyframe's, so a reader that
  knows nothing of keyframes (FCP7 XML, an older tool) draws the clip where it starts.
- It is the whole transform that is keyed, not each number separately. A keyframe set
  with only one number given takes the others from where the clip already is at that
  frame, so they are not disturbed, and there is one list to keep in order rather
  than five.
- `SetClipsTransform` is refused on a keyframed clip: one value for the whole clip has
  no meaning there, and guessing which of three things was meant is worse than saying
  so. `SetClipKeyframe` and `RemoveClipKeyframes` are what apply.
- A keyframe stays at the frame of the **timeline** it was set at when the clip is
  trimmed, and a cut puts a keyframe on each side of itself, so both halves move as
  the whole did. A retime keeps each keyframe at its share of the clip.
- At most 32 set by commands; validation allows two more, for the pair a cut adds.
- A turn goes the way the numbers say: 0 to 720000 is two whole turns, not none.
- `ease` (version 9) on a keyframe is how the picture leaves it for the next:
  `linear`, at a steady rate, or `smooth`, slowly away and slowly in, by 3t² - 2t³.
  `Ease::progress` gives the share of the leg as a whole-number fraction, so the
  result is still exact thousandths. A cut through a smooth leg is the one edit that
  cannot leave the picture moving just as it did: each half eases on its own.
- `color` on a keyframe (version 11) is the grade at that frame, for a colour that
  changes over the clip. Every keyframe of a clip has one or none does. When they do,
  the clip has no `color` effect: its colour is what its keyframes say, interpolated as
  the transform is, and `SetClipsEffect` with a colour is refused as `SetClipsTransform`
  is. Giving one keyframe a colour for the first time starts every keyframe from the
  colour the clip had; `RemoveClipsEffect` for `color` takes it off the keyframes and
  keeps them; removing every keyframe leaves the opening colour as an effect again.
- The other effects are not keyed. FFmpeg's `eq` takes an expression for each of its
  numbers and works it out per frame; its blur, sharpen, key and the rest take a
  number, so there is nothing to hand a changing value to.

## Proxies

`proxy` on a media asset (version 9) is the absolute path of a smaller copy of the
file, or null. It is for the viewer and for nothing else: the picture plays from it
when it is named and its file is there, and every export, every measurement and every
interchange file reads `path`. A proxy has the same length and frame rate as what it
stands for, so a frame of one is the same moment as the same frame of the other and no
offset in the document means anything different. A proxy whose file is missing is not
an error and not offline media; the original is simply played.

## Blend

`blend` (version 7) is how a clip's picture is combined with the layers under it:
`normal`, `multiply`, `screen`, `overlay`, `softLight`, `add`, `darken`, `lighten` or
`difference`. It is a field of the clip and not an effect because it is not done to the
clip's picture: it is how that picture meets the others, which is the composite's
business, as opacity is. The mode is applied where the clip covers the layers below,
and the clip's alpha (its opacity, key, mask and fades) says how much of the result is
used. `normal` on every audio clip.

### What is stored

An effect whose numbers change nothing is not stored, so a clip with a blur of zero and
a clip with no blur are the same document. Every number is thousandths of its unit and
is clamped, not refused, when set. A `lut` names an absolute `.cube` or `.3dl` path and
may not contain the characters that would end a filter option.

`text` (added in version 6, which changed nothing already written) is lettering drawn
on the clip's picture: a title, a caption, a lower third. `size` is thousandths of the
frame's height, and `x` and `y` place it from 0 (against the left or top edge) through
500 (centred) to 1000 (against the right or bottom), so it cannot be placed outside the
picture. `plate` is how solid the dark plate behind it is. The words are the one thing
here that is refused rather than clamped: up to 500 characters, no control character
but a line break. Nothing else is refused, and nothing is escaped in the document; the
renderer escapes them for FFmpeg, and a test holds that to a render from a text file.
Text with nothing to read changes nothing and so is not stored. There is one font, the
system's plain sans serif or the file named by `STUDIO_FONT`: a font named in the
document would have to exist on every machine that opens it, which packaging does not
yet arrange.

## Scenes

A 3D layer is a `Scene` in `scenes` (version 27, ADR-0011), and a clip plays one through
`ClipSource::Scene { sceneId, sourceStart }`. The clip holds the reference and nothing
else, so every clip of a scene, the bin and the 3D workspace edit one object, and a
split leaves two clips of one scene as it leaves two clips of one file.

- A scene has **no length**. A clip of it can be any length, like a still, and frame `n`
  of the scene is source frame `n` of the clip. How long the layer is, is decided on the
  timeline only. Edits that look at a clip's media treat a scene clip as a still: no end
  to run out at, no speed to change, no sound, no source colour.
- A scene is `nodes` and a `script`. Nodes are a flat list of primitives, a camera and
  lights, which is what the workspace's panels edit. The script is three.js code that
  runs after the nodes are built. Together they are a pure function of the frame number,
  which is what lets a scene be baked to a movie.
- `background` is a colour or nothing (version 28). With nothing, which is what a new
  scene and every scene from before version 28 has, the layer is drawn over nothing and
  what is under its clip shows through. With a colour the layer is opaque. A script that
  sets `ctx.scene.background` itself still has the last word, as it runs after.
- Every number is an integer in thousandths, as everywhere else. `position` is
  thousandths of a unit, `rotation` thousandths of a degree as XYZ Euler angles (three.js's
  convention), `scale` thousandths of a factor, a camera's `fov` thousandths of a degree,
  and a light's `intensity` thousandths of a unit.
- `keyframes` on a node are `{ at, transform }` with `at` a frame of the scene. Empty for
  a node that sits still, then `transform` is the whole story. Otherwise sorted with no
  frame twice, linear between two, held before the first and after the last.
  `SceneNode::transform_at` is that rule in whole thousandths, rounding halves away from
  zero, and the TypeScript runtime mirrors it.
- `Scene::new` is what a new layer starts with: a cube at the origin, a camera at
  (4, 3, 6) looking at it, and a sun.
- Bounds: 512 nodes, a script of 64 KiB, 1024 keyframes on a node, a field of view of 1
  to 179 degrees, an intensity of 0 to 100, and no scale component of zero.
- Scenes are edited by `AddScene`, `RemoveScene` (refused while a clip plays the scene),
  `RenameScene`, `SetSceneNodes` and `SetSceneScript`, which replace a half whole,
  `SetSceneBackground`, which sets or clears the colour, and
  `InsertScene`, which places a clip of one over what is under it as `InsertMedia` does
  (five seconds unless told, video tracks only). A node sent without an `id` is given one;
  the list is checked as a whole afterwards, so a bad list changes nothing.
- `scene::bake` is the seam below the document. `bake_requests` says which movies a
  project needs, one per scene and sequence, as long as the most any clip of the scene
  reads; `BakeKey` names one by a hash of the nodes, the script, the background when
  there is one, the sequence's size and rate and the frame count (not the scene's name
  or id); `baked` swaps each scene clip
  for a clip of its movie, keeping the rest of the clip, and removes and lists the clips
  that have no movie yet.
- Backends below the document never see a scene. A clip with no media is skipped by
  render, export and interchange, because a bake of it replaces it before they run.

## Invariants

| Rule | Why |
|---|---|
| `schemaVersion` equals the build's `SCHEMA_VERSION` | Older files are migrated on load, never edited in an old shape |
| A project has at least one sequence | There is always something to open, and `first_sequence` cannot fail |
| Every id is unique across project, sequence, media, scenes, tracks and clips | Commands address entities by id alone |
| Width and height are even, positive and at most 8192; sample rate is 44.1, 48 or 96 kHz; frame rate is positive and at most 240 | H.264 and ProRes 4:2:2 need even dimensions; these are the rates FFmpeg and NLEs share |
| Clips on a track are sorted by `start` and never overlap | Stacking is between tracks, never within one |
| `start >= 0`, `duration >= 1`, `sourceStart >= 0` | No negative time |
| A clip's media exists (a scene clip has none), and has a video stream on a video track or an audio stream on an audio track | Render and export can trust every reference |
| `sourceStart + duration` fits inside the media, except for still images | No reading past the end of a file |
| A link group has at least two clips on distinct tracks of one sequence, all with equal `start`, `duration`, `source` and `speed` | Linked video and audio stay in sync through every edit. Clips in different sequences cannot move together, and their frames are counted at different rates |
| Names are at most 256 characters | Bounded input from the UI and from project files |
| A clip's `scale` is positive and at most 100x, `opacity` is 0 to 1x, `rotation` is within one turn, and `position` and `anchor` stay within four frame widths of centre | Values every backend can actually draw, and two documents showing the same picture hold the same numbers |
| A clip on an audio track has the identity transform | A transform moves a picture; nothing would ever apply one there |
| `transitionIn` implies `fadeIn > 0`, and its `cut` is from 0 to `fadeIn` | A transition is a kind of fade in, and the cut it was put on is somewhere in it |
| An audio clip's `blend` is `normal` | It has no picture to combine |
| `ramp` is within ±900, and equal across a link group | A clip never stops or runs backwards, and a picture and its sound stay in step |
| `keyframes` are in order, one to a frame, inside the clip, each in range, and `transform` equals the first | One rule for what the clip does at any frame, and a sensible reading for a tool that ignores them |
| An audio clip has no `keyframes` | It has no picture to move |
| `speed` is 0.1x to 16x, `gain` is -60 dB to +24 dB and is zero on a video track, and `fadeIn + fadeOut <= duration` | Values every backend can play, and nothing carried that no backend would apply |
| `effects` are sorted by kind with no kind twice, each in range and not neutral, and each of the kind its track takes | One canonical document per picture; a sound effect on a picture would never be applied |
| `sourceStart + source_frames(duration, speed)` fits inside the media | No reading past the end of a file at any speed |
| A scene's id is unique across the project, and a node's id within its scene | Commands address scenes by id alone, and nodes by id within one |
| A scene clip names an existing scene, is on a video track, and has `sourceStart >= 0` | Nothing plays a scene that is not there, and a scene has no sound |
| A scene has at most 512 nodes, a script of at most 64 KiB, nonzero scales, a camera `fov` of 1 to 179 degrees and a light `intensity` of 0 to 100 | Bounded input from the UI, an agent and project files, and values three.js can draw |
| A node's `keyframes` are in order, one to a frame, from frame 0, at most 1024 | One rule for where a node is at any frame |

Because every member of a link group shares its timing, an edit either reaches the whole
group or the group has to give up its link. Move, trim, split and delete always apply to
the group. An overwrite applies to it too, so dropping a clip over part of a linked pair
trims or splits both sides and the link survives (both halves of a split pair get a link
of their own). When part of the group sits on a track the overwrite does not clear, a
locked track for example, those clips keep their timing and the link dissolves instead.

## Track order

Tracks live in one list. Order within a kind is stacking order: a later video track
covers an earlier one. The UI shows video tracks top-down from highest to V1, then audio
tracks from A1 downward.

## Sequences

A project holds several. Each carries its own format, so a 25 fps cut and a 24 fps
version can live side by side. Nothing in the document records which sequence a window
is showing: a command names the sequence it acts on, and which one is open is a property
of the window, not of the work (ADR-0004).

Ids are unique across the whole project, so a track or clip id identifies one clip
whichever sequence holds it.

## Extending

- New clip kinds (generated, motion) are new `ClipSource` variants, as 3D scenes are. Each must bake to a
  media file before export, so OTIO and XML stay media-only.
- Any change to a persisted type bumps `SCHEMA_VERSION` and adds a migration in
  `persist.rs` (see AGENTS.md invariant 4). A migration writes the new shape out rather
  than relying on a serde default, so a document in the editor is always current and a
  file claiming the current version but missing a field is a real error.
