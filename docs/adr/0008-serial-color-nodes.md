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
