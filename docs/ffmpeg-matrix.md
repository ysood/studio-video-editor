# FFmpeg feature matrix

Last verified: 2026-11-25

What FFmpeg can do, whether Studio does it, and whether an agent can reach it. "Agent"
means a tool in `crates/studio-agent`, callable through `studio_agent::call`. Kept in
step with the code: a row changes in the commit that changes what it describes.

Deliberately out of scope for now: `hflip` / `vflip` / `transpose`, `crop` / `pad`,
output resolution override, and other containers, audio-only and image-sequence output.

## Ingest and inspection

| FFmpeg capability | Implemented | Agent tool |
|---|---|---|
| `ffprobe` streams, format, duration, frame rate | Yes | `media.import`, `query.media` |
| Still-image and cover-art detection | Yes | implicit |
| Offline / replaced-file detection (fingerprint) | Yes | `query.media` (`offlineOnly`) |
| Audio peaks for the timeline waveform | Yes | None, on purpose: it is what the timeline draws with. What a caller would ask of a waveform is answered by `media.find_silence` and `media.measure_loudness` |
| Silence detection (`silencedetect`) | Yes | `media.find_silence` |
| Scene-cut detection (`select=gt(scene)`) | Yes | `media.find_cuts` |
| Black detection (`blackdetect`) | Yes | `media.find_black` |
| Loudness measurement (`loudnorm` analysis, EBU R128) | Yes | `media.measure_loudness` |
| Thumbnails and contact sheets of a clip (`fps`, `scale`, `tile`) | Yes. The bin's own tiles are drawn by the webview from the file and need no FFmpeg | `media.contact_sheet` |
| Proxy workflow: a 540 line H.264 copy made of a file, played by the viewer in its place, with every export still reading the original | Yes. Made one file at a time, on request, not on import | `media.make_proxy`, `media.set_proxy` |
| Encoding raw RGBA frames from a pipe to ProRes 4444 with alpha (`rawvideo`, `prores_ks`), for the movie a 3D layer is baked to (ADR-0011) | Yes. The app's webview draws the frames; a caller with no window starts it as a bake-only worker (`studio-app --bake`) | None, on purpose: the window bakes what the document needs by itself, and an export from `studio-mcp` bakes what is missing first. An agent changes the scene (`scene.set_script`, `scene.set_nodes`) and the bake follows |

The four analysis tools take a **clip** and answer in **timeline frames**, mapped
through the clip's position and speed, so an answer can be acted on as it stands.

## The render graph

| FFmpeg feature | Implemented | Agent tool |
|---|---|---|
| Canvas, silent bed, frame-rate conform, fit to frame | Yes | implicit |
| Position, scale, rotation, anchor, opacity (`scale`, `rotate`, `colorchannelmixer`, `overlay`) | Yes | `clip.set_transform` |
| Placement, trim, seek, stacking, enable/disable | Yes | `timeline.*`, `track.*`, `clip.set_enabled` |
| Speed / retime (`setpts`, chained `atempo`, pitch kept) | Yes | `clip.set_speed` |
| Fade in / out, picture on alpha (`fade`), sound (`afade`) | Yes | `clip.set_fade` |
| Level (`volume`) | Yes | `clip.set_gain` |
| Balance (`pan`) | Yes | `clip.set_effect` (`pan`) |
| Loudness normalisation (`loudnorm`) | Yes | `clip.set_effect` (`loudness`) |
| Colour: brightness, contrast, saturation, gamma (`eq`) | Yes | `clip.set_effect` (`color`) |
| Serial color nodes (ordered correction, tonal color balance, master/RGB curves and LUT) | Yes, including bypass and repeated operations | `clip.set_color_nodes` |
| Color nodes on DaVinci Resolve's unmanaged model: color space transforms (Sony S-Gamut3 and S-Gamut3.Cine, DaVinci Wide Gamut, Rec.709; S-Log3, DaVinci Intermediate, Cineon Film Log, Rec.709-A, Gamma 2.4, sRGB), correctors, curves and LUT nodes, with 10-bit ProRes output | Yes, the color worker and FFmpeg. Each clip's colour is worked out once as a 33 point table and read by `lut3d`, so H.264, H.265, stills and previews are drawn by FFmpeg at its own speed (about 15 frames a second from 4K 10 bit, against one). A ProRes master is still drawn frame by frame in float, to keep its 10 bits (ADR-0008) | `sequence.set_color`, `media.set_input_profile`, `clip.set_color_nodes`, `export.still`, `export.render` |
| Lookup table (`lut3d`) | Yes | `clip.set_effect` (`lut`) |
| Blur (`gblur`), sharpen (`unsharp`) | Yes | `clip.set_effect` (`blur`, `sharpen`) |
| Denoise (`hqdn3d`), deinterlace (`yadif`), stabilise (`deshake`) | Yes | `clip.set_effect` |
| Chroma key (`chromakey`) | Yes | `clip.set_effect` (`chromaKey`) |
| Cross dissolve between adjacent clips, picture and sound | Yes: the outgoing clip is held on under the incoming one's alpha fade, which needs no `xfade`. Centred on the cut, or starting or ending on it | `clip.set_transition` |
| Transitions between adjacent clips (`xfade`): dip to black, dip to white, wipe and push in four directions, iris | Yes: each side is drawn on a frame of its own and the two run through `xfade`; the sound is cross faded (`afade`). Twelve of the fifty or so `xfade` has: adding one is a variant of `TransitionKind`. The previews approximate them while playing and the paused frame is the render's (ADR-0007). A blend mode on the later clip is not applied during the transition. The frame server that draws a ProRes master of a managed sequence draws every kind as a dissolve | `clip.set_transition` |
| Titles, captions and lower thirds on a clip (`drawtext`) | Yes: words, size, position, colour, a plate behind, and any installed font by family (`font`), found by FFmpeg's own font matching. One weight a family: no bold or italic yet | `clip.set_effect` (`text`) |
| Subtitle files (.srt, .vtt, .ass) burned into the picture (`subtitles`) or carried as a track (`mov_text`), following a range | Yes. Subtitles are not edited in Studio: the file is made elsewhere | `export.render` (`subtitles`) |
| Speed ramp: a clip that starts slower and ends faster than its speed, or the reverse, over the same media and the same length (`setpts` with the ramp inverted; the sound retimed a quarter second at a time with `atempo`) | Yes, one steady lean across the clip. Drawn speed curves with several points: No. The native viewer plays a ramped clip at its average speed | `clip.set_ramp` |
| Blend modes (`blend`): multiply, screen, overlay, soft light, add, darken, lighten, difference | Yes, through the clip's alpha, so opacity, keys, masks and fades still apply | `clip.set_blend` |
| Masks: rectangle or ellipse, feathered; or drawn point by point with straight sides; inverted (`geq` on the alpha; a hard-edged rectangle is cut with `drawbox` instead, which costs nothing a frame) | Yes. Points are placed by clicking on the picture or by number, and are marked on it; sides are straight. The viewer marks the points; the cut shows when it is paused, and in the export | `clip.set_effect` (`mask`) |
| Keyframed transform: position, size, rotation, anchor and opacity changing over a clip (`perspective` with per-frame expressions; `geq` for a changing opacity) | Yes, each leg at a steady rate or eased (smooth in and out). Colour (brightness, contrast, saturation, gamma) can be keyed too, through `eq` evaluated per frame. The other effects take one number from FFmpeg and so have one value per clip. Speed that changes within a clip is its own row, below | `clip.set_keyframe`, `clip.remove_keyframes` |
| Tone curve: shadows, midtones and highlights, for all channels and for red, green and blue separately (`curves`) | Yes, through three points a channel | `clip.set_effect` (`curves`) |
| Colour-space conversion of a source to Rec. 709 (`colorspace`; `zscale` and `tonemap` for HLG and PQ) | Yes. HDR needs an FFmpeg built with zimg. Rec. 709 is the only output space | `clip.set_effect` (`colorSpace`) |

Sequences graded with color nodes play rendered review media. The following describes the legacy renderer.

Effects are applied in a fixed order (see `docs/schema.md`, "Effects"). While playing,
the native preview shows speed, fades and level but not picture effects. Paused, it
shows the frame under the playhead as the render draws it, effects, blend modes, masks,
titles and all, by rendering that one frame; `export.still` does the same for a caller
(ADR-0007).

## Encode, output and jobs

| FFmpeg feature | Implemented | Agent tool |
|---|---|---|
| H.264 + AAC MP4 (`libx264`) | Yes | `export.render` |
| H.265 + AAC MP4 (`libx265`, tagged `hvc1`) | Yes | `export.render` |
| ProRes 422 HQ and Proxy + PCM MOV (`prores_ks`) | Yes | `export.render` |
| Quality presets (CRF and preset; `-q:v` for hardware) | Yes: draft, standard, high | `export.render` (`quality`) |
| Hardware encode (`h264_videotoolbox`, `hevc_videotoolbox`) | Yes, macOS | `export.render` (`encoder`) |
| Range render (in and out) | Yes | `export.render` (`range`) |
| Title metadata, start timecode | Yes | `export.render` (`title`, `startTimecode`) |
| Single-frame export, PNG or JPEG | Yes | `export.still` |
| Progress, cancel, partial-output cleanup | Yes | `export.status`, `export.cancel` |
| Interchange: OpenTimelineIO, FCP7 XML, conform package | Yes | `export.interchange`, `export.package` |
| A video bitrate in place of a quality, with the peak capped (`-b:v`, `-maxrate`, `-bufsize`); audio bitrate; keyframe interval (`-g`) | Yes, H.264 and H.265 | `export.render` (`videoKbps`, `audioKbps`, `keyframeInterval`) |
| Stream copy of the stretch of a file a clip shows (`-c copy`) | Yes | `media.copy_range` |
| Smart render: a plain cut (one track, no gaps, untouched clips of one kind of footage) exported by copying its streams (`concat`, `-c copy`), with only the frames between an edit and the nearest keyframe encoded | Yes for H.264: copied stretches are bit for bit, and a cut wholly on keyframes encodes nothing. Other codecs are copied only when every edit is on a keyframe, and refused with the nearest keyframes otherwise. Sound is encoded once when any picture is. Also a choice in the export dialog | `export.copy` |

Keyframes, blend modes, masks and text do not travel to another editor: FCP7 XML
carries a keyframed clip where its first keyframe has it, and OTIO carries all four only
as `metadata.studio`, which another program will not act on. A cross dissolve travels in OTIO as a `Transition` (`SMPTE_Dissolve`) with the cut where it was put, and any other transition as a `Custom` one that another program will show as a dissolve or drop. FCP7 XML carries every transition as a `transitionitem` between its two clip items, with the cut where it was put and a cross fade on the sound; the kinds are written under Final Cut Pro 7's names for them (Cross Dissolve, Dip to Color Dissolve, Edge Wipe, Push Slide, Oval Iris), and a program that does not know one puts its own default on the same cut. Opening one of these in Premiere or Resolve is not yet checked. Speed travels in OTIO as a `LinearTimeWarp` and in FCP7 XML as Time Remap; level travels
in FCP7 XML as Audio Levels. Fades and effects travel only as `metadata.studio`.
