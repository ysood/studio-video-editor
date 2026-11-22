# Serial color nodes

Color is a workspace for grading one shot at a time. The bottom switch opens
a viewer and node inspector above a chronological shot strip and a serial node editor.
Selecting a shot selects its clip and seeks the viewer. Selecting a node changes the
inspector. Selection and gestures belong to the UI.

The clip owns an ordered list of nodes. Its order is the signal path, so connections
have no separately editable or persisted state. A node has an ID local to the clip,
a name, an enabled flag and one operation: correction, three tonal color wheels, master and RGB
curves, or a file LUT. A neutral or bypassed node is still an editable step. The core accepts the
whole list as one validated, undoable change. A caller editing a previously read
chain can supply the expected chain to reject stale writes. Whole-chain replacement
also supports copying a grade between shots.

Existing clip effects and animated color remain the input to the new chain. This keeps
old projects and the meaning of existing agent tools intact. The chain runs before
keying, masks and lettering. Paused native preview and export share the renderer.
The browser viewer approximates primary correction. The native player shows the source
during playback and the rendered grade when paused. Before grade skips the selected
clip’s nodes in a temporary render copy so comparing pictures creates no undo entry.

Use the existing workspace switch, viewer and field primitives. Show a channel's
tone response on an editable graph and keep numerical entry for precision and keyboard
use. Keep the graph linear with explicit move commands. No freeform graph library
is needed for a chain.

## Managed SDR grading (schema 14)

A Serial corrector contains primaries, four wheels and four custom curves. Each node can also apply a file LUT with declared input and output encodings after its curves. Switching palettes selects a tool within the current corrector. Adding a node establishes another processing stage. Blackmagic documents the same distinction between the corrector and its palettes. Its manual input/output CST workflow places two instances of one transform around creative edits. Studio exposes Conversion as a dedicated node and offers that three-node arrangement in one action. [Resolve Color page](https://www.blackmagicdesign.com/products/davinciresolve/color) and [Blackmagic's node-based CST workflow](https://documents.blackmagicdesign.com/SupportNotes/DaVinci_Resolve_Immersive_Workflow_Guide.pdf).

For the Sony playground the signal path is S-Gamut3.Cine/S-Log3 → AP1/ACEScct → Serial correctors → ACES 2 SDR, 100 cd/m², Rec.709 primaries and BT.1886. The input conversion can also target DaVinci Wide Gamut with DaVinci Intermediate or linear transfer. Studio uses the OCIO transforms for these pairs and checks the Intermediate transfer against [Blackmagic’s specification](https://documents.blackmagicdesign.com/InformationNotes/DaVinci_Resolve_17_Wide_Gamut_Intermediate.pdf). The decoder handles YCbCr coefficients and video range separately. A missing log tag requires an operator assignment. Sony publishes separate gamuts for the same S-Log3 transfer and places middle grey at full-range 10-bit code 420. [Sony S-Log3 technical summary](https://pro.sony/s3/cms-static-content/uploadfile/06/1237494271406.pdf).

The OCIO 2.5.2 CPU renderer uses the Studio Config v4.0.0 ACES 2 transforms. Input conversion assigns an encoding to decoded RGB. Each Conversion sets the encoding for subsequent signal-domain tools. Follow upstream uses the preceding encoding. An explicit different input reinterprets those code values. The sequence's SDR target remains the final delivery contract. Neutral successive conversions can be evaluated without an encode/decode round trip. Exposure is a linear-light stop gain. Warmth and tint use opposing channel gains and have relative units. Saturation uses AP1 luminance. Contrast pivots, gamma, lift/gamma/gain/offset and custom curves operate on the chosen signal encoding. Curves use shape-preserving cubic interpolation. Negative values and scene highlights survive the input and grade. [ACEScct specification](https://docs.acescentral.com/encodings/acescct/) and [ACEScg specification](https://docs.acescentral.com/encodings/acescg/).

Layer resampling and compositing use float32 ACEScg. Finished SDR uses the inverse of the matching display view on input so neutral delivery preserves its appearance. The sequence applies the display transform after compositing. This includes tone and gamut rendering. A camera-to-working-space conversion uses the camera transform. RGB48 feeds the encoder, which performs delivery range conversion. ProRes 422 HQ stores 10-bit video, H.264 review stores 8-bit video, and managed PNG stills store 16 bits per channel with sRGB encoding. The curve histogram samples the input to that node’s curves in their working encoding. The grading scopes sample the Rec.709 output signal ahead of quantization, on a normalized 0–1023 scale. [ACES output transforms](https://docs.acescentral.com/system-components/output-transforms/) and [output presets](https://docs.acescentral.com/system-components/output-transforms/parameters/).

Paused grading and masters use original media. The 540p all-intra review movie reduces decode size for interactive scrubbing and playback. Its cache key includes the sequence, media fingerprints, LUT content and renderer revision. Scrubbing coalesces outstanding native seeks and suppresses stale stills. Controls lock during playback. HDR delivery, arbitrary transfer/gamut combinations and matching Resolve's proprietary wheel math are outside this SDR configuration.

Desktop bundle builds stage a platform-specific frame server with its libraries. Development uses the isolated environment installed by `scripts/setup-color.sh`. A headless worker accepts `STUDIO_COLOR_PYTHON` pointing to that environment. Run `.toolchain/color/bin/python -B tools/color/test_pipeline.py` to check Sony code values, ACES middle grey, SDR ramp precision and node-domain semantics.

## A grade is a table, and FFmpeg draws it

The frame server above is exact and slow. Measured on a 4K 10 bit S-Log3 clip in a
1080p sequence: about one frame a second, 2.3 to 2.9 seconds for a paused frame, and a
review movie of the whole sequence rebuilt on every change to a grade. That is not a
tool anybody can grade with.

A grade is the same sum for every pixel of every frame of a clip. So it is worked out
once, for a 33 point lattice of colours, and written as a `.cube` file: from the values
the clip's file decodes to, through its enabled nodes, to the Rec. 709 picture the
sequence delivers. The sum is the frame server's own (`bake` in `managed/worker.py`
calls the same `lut_domain`, `grade` and `display_transform`), so there is one
definition of what a node does. The ordinary FFmpeg graph then reads the table where a
clip's colour goes (`lut3d`, tetrahedral, on 16 bit RGB decoded with the file's own
matrix and range), and everything else about the clip, its place, its mask, its blend,
its title, is drawn as for any other sequence.

- A table is named for what is in it (the worker's text, the source profile, the
  nodes), kept in the temporary folder, and made only when it is not there. The worker
  is a tenth of a second to start and is not running while FFmpeg draws.
- FFmpeg is the process a render is, so progress and cancelling are unchanged.
- Finished Rec. 709 with no node switched on needs no table and gets none.
- Measured on the same clip: 250 frames in 16.5 seconds (15 frames a second), a paused
  frame in about a second, and 39.5 dB PSNR against the frame server on the same
  frames, the difference being where the picture is resized and not the colour.

What it costs, and where the frame server is still used:

- The graph FFmpeg draws carries 8 bits between its steps, so a ProRes master of a
  managed sequence is still drawn by the frame server, in float, at its speed. H.264,
  H.265, stills, the paused frame and the review movie read tables.
- Layers are mixed as Rec. 709 video and not in linear light, as in an unmanaged
  sequence. A dissolve or a soft mask over a graded clip differs slightly from the
  master for that reason.
- A table cannot blur or sharpen, so those stay filters beside it.
- Scopes, where the player shows the grade itself, are worked out live: the source
  frame under the playhead is read back once at 512 by 256 with the clip's own
  decoding, and taken through the same table the player wears, in memory, on every
  position of a drag and whenever the playhead rests. On the S-Log3 test clip they
  match the exporter's rendered frame to 2.3 in 255 on average. Elsewhere they are read
  off the rendered frame.
- `STUDIO_COLOR_REFERENCE=1` makes the frame server draw everything, for checking a
  table against it.

Not done yet: the native player applying the same table while it plays, so that a
grade is seen moving and not only when the playhead rests.

## The player wears the table

The native player now lays a clip's table over its own picture
(`viewer_table`, `set_table` in `src-tauri/src/viewer.rs`): a Core Image colour cube on
the player layer, told the table's numbers are Rec. 709, so the graphics card does the
looking up on frames the player has already decoded. A managed sequence with one track
of picture plays graded at the player's own speed with no review movie, and a change
to a grade is seen as soon as its table is made.

- One table covers the whole picture, so it is right only while one clip is the
  picture. A sequence with two or more tracks of picture still builds a review movie
  (`playsGraded` in `src/playback/nativeViewer.ts`), and at a frame with nothing or
  more than one clip under it no table is laid.
- The table is asked for again when the clip under the playhead changes or the
  document does, not once a frame.
- Where the player shows the grade itself, the paused frame FFmpeg renders is not laid
  over it. It was, and the picture changed about a second after a grade was set: a
  still image and the player's video are not shown through the same curve, so even the
  same numbers looked a few percent different. The frame is still rendered there, for
  the scopes, and still laid over the picture where the player cannot show the frame
  truly (blur, a mask, a title, a blend, a ramp, a dissolve, a keyed colour, more than
  one picture) and for comparing against the grade switched off. What the player shows
  is how macOS shows the exported Rec. 709 video, which is what the grade is for.
- Letting go of a control shows its value at once as the last draft, rather than
  waiting for the committed table, which is the same table. Measured in the app through
  a screen capture, the picture at release and three seconds later differ by at most
  1 in 255.
- Blur, masks, titles and the other things the player does not draw are still seen
  only when paused (ADR-0007).
- A slider or a wheel still tells the document once, when it is let go, so a drag is
  one step to undo. While it is being dragged the picture follows it anyway: each
  position is sent to `viewer_draft_table`, which has a worker that is kept running
  (`worker.py serve`) work out that grade's table and hand it back as numbers over a
  pipe, and the player wears it without anything touching the disk or the document.
  Measured: about 30 ms a table once the worker is up (170 ms for the first, which is
  started when a managed sequence is shown so a drag does not wait for it), against
  about 300 ms for a table written as a file by a worker started for it. A draft is the
  same numbers as the table the commit then makes, to within 1e-5, so nothing moves
  when the control is let go. Only the latest position is worked out: positions that
  arrive while one is being made are dropped for the newest.

## What a review of the tables found, and what was done

- A clip's transparency was lost in the table step. It is converted with its alpha now.
- A still read its colour from the video table, so an image file held Rec. 1886 numbers
  and was read as sRGB. A still has its own table, ending in sRGB as the frame server's
  stills do. It is 8 bit, where the frame server's was 16.
- A clip whose table could not be made went on wearing the last clip's. The table comes
  off and the reason is returned.
- A table was made when its clip came under the playhead, so for that long the clip
  showed the last one's grade. A sequence's tables are all made when the first is asked
  for.

The older `color` and `curves` effects on a clip in a managed sequence are carried in
its table, ahead of its nodes, by the frame server's own sums (`effects` on a bake), and
are no longer filtered on the encoded picture as well. So H.264 and a ProRes master of
a managed clip grade it the same: on the S-Log3 test clip with a strong colour effect
the two measure 35.9 dB PSNR and cannot be told apart by eye. A keyed colour (one that
changes over the clip) cannot be one table and is still an `eq` filter ahead of it, so
that alone still differs between the two. A dragged inspector slider does not preview
live yet; the colour page's do.

## Rec.709-A, Sony's inputs and Resolve's working space (schema 16)

A managed sequence can deliver `aces20Rec709AV1` beside `aces20Rec709V1`. Both are the
ACES 2.0 Rec.709 output transform, 100 nit, with Rec.709 primaries, and both files are
tagged 1-1-1. They differ in the curve the numbers are encoded for:

- `aces20Rec709V1` is encoded for a BT.1886 display, gamma 2.4 (ITU-R BT.1886). This is
  the broadcast reference and what a graded monitor shows.
- `aces20Rec709AV1` is encoded for how macOS ColorSync and QuickTime decode a 1-1-1
  file, which is close to gamma 1.961, not 2.4. A BT.1886 file shown on a Mac therefore
  looks lifted and flat. Blackmagic's answer in DaVinci Resolve is the Rec.709-A output
  gamma: the same tag, with the values re-encoded so that a Mac's decode lands on the
  picture a 2.4 display would show. Here that is `V = V_1886 ^ (2.4 / 1.961)` on the
  display-referred signal, applied by `deliver` in `processor.py` after the OCIO output
  transform, so tables, the frame server and ProRes masters all carry it.

Rec.709-A is the only delivery the colour page offers. The work is personal and for
social media, watched on Macs, iPhones and iPads and in browsers on them, so there is no
pipeline menu: setting up a chain makes the sequence Rec.709-A, and a sequence that is
still legacy or BT.1886 shows one "Use Rec. 709-A" button. `aces20Rec709V1` stays in the
core and in the agent tools, so a project that has it keeps it. The player wears the
same table as the file, so the preview on a Mac shows what QuickTime will show.

Rec.709-A is also a colour space of its own (`rec709A`, schema 17), so the output
conversion node names it the way Resolve's colour space transform does: Output Color
Space Rec.709, Output Gamma Rec.709-A. Its numbers are BT.1886's through the same
power, so a node or LUT after it sees what the file will carry, and a chain ending in it
delivers exactly what a chain ending in BT.1886 does.

The default working space is DaVinci Wide Gamut with DaVinci Intermediate, the space
Resolve's own colour-managed projects grade in, so a grade here behaves as it does
there. Blackmagic publishes its primaries and curve in the DaVinci Wide Gamut
Intermediate white paper, and OCIO's ACES 2.0 built-in configuration carries it as
`DaVinci Intermediate WideGamut`. A new chain is an input conversion to it, a serial
corrector, and an output conversion to Rec.709-A, and a new serial node's contrast pivot is 0.435,
Resolve's default. ACEScct (ACES AP1 with the ACEScct curve, Academy S-2016-001) is
still offered as an override. A chain with no conversion before its first corrector
still grades in ACEScct, as it always has, so older grades do not move. One thing is
not Resolve's: the tone mapping to the display is ACES 2.0's output transform, because
DaVinci's own DRT is not published. The same grade in the same working space can still
look a little different from Resolve's in contrast, highlight roll-off and saturation
near the edge of the gamut.

The colour page offers only what is used. Camera choices are Sony S-Log3 with
S-Gamut3.Cine and with S-Gamut3: the curve (Sony's S-Log3 constants, 420/1023 at 18 %
grey and 95/1023 black) and the primaries are Sony's own from its Technical Summary for
S-Gamut3.Cine/S-Log3 and S-Gamut3/S-Log3, as carried by OCIO's configuration. Graphics,
titles and phone video are recognised from their files' tags and need no choice.
BT.1886, sRGB, DaVinci Wide Gamut linear, ACES linear and ARRI LogC4 stay in the core, so older
projects and agents still read and keep them, but are not offered; a node or source
already set to one shows it rather than going blank.

## Every control from a published reference (schema 18)

The serial corrector's controls are each defined by a published reference, so that a
number means here what it means in the tools a colourist already knows. In the order
`serial_correct` applies them:

| Control | Applied to | Definition | Reference |
|---|---|---|---|
| Exposure | scene-linear AP1 | multiply by 2^stops | ACES exposure; Nuke Exposure |
| Temperature, Tint | scene-linear AP1 | von Kries adaptation in CAT02 space, complete, from the named light to 6500 K on the Planckian locus | CAT02, CIE 159:2004 (CIECAM02); Planckian locus by Krystek (1985); tint scale and direction of Adobe's DNG SDK and Lightroom (3000 units to one Duv, positive magenta); AP1 to XYZ from Academy S-2014-004 |
| Contrast, Pivot | working-space log values | `(v - pivot) * contrast + pivot` | OCIO `GradingPrimaryTransform` log style; Resolve primaries |
| Offset | working-space log values | `v + offset` | ASC CDL v1.2 offset |
| Gamma | working-space log values | `v ^ (1 / gamma)`, black and white held | Nuke Grade gamma |
| Lift, Gamma, Gain, Offset wheels | working-space log values | lift `v + (1 - v) * l`, gain `v * g`, offset `v + o` | Nuke Grade lift and gain; ASC CDL slope and offset |
| Saturation | working-space log values | `luma + (v - luma) * s`, luma by Rec. 709 weights | ASC CDL v1.2 saturation (ITU-R BT.709 luma) |
| Curves | working-space log values | monotone piecewise cubic through the points | Fritsch and Butland (1984) |

Temperature and tint read as Lightroom's and Camera Raw's do: they name the light the
shot is corrected from, so a lower temperature makes the picture cooler and a positive
tint makes it more magenta, and 6500 K with no tint changes nothing. The locus is good to
about 1e-4 in uv from 1000 K to 15000 K: D65 lands within 1e-4 of CIE 15's chromaticity,
and Illuminant A within 5e-4. `white_balance.rs` holds the same constants for the parts
of the core that reason about white balance without the worker, and the two are tested
against the same CIE values.

What is not a published standard is said so. How a wheel's position becomes a change in
red, green and blue (strength on the cosine of the hue against each channel's angle,
lift and offset at a quarter of the strength) is this app's mapping, as every grading
tool's is its own. The contrast is linear about the pivot, with no soft clip at the
ends, as OCIO's is; Resolve's default S-curve contrast is not published.

Version 18 replaced the old balance, which was gains in stops on the AP1 channels and
named after no standard. A grade made with it keeps its white: the migration finds the
temperature and tint that make the same colour neutral, and moves exposure to keep that
colour's level. Saturated colours can move a little, because a gain on AP1's channels and
an adaptation in CAT02 space are different matrices. Saturation moved from linear light
with AP1's luminance weights to the CDL's definition, so a grade with saturation away
from 1 looks a little different after the change; the stored value is kept.

## Laid out as Lumetri, on OpenColorIO's grading transforms (schema 19)

The corrector is laid out as Premiere's Lumetri Color panel, with its section and
control names, and is applied top down in the order Adobe documents for it: Basic
Correction, then Curves, then Color Wheels. Adobe does not publish how its Highlights,
Shadows, Whites, Blacks or curves compute, so the controls Lumetri has that the corrector
lacked are OpenColorIO's grading transforms, which are open, documented and the
library's own code, in their log style on ACEScct values (the encoding that style is
made for), whatever the working space:

| Section | Control | Definition |
|---|---|---|
| Basic Correction | Temperature, Tint | CAT02, as above |
| | Exposure, Contrast, Pivot | as above |
| | Highlights, Shadows, Whites, Blacks | `GradingToneTransform` ranges of the same names; -100 to 100 spans the 0.2 to 1.8 OpenColorIO allows |
| | Saturation | ASC CDL v1.2, as above |
| Curves | RGB Curves | as above, on the working space's values |
| | Hue vs Sat, Hue vs Hue, Hue vs Luma, Luma vs Sat, Sat vs Sat | `GradingHueCurveTransform` curves of the same names |
| Color Wheels | Shadows, Midtones, Highlights | `GradingToneTransform` ranges, per channel, with the slider as the range's master |
| | Log primaries | Offset, Gamma and the Lift, Gamma, Gain and Offset wheels, as above |

On a grey scale from S-Log3 these behave as Lumetri's do: Highlights move the upper
half and leave the shadows, Shadows the reverse, Whites only the top and Blacks only the
bottom, with grey moved by less than a tenth of a stop by any of them.

Two things are this app's own and are said so. A wheel's colour becomes gains on red,
green and blue about 1 by the cosine of each channel's angle from its hue, at most 0.8,
OpenColorIO's limit. And around the hue circle OpenColorIO's spline overshoots across a
long stretch between points, so a bend at red would reach into green and blue: where
two neighbouring points both change nothing, neutral points every sixth of a turn are
added before the curve is handed over, so a stretch drawn flat stays flat. A first
point added to a hue curve brings neutral anchors either side, as Lumetri adds them.

The log primaries (offset, gamma and the four wheels) moved from before saturation to
after the curves and the range wheels, so a grade from schema 18 that used them together
with saturation or curves can look a little different; no setting was lost.

## Lumetri's Creative section (schema 20)

Creative comes after Basic Correction and before Curves, as Lumetri orders it, and the
look moved there with it: a look used to be applied after everything else in the
corrector, so a grade from schema 19 that used a look together with curves or wheels can
look a little different. Adobe publishes none of Creative's maths, so every control is
built from parts already here, and named for what it is:

| Control | Built from |
|---|---|
| Look, Intensity | The LUT, blended with the picture before it in the LUT's own output encoding, 0 to 100% |
| Faded Film | The black end of a master curve raised while 18% grey and the top half are held, the way a fade is made by hand: the RGB curves' monotone cubic on ACEScct values, through (0, f), (0.414, 0.414), (0.707, 0.707) and (1, 1), with f up to 0.25. At 100 it lifts black to about 12% of the Rec.709-A signal |
| Vibrance | An OpenColorIO Sat vs Sat curve, s to s(1 + v(1 - s)): muted colours move more than saturated ones. Lumetri's also protects skin; this does not |
| Saturation | ASC CDL v1.2, as in Basic Correction |
| Shadow Tint, Highlight Tint | OpenColorIO's shadows and highlights tone ranges per channel, as the range wheels |
| Tint Balance | Weighs the two tints against each other: positive fades the shadows' tint, negative the highlights' |

Sharpen is not here. It needs the pixels around each pixel, so it cannot be part of a
per-colour table; it belongs with the effects that work over the picture.

The parameter rows' sliders stop growing at `size.paramSlider` and the rows sit in the
middle of a wide panel, so a slider in a wide inspector is not a long reach.

## A LUT is a node, and Creative folds away (schema 21)

A creative LUT is a `look` node of its own, as a look is a node in a grading tool's node
graph: it can sit anywhere in the chain, be switched off on its own, and be blended in by
its intensity. Added from the node menu it reads as the space the chain is in where it is
put, until told otherwise. The corrector no longer carries one.

The rest of the Creative section is folded away. Vibrance is removed: what made it
Lumetri's, keeping skin tones, was not part of it. Shadow and highlight tints were the
same OpenColorIO tone ranges as the shadows and highlights wheels, so they are those
wheels; the second saturation was the first one again. Faded film stays, as the last of
Tone. The corrector is three tabs, Basic, Curves and Wheels, top down in the order it
applies them.

## DaVinci's unmanaged model replaces color management (schema 23)

Everything above about ACES, working spaces a tool converts into, LUTs with declared
spaces and a delivery appended to the chain is superseded. It described a color-managed
pipeline, and it decided the same things in several places: a clip's input in four, the
working space by whichever conversion came last, the output on the sequence and again in
a node. It is replaced by the model of an unmanaged DaVinci Resolve project (DaVinci
YRGB), which is how the grades this is built for are made:

- The numbers a file decodes to go through the clip's nodes in order. What leaves the
  last node goes in the file, tagged 1-1-1. Nothing else converts anything.
- A color space transform names a color space and a gamma on each side, as Resolve's
  does, and converts between them. A color space is a gamut and a gamma is a curve; the
  interface never offers them as one choice.
- A LUT node is a file and an intensity. It maps what reaches it. Feeding it what it
  was made for is done by the node before it, a transform to Cineon Film Log ahead of a
  film print LUT for example.
- A corrector works on the numbers as they arrive. Exposure and white balance are
  defined on light, so those two go by what the numbers are: the color space and gamma
  of the last color space transform they came through, or the sequence's timeline color
  space before any. One sequence-wide setting could not be right for a camera clip
  graded in DaVinci Wide Gamut and a phone clip graded in Rec.709 on the same timeline,
  so the setting has no control in the interface; the chain says it.
- A clip is laid in with CST IN and CST OUT already in place, by the edit that puts it
  on the timeline, so it plays converted before anybody opens the color page and an
  agent that grades edits a chain rather than having to know to build one. A Sony
  S-Log3 clip, known from its camera's metadata as the file was probed, goes into
  DaVinci Wide Gamut / Intermediate and out to Rec.709 / Rec.709-A with its highlights
  rolled off. A clip that says nothing about itself (a phone clip, a graphic) is taken
  as Rec.709 / Rec.709-A on both sides of both, so its transforms change nothing and it
  is graded where it already is.
- A node that converts a space to itself, or a look with no file, costs nothing: it is
  passed over when a table is baked and when a cut is copied rather than encoded, so
  footage nobody has graded renders exactly as it did before it was laid in with
  transforms. For the same reason a sequence is only given a timeline color space when
  one of its clips carries a node that needs one, and a chain emptied on purpose stays
  empty.

The lists are short on purpose, and every definition is published:

| | | Source |
|---|---|---|
| Color space | Sony S-Gamut3.Cine, S-Gamut3 | Sony, Technical Summary for S-Gamut3.Cine/S-Log3 and S-Gamut3/S-Log3 |
| | DaVinci Wide Gamut | Blackmagic Design, DaVinci Wide Gamut Intermediate |
| | Rec.709 | ITU-R BT.709 |
| Gamma | Sony S-Log3 | the same Sony summary |
| | DaVinci Intermediate | the same Blackmagic paper |
| | Cineon Film Log | Kodak's Cineon: code 685 white, 95 black, 300 codes a decade |
| | Rec.709-A | a gamma of 1.961, how macOS shows Rec.709 video |
| | Gamma 2.4 | ITU-R BT.1886 |
| | sRGB | IEC 61966-2-1 |

All four color spaces share a D65 white, so a transform between two is one matrix
(SMPTE RP 177) with no adaptation. S-Log3 puts 18% grey at 420/1023 and DaVinci
Intermediate at 0.336043, as their papers say, and the Sony to DaVinci Wide Gamut /
Intermediate transform agrees with OpenColorIO's own to within 0.00001. OpenColorIO is
still used, with an empty configuration, for its grading tools and to read LUT files; it
manages no color.

Tone mapping is None or DaVinci. Blackmagic does not publish DaVinci Resolve's tone
mapping, so it was measured: a Resolve render of an S-Log3 shot through its own color
space transform (DaVinci Wide Gamut / Intermediate to Rec.709 / Rec.709-A, tone mapping
DaVinci, adaptation 9) against the light of the same shot. A hyperbola,
`out = b * in / (in + a)` with `a = 1.15` and `b = (max + a) / max`, where `max` is the
most light the input's gamma can hold, fits it to within three levels in 255 on each
channel from about a stop over middle grey to six over, which is what that shot held.
Reinhard's extended curve with middle grey held, tried first, was ten levels out through
the middle. It acts only where the output's gamma holds less light than the input's, so it is on for
every new transform, as it is on a new one in Resolve, and does nothing on the way into
DaVinci Intermediate or between two encodings of Rec.709. Two things are not matched:
Resolve's adaptation and custom maximum controls,
and its Saturation Compression gamut mapping; and the curve below a stop over grey is
the same hyperbola, unmeasured.

The player's picture is graded by a Core Image filter on the frames the system has
already turned into light, so the filter is given the color space a table's numbers are
in to turn them back. The system's `kCGColorSpaceITUR_709` measures a gamma of about
2.39 through that filter, where the system shows Rec.709 video with 1.961, so a table
was handed values that were not the file's and a graded picture showed about 13 levels
in 255 brighter than its export through the middle of an S-Log3 shot. The filter now
uses a calibrated Rec.709 space with a gamma of 1.961, which measures 1.95.

A still is the one place something is done after the last node: an image file is read as
sRGB where video on a Mac is read with a gamma of 1.961, so a still is re-encoded to
look as the video does there.

Compositing, titles and keys now work on the numbers that leave the nodes rather than
in scene-linear light, as FFmpeg's graph already did for every eight bit delivery.

## Nodes with pictures, and Resolve's keys

A node is drawn as DaVinci Resolve draws one: its name, a picture of the clip after that
node, and its number and kind underneath. The picture is the node; it has no box of its
own. The selected node's picture is outlined and a node switched off is dimmed and says
nothing more.

A node's picture costs little because nothing new is decoded for it. The scopes already
read the frame at rest back small (512 by 256), and the worker kept running for drafts
makes a table for any chain in a few milliseconds, so the picture after node N is every
fourth sample of that frame through a table for the nodes up to N. They are redrawn when
the playhead or the grade has rested for a fifth of a second, not while playing or while
a control is being dragged, and only where the clip is the whole picture at that frame.
A canvas is sRGB, so the numbers are re-encoded as a still's are.

The colour page takes Resolve's own keys for nodes: Option-S adds a serial node after
the selected one, Shift-S adds one before it, Command-D switches the selected node on or
off, and Delete removes it.

## One small picture through a clip's nodes: scopes, node pictures, shot thumbnails

The scopes, a node's picture and a shot's thumbnail are one thing: a small picture of a
clip as its file decodes, taken through a table for some of its nodes. They differ only
in where the small picture comes from and whether the result is counted or drawn, so
that part is one module in the shell (`pictures.rs`) and the three cannot disagree about
what a clip looks like.

- The scopes read the frame the player has already decoded, through the table the
  picture is wearing: what is on screen. An `AVPlayerItemVideoOutput` hands the frame
  back at 512 by 256 after the item's video composition and before the layer's colour
  table. Measured on a 4K camera file it is there about 20 milliseconds after a seek and
  its values are the file's own to within a level, where reading the file again with
  FFmpeg took 1.2 to 1.65 seconds on a long-GOP 100 frame a second clip. So the scopes
  follow the playhead while it is dragged and the picture while it plays, about twelve
  times a second. A frame says which frame it is, and one from before a seek that is
  still landing is not measured; the page asks again.
- A node's picture is the same frame, every fourth sample, through a table for the
  nodes up to that node. The file is read again only when the player is not on the frame.
- A shot's thumbnail is the frame of its media's bin filmstrip nearest where the shot
  starts, cut back out of the strip's JPEG, through the table for the whole chain, so the
  strip under the viewer shows each shot as graded.

On the colour page each is a hook that asks at the right moment and holds the answer
(`live.ts`), and what is drawn is one canvas component (`Picture.tsx`).

## How the colour page is put together

The page is in layers, each usable without the one above it:

- `chain.ts`: every change that can be made to a clip's list of nodes, as plain
  functions, a list in and a list out (insert, move, remove, replace, copy, what the
  numbers are at a place, a new pass-through transform). Nothing about the page, the
  store or the shell, and tested by itself. A preset, or anything else that builds or
  edits a grade, is written with these; an agent reaches the same edit through
  `clip.set_color_nodes`.
- `grade.ts`: what a node is made with, the lists of color spaces and gammas, and the
  nodes a clip starts with.
- `useChain.ts`: a clip's chain as the page works on it: the selected node, and each
  change written to the document, with the draft shown while a control is dragged.
- `live.ts`: what is read back from the picture.
- `NodeGraph.tsx`, `NodeInspector.tsx`, `ShotStrip.tsx`, `Picture.tsx`: what is drawn.
  They call the chain; none of them edits a grade itself.
- `ColorWorkspace.tsx`: which shot is being graded and where the parts sit.
