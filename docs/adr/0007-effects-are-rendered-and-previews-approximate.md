# ADR-0007: Effects are what the render says; previews approximate

Date: 2026-11-20
Status: accepted

## Context

ADR-0005 made three backends agree on a clip's transform: the FFmpeg render, the
AVFoundation preview and the browser preview draw the same picture from the same
numbers, and a test asserts the anchor invariant in each.

Schema version 4 adds speed, fades, a level and a list of effects. They do not all fit
that rule equally well.

- Speed, fades and level are things a compositor does natively. AVFoundation scales a
  time range, ramps a layer's opacity and ramps a track's volume. CSS has a playback
  rate and an opacity.
- Picture effects are filters. AVFoundation applies one either through layer
  instructions, which is what the preview is built on (one instruction per track, with
  a transform and an opacity), or through a Core Image handler for the whole frame. The
  two cannot be combined, and a custom compositor that did both would be a second
  renderer to keep in step with the first. CSS has a brightness, a contrast, a
  saturation and a blur that are near FFmpeg's but not the same arithmetic, and nothing
  at all for a lookup table, a key, a denoise or a stabiliser.

## Decision

The render is the definition of every effect. `export/render.rs` is where an effect
becomes a filter, and nothing else is allowed to disagree with it by claiming to be
exact.

- **Speed, fades and level are in all three backends** and are held to the transform's
  standard: the same clip plays at the same speed, fades over the same frames and sits
  at the same level everywhere. The one stated gap is a boost: AVFoundation documents
  volume only up to one, and a browser element cannot exceed its file, so a clip turned
  up past its recorded level is certain only in the render.
- **A transition is in the render and the browser preview.** A cross dissolve is the
  same in both, which hold the earlier clip on underneath. The other kinds are FFmpeg's
  `xfade` in the render, and in the browser preview the nearest thing CSS has: the
  wipes and pushes are the same geometry, the dips go through whatever is under the
  track rather than through a colour, and the iris has a hard edge. The native preview
  shows every kind as a fade in: a composition track cannot hold two clips at once,
  and giving every transition a lane of its own is a change to how the preview is
  built rather than an addition to it. A frame rested on inside one is the render's.
- **A speed ramp is in the render and the browser preview.** The native preview plays
  the clip at its average speed: it shows the right stretch of media for the right
  length of time, and is ahead or behind in between. Giving the composition a piece
  for each quarter second would be exact, and would mean a clip's fades and keyframes
  were worked out per piece instead of per clip.
- **A proxy is in the previews and never in the render.** It is the one thing here
  that goes that way round, and on purpose: it exists so the viewer can keep up.
- **Keyframed motion is in the render and both previews.** The browser preview works
  out the transform at each frame with the core's own arithmetic. The native preview
  joins the keyframes with AVFoundation's transform ramps, a frame at a time across a
  turn, because a ramp mixes matrices and a turn is not a straight line between two.
  One thing it leaves out: a clip that both fades and has a keyframed opacity keeps the
  opacity it starts with, since a fade is a ramp on the same number and two ramps may
  not cover one instant.
- **A blend mode is in the render and the browser preview**, where CSS has the same
  modes with the same arithmetic. The native preview draws the clip as `normal`.
- **Masks, curves and colour-space conversion are in the render only.**
- **Text is in the render only.** Neither preview draws it. A web font laid over the
  picture would be near FFmpeg's FreeType rendering of a different font file without
  matching it in width, and a title that wraps differently in the viewer than in the
  export is worse than one the panel says is not shown. `export.still` shows a titled
  frame exactly.
- **Picture effects are in the render, approximated in the browser preview, and absent
  from the native preview.** `previewFilter` in `src/clip.ts` maps colour and blur to
  CSS and is named as an approximation. The native preview draws the clip without them.
- **The way to see an effect exactly is `export.still`**, which runs the render graph
  over one frame. It is the same code path as the export, so it cannot drift from it.
- **The native viewer asks for that still by itself when it is paused.** When the
  playhead rests for a quarter of a second on a frame whose clips have an effect, a
  blend mode, a ramp, a keyed colour or a dissolve in progress, the app renders that
  one frame through the render graph and lays it over the player's picture
  (`viewer_exact_frame`, `src/playback/exactFrame.ts`). Playing, moving the playhead,
  dragging on the picture or changing the document takes it away. So every statement
  above about what the native preview leaves out is a statement about playback and
  scrubbing; a frame that is rested on is the export's frame. A frame that fails to
  render leaves the player's picture, which is what was there before.

## Consequences

- The Inspector says, on a clip with picture effects, that the viewer plays it without
  them and shows them when paused. Silence here would be read as the effect not working.
- The paused frame costs one FFmpeg run of a single frame, bounded by the short job
  limit, and only on frames that need it. It is not a cache and not a compositor:
  playback of effects still wants one, and this ADR is still where that starts.
- A caller driving the document as an agent has a truthful way to look: a still.
- If the native preview ever grows a custom compositor, this ADR is the thing to
  revisit, not the render.
