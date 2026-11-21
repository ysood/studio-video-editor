//! One clip's picture, from the file to something ready to be overlaid.
//!
//! The chain is ordered, and the order is the point: a key cuts into an alpha channel
//! that has to exist by then, lettering goes on after the key so it is not keyed, and a
//! grade runs before the turn so it works on a square picture. `effects` says where
//! each effect sits in that order.

use crate::effect::{Effect, EffectKind, MaskShape, SourceSpace, Tone};
use crate::model::{units, Milli, Transform, MILLI};
use crate::time::Rational;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use super::graph::*;

/// The filters that move a keyframed clip's picture, frame by frame.
///
/// The fitted picture is centred on a transparent frame the size of the sequence's
/// and a margin, and `perspective` is told, for every frame, where the four corners of
/// that frame go. Scaling about the anchor, turning, and moving are together one
/// affine map, so four corners say all of it, and nothing changes size on the way,
/// which a filter graph cannot do part way along. The arithmetic is
/// `compositing::Placement`'s, written as expressions rather than numbers:
/// scale and turn about the anchor, then put the anchor where the position says.
///
/// Opacity cannot be animated by the filter that sets a still clip's, which takes one
/// number, so a changing one multiplies the alpha a pixel at a time. It is slower, and
/// only done for a clip whose opacity really does change.
pub(crate) fn motion(piece: &Piece<'_>, w: u32, h: u32) -> Vec<String> {
    let keys = &piece.clip.keyframes;
    if keys.is_empty() {
        return Vec::new();
    }
    let (wide, tall) = (
        f64::from(w + 2 * MOTION_MARGIN),
        f64::from(h + 2 * MOTION_MARGIN),
    );
    let (cx, cy) = (wide / 2.0, tall / 2.0);
    // `on` counts the frames perspective has put out, from one.
    let frame = format!("(on-1+{})", piece.into);
    let track = |value: fn(&Transform) -> f64| over_time(keys, &frame, |k| value(&k.transform));
    let (px, py) = (track(|t| t.position_px().0), track(|t| t.position_px().1));
    let (ax, ay) = (track(|t| t.anchor_px().0), track(|t| t.anchor_px().1));
    let (sx, sy) = (track(|t| t.scale_factor().0), track(|t| t.scale_factor().1));
    let turn = track(|t| t.rotation_radians());
    let corner = |x: f64, y: f64| {
        let across = format!("{sx}*({:.3}-{ax})", x - cx);
        let down = format!("{sy}*({:.3}-{ay})", y - cy);
        (
            format!("{cx:.3}+{px}+{across}*cos({turn})-{down}*sin({turn})"),
            format!("{cy:.3}+{py}+{across}*sin({turn})+{down}*cos({turn})"),
        )
    };
    let corners = [
        corner(0.0, 0.0),
        corner(wide, 0.0),
        corner(0.0, tall),
        corner(wide, tall),
    ];
    let mut places = String::new();
    for (index, (x, y)) in corners.iter().enumerate() {
        let _ = write!(
            places,
            "x{index}={}:y{index}={}:",
            filter_value(x),
            filter_value(y)
        );
    }
    let mut out = vec![
        format!("pad=w={wide}:h={tall}:x=(ow-iw)/2:y=(oh-ih)/2:color=black@0"),
        format!("perspective={places}sense=destination:eval=frame:interpolation=cubic"),
    ];
    // `geq` counts its frames from nought.
    let frame = format!("(N+{})", piece.into);
    let opacity = over_time(keys, &frame, |k| k.transform.opacity_factor());
    if opacity.starts_with("if(") {
        out.push(format!(
            "geq=lum={p}:cb={p}:cr={p}:a={a}",
            p = filter_value("p(X,Y)"),
            a = filter_value(&format!("alpha(X,Y)*{opacity}"))
        ));
    } else if opacity != "1.000000" {
        out.push(format!("colorchannelmixer=aa={opacity}"));
    }
    out
}

pub(crate) fn retime(
    chain: &mut Vec<String>,
    piece: &Piece<'_>,
    still: bool,
    fps: &str,
    rate: Rational,
) {
    let clip = piece.clip;
    // A still is one frame held for as long as it is asked for; it has no speed.
    if clip.ramp != 0 && !still {
        // A speed that changes across the clip. Each frame of the media is put at
        // the moment of the timeline it is due, which is the clip's own rule for what
        // is showing when (`Clip::source_frame_at`) turned round: a share `v` of the
        // media has been covered after a share `u` of the clip where v = u + r(u² - u),
        // so u = (sqrt(q² + 4rv) - q) / 2r with q = 1 - r. The frame rate conform that
        // follows then picks, for every frame of the timeline, the frame of media
        // that had been reached by then.
        let r = units(clip.ramp);
        let q = 1.0 - r;
        let covered =
            rate.frames_to_seconds(clip.source_frame_at(piece.into) - clip.source.source_start());
        let whole = rate.frames_to_seconds(clip.source_duration().max(1));
        let length = rate.frames_to_seconds(clip.duration);
        let before = rate.frames_to_seconds(piece.into);
        chain.push(format!(
            "setpts=((sqrt({qq:.9}+{four_r:.9}*((PTS-STARTPTS)*TB+{covered:.6})/{whole:.6})-{q:.9})/{two_r:.9}*{length:.6}-{before:.6})/TB",
            qq = q * q,
            four_r = 4.0 * r,
            two_r = 2.0 * r,
        ));
    } else if clip.speed != MILLI && !still {
        chain.push(format!(
            "setpts=(PTS-STARTPTS)*{:.6}",
            1.0 / units(clip.speed)
        ));
    }
    chain.push(format!("fps={fps}"));
    if (clip.speed != MILLI || clip.ramp != 0) && !still {
        // A retimed stretch reads its media rounded up to a whole frame, and slowed
        // down that one extra frame is several on the timeline: at a tenth of the
        // speed, ten. Cut to the length the clip has, so nothing of it runs on into the
        // gap or the clip after it.
        chain.push(format!("trim=end_frame={}", piece.length));
    }
}

/// Everything done to one stretch of picture, up to but not including the overlay.
///
/// The order is the order things have to happen in. Interlacing is undone before
/// anything resamples the lines. The retime comes before the frame rate conform, so
/// the conform sees the speed the clip will play at. Noise and shake are taken out at
/// the source size, before the fit throws detail away. Colour is graded before the
/// pixel format gains an alpha channel, which `eq` would not carry. The key comes once
/// there is an alpha channel to cut into, and before the rotate, so the corners the
/// rotate leaves transparent are not keyed a second time.
pub(crate) fn video_chain(
    graph: &mut String,
    piece: &Piece<'_>,
    still: bool,
    fps: &str,
    (w, h): (u32, u32),
    rate: Rational,
    table: Option<&(PathBuf, String)>,
) {
    let clip = piece.clip;
    // A clip with keyframes has no one transform. Its picture is left as fitted here
    // and moved a frame at a time further down, so the steps that scale, turn and
    // fade a still clip have nothing to do.
    let t = if clip.keyframes.is_empty() {
        clip.transform
    } else {
        Transform::IDENTITY
    };
    let mut chain: Vec<String> = Vec::new();

    if let Some(Effect::ColorSpace { from }) = clip.effect(EffectKind::ColorSpace) {
        // First of all: everything after this, the grade included, is meant for
        // Rec. 709 pictures and would be working on the wrong colours otherwise.
        chain.extend(to_rec709(*from));
    }
    if clip.effect(EffectKind::Deinterlace).is_some() {
        chain.push("yadif".into());
    }
    retime(&mut chain, piece, still, fps, rate);
    for effect in &clip.effects {
        match effect {
            Effect::Denoise { strength } => {
                let spatial = units(*strength) * 8.0;
                let temporal = spatial * 1.5;
                chain.push(format!(
                    "hqdn3d={spatial:.3}:{:.3}:{temporal:.3}:{:.3}",
                    spatial * 0.75,
                    temporal * 0.75
                ));
            }
            Effect::Stabilize => chain.push("deshake".into()),
            // Named rather than swept up, here and in the two matches below, so that a
            // new effect does not compile until somebody has decided where in the chain
            // it goes. A wildcard would store it, validate it, show it in the panel and
            // quietly never render it.
            Effect::Deinterlace
            | Effect::ColorSpace { .. }
            | Effect::Color { .. }
            | Effect::Curves { .. }
            | Effect::Lut { .. }
            | Effect::Blur { .. }
            | Effect::Sharpen { .. }
            | Effect::ChromaKey { .. }
            | Effect::Mask { .. }
            | Effect::Text { .. }
            | Effect::Pan { .. }
            | Effect::Loudness { .. } => {}
        }
    }
    // Fit to the frame first, exactly as before transforms existed, so an identity
    // transform draws the picture it always drew. The transform then works in that
    // fitted space, which makes it mean the same thing whatever the source size is.
    chain.push(format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease"
    ));
    let (sx, sy) = t.scale_factor();
    if sx != 1.0 || sy != 1.0 {
        // Even and never zero: 4:2:0 chroma is sampled in pairs.
        chain.push(format!(
            "scale=w='max(2\\,trunc(iw*{sx:.6}/2)*2)':h='max(2\\,trunc(ih*{sy:.6}/2)*2)'"
        ));
    }
    chain.push("setsar=1".into());
    // A clip that reads a table carries its colour and tone curve in it, worked out
    // in scene light the way a master is; done again here they would be done twice.
    let baked = table.is_some();
    for effect in &clip.effects {
        match effect {
            Effect::Color { .. } | Effect::Curves { .. } if baked => {}
            Effect::Color {
                brightness,
                contrast,
                saturation,
                gamma,
            } => chain.push(format!(
                "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                units(*brightness),
                units(*contrast),
                units(*saturation),
                units(*gamma)
            )),
            // The path was checked when the effect was set: absolute, and free of
            // every character that would end the option or the filter.
            Effect::Lut { path } => chain.push(format!("lut3d=file='{path}'")),
            Effect::Blur { radius } => chain.push(format!("gblur=sigma={:.3}", units(*radius))),
            Effect::Sharpen { amount } => {
                chain.push(format!("unsharp=5:5:{:.3}:5:5:0", units(*amount)))
            }
            Effect::Curves {
                shadows,
                midtones,
                highlights,
                red,
                green,
                blue,
            } => chain.push(tone_curve(
                Tone {
                    shadows: *shadows,
                    midtones: *midtones,
                    highlights: *highlights,
                },
                [*red, *green, *blue],
            )),
            Effect::Deinterlace
            | Effect::ColorSpace { .. }
            | Effect::Denoise { .. }
            | Effect::Stabilize
            | Effect::ChromaKey { .. }
            | Effect::Mask { .. }
            | Effect::Text { .. }
            | Effect::Pan { .. }
            | Effect::Loudness { .. } => {}
        }
    }
    if clip.keyframes.first().is_some_and(|k| k.color.is_some()) {
        // A colour that changes over the clip: the same filter a colour effect is,
        // with each number worked out again for every frame. Where a still grade
        // would have gone, so everything after it sees a graded picture either way.
        // `eq` counts its frames from nought.
        let frame = format!("(n+{})", piece.into);
        let grade = |pick: fn(crate::effect::Grade) -> Milli| {
            filter_value(&over_time(&clip.keyframes, &frame, |k| {
                units(pick(k.color.unwrap_or(crate::effect::Grade::NEUTRAL)))
            }))
        };
        chain.push(format!(
            "eq=brightness={}:contrast={}:saturation={}:gamma={}:eval=frame",
            grade(|g| g.brightness),
            grade(|g| g.contrast),
            grade(|g| g.saturation),
            grade(|g| g.gamma)
        ));
    }
    match table {
        // To RGB by the file's own matrix and range and at sixteen bits, because a
        // log picture squeezed into eight has lost what the grade is about to
        // stretch; with its alpha kept, since a picture with holes in it has to still
        // have them afterwards; through the table; and back to the video the rest of
        // the graph expects, as Rec. 709.
        Some((path, decoding)) => chain.push(format!(
            "scale={decoding},format=gbrap16le,lut3d=file='{}':interp=tetrahedral,\
             scale=out_color_matrix=bt709:out_range=tv",
            path.display()
        )),
        None => append_color_nodes(&mut chain, &clip.color_nodes),
    }
    chain.push("format=yuva420p".into());
    if let Some(Effect::ChromaKey {
        color,
        similarity,
        blend,
    }) = clip.effect(crate::effect::EffectKind::ChromaKey)
    {
        chain.push(format!(
            "chromakey=0x{:02X}{:02X}{:02X}:{:.3}:{:.3}",
            color.r,
            color.g,
            color.b,
            units(*similarity),
            units(*blend)
        ));
    }
    if let Some(effect) = clip.effect(EffectKind::Mask) {
        // After the key, on the same alpha channel, so what the key removed stays
        // removed and the mask takes away more.
        chain.push(mask(effect));
    }
    if let Some(effect) = clip.effect(crate::effect::EffectKind::Text) {
        // After the key, so lettering is not keyed, and before the turn and the
        // fades, so it turns and fades as part of the picture it is on.
        chain.push(draw_text(
            effect,
            f64::from(h) * sy,
            title_font().as_deref(),
        ));
    }
    chain.extend(motion(piece, w, h));
    if t.rotation != 0 {
        // rotw and roth grow the frame to hold the turned picture, and the corners it
        // leaves behind stay transparent, so the layers under this one still show.
        let rad = t.rotation_radians();
        chain.push(format!(
            "rotate={rad:.9}:ow=rotw({rad:.9}):oh=roth({rad:.9}):c=none"
        ));
    }
    if t.opacity != MILLI {
        chain.push(format!("colorchannelmixer=aa={:.6}", t.opacity_factor()));
    }
    // On the alpha channel, so a fade reveals what is under the clip rather than
    // passing through black on the way.
    let fades = piece.fades(false);
    if let Some(clock) = piece.clock(&fades, rate) {
        chain.push(format!("setpts={clock}"));
    }
    if fades.fade_in > 0 {
        chain.push(format!(
            "fade=t=in:st=0:d={}:alpha=1",
            seconds(rate, fades.fade_in)
        ));
    }
    if fades.fade_out > 0 {
        chain.push(format!(
            "fade=t=out:st={}:d={}:alpha=1",
            seconds(rate, fades.fade_out_from),
            seconds(rate, fades.fade_out)
        ));
    }
    // Rounded to a whole tick, because `setpts` cuts a fraction off rather than
    // rounding it: a start of twenty frames is 0.833333 seconds, a hair under twenty
    // ticks, and without this the clip was put on a frame early.
    chain.push(format!(
        "setpts=PTS-STARTPTS+round({}/TB)",
        seconds(rate, piece.at)
    ));
    graph.push_str(&chain.join(","));
}

/// The filters that bring a source recorded in another colour space to Rec. 709.
///
/// The standard dynamic range ones are a matrix and a transfer curve, which FFmpeg's
/// own `colorspace` does. It is told what the source is rather than left to read the
/// file's tags, because a file that needs this is very often one whose tags are
/// missing. High dynamic range has to be tone mapped as well, squeezed into the
/// range a Rec. 709 picture has, and that takes `zscale`, which not every build of
/// FFmpeg has: a build without it fails the render and says which filter is missing.
pub(crate) fn to_rec709(from: SourceSpace) -> Vec<String> {
    let standard = |space: &str| {
        vec![
            "format=yuv420p".to_string(),
            format!("colorspace=all=bt709:iall={space}"),
        ]
    };
    let high_range = |transfer: &str| {
        vec![
            // Told to the picture rather than to zscale: given as zscale's own
            // input options the same values are refused as having no path between
            // them, and the picture's bit depth is left as it was recorded.
            format!(
                "setparams=color_primaries=bt2020:color_trc={transfer}:colorspace=bt2020nc:range=tv"
            ),
            "zscale=t=linear:npl=100".to_string(),
            "format=gbrpf32le".to_string(),
            "zscale=p=bt709".to_string(),
            "tonemap=tonemap=hable:desat=0".to_string(),
            "zscale=t=bt709:m=bt709:r=tv".to_string(),
            "format=yuv420p".to_string(),
        ]
    };
    match from {
        SourceSpace::Rec601Ntsc => standard("bt601-6-525"),
        SourceSpace::Rec601Pal => standard("bt601-6-625"),
        SourceSpace::Rec2020 => standard("bt2020"),
        SourceSpace::Rec2020Hlg => high_range("arib-std-b67"),
        SourceSpace::Rec2020Pq => high_range("smpte2084"),
    }
}

pub(crate) fn append_color_nodes(chain: &mut Vec<String>, nodes: &[crate::color::ColorNode]) {
    for node in nodes.iter().filter(|n| n.enabled) {
        use crate::color::ColorOperation;
        match &node.operation {
            ColorOperation::Balance {
                shadows,
                midtones,
                highlights,
            } if [shadows, midtones, highlights]
                .iter()
                .any(|w| w.strength > 0) =>
            {
                // A wheel moves the matching tonal knot on each RGB curve.
                // Black and white remain anchored, as in the curve editor.
                let [shadows, midtones, highlights] =
                    [shadows, midtones, highlights].map(|wheel| wheel.channels());
                let channels = std::array::from_fn(|i| Tone {
                    shadows: shadows[i],
                    midtones: midtones[i],
                    highlights: highlights[i],
                });
                chain.push(tone_curve(Tone::default(), channels));
            }
            ColorOperation::Correction { grade } if *grade != crate::Grade::NEUTRAL => {
                chain.push(format!(
                    "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                    units(grade.brightness),
                    units(grade.contrast),
                    units(grade.saturation),
                    units(grade.gamma)
                ));
            }
            ColorOperation::Curves {
                master,
                red,
                green,
                blue,
            } if [master, red, green, blue].iter().any(|t| !t.is_flat()) => {
                // FFmpeg's all option supplies defaults for unspecified channels. A master
                // followed by independent RGB corrections needs two successive filters.
                if !master.is_flat() {
                    chain.push(tone_curve(*master, [Tone::default(); 3]));
                }
                if [red, green, blue].iter().any(|t| !t.is_flat()) {
                    chain.push(tone_curve(Tone::default(), [*red, *green, *blue]));
                }
            }
            ColorOperation::Lut { path } => chain.push(format!("lut3d=file='{path}'")),
            _ => {}
        }
    }
}

/// How far the far end of a tone control moves its part of the curve: a fifth of the
/// whole range, which is a strong move and still leaves the curve a curve.
pub(crate) const CURVE_REACH: f64 = 0.2;

/// A master curve through five points: black and white where they were, and the
/// quarter, half and three quarter points moved by the three controls.
///
/// The same curve again for each channel that has one of its own, which FFmpeg applies
/// after the master. A channel left flat is left out, so a curve with no channel moved
/// is the filter it always was.
pub(crate) fn tone_curve(master: Tone, channels: [Tone; 3]) -> String {
    let moved = |at: f64, by: Milli| (at + units(by) * CURVE_REACH).clamp(0.0, 1.0);
    let points = |tone: Tone| {
        filter_value(&format!(
            "0/0 0.25/{:.4} 0.5/{:.4} 0.75/{:.4} 1/1",
            moved(0.25, tone.shadows),
            moved(0.5, tone.midtones),
            moved(0.75, tone.highlights)
        ))
    };
    let mut options = vec![format!("all={}", points(master))];
    for (name, tone) in ["r", "g", "b"].into_iter().zip(channels) {
        if !tone.is_flat() {
            options.push(format!("{name}={}", points(tone)));
        }
    }
    format!("curves={}", options.join(":"))
}

/// The `geq` that multiplies a picture's alpha by a mask.
///
/// `d` is how far a pixel is from the centre of the shape, as a share of the way to
/// its edge: the larger of the two axes for a rectangle, the two together for an
/// ellipse. Inside the shape it is under one. The feather is the stretch of that, from
/// the edge inwards, over which the mask comes up from nothing.
pub(crate) fn mask(effect: &Effect) -> String {
    let Effect::Mask {
        shape,
        points,
        x,
        y,
        width,
        height,
        feather,
        invert,
    } = effect
    else {
        unreachable!("asked to cut a mask from an effect that is not one");
    };
    if *shape == MaskShape::Polygon {
        return polygon_mask(points, *invert);
    }
    let across = format!("abs(X-W*{:.4})/(W*{:.4})", units(*x), units(*width) / 2.0);
    let down = format!("abs(Y-H*{:.4})/(H*{:.4})", units(*y), units(*height) / 2.0);
    let d = match shape {
        MaskShape::Rectangle => format!("max({across},{down})"),
        MaskShape::Ellipse => format!("hypot({across},{down})"),
        MaskShape::Polygon => unreachable!("a polygon is cut from its points, above"),
    };
    let inside = if *feather == 0 {
        format!("lte({d},1)")
    } else {
        format!("clip((1-{d})/{:.4},0,1)", units(*feather))
    };
    let shown = if *invert {
        format!("(1-{inside})")
    } else {
        inside
    };
    // Every plane has to be named or `geq` makes it up from the others, so the
    // picture's own planes are passed through as they are.
    format!(
        "geq=lum={p}:cb={p}:cr={p}:a={a}",
        p = filter_value("p(X,Y)"),
        a = filter_value(&format!("alpha(X,Y)*{shown}"))
    )
}

/// The `geq` that keeps what is inside a polygon.
///
/// The even-odd rule: a pixel is inside when a line from it out to the left crosses the
/// outline an odd number of times. Each side contributes one when the pixel's row lies
/// between its two ends and the pixel is to the left of it there. A side that runs
/// along a row never counts, and is left out: its slope would be a division by nothing.
pub(crate) fn polygon_mask(points: &[crate::effect::Point], invert: bool) -> String {
    let mut crossings: Vec<String> = Vec::new();
    for (index, a) in points.iter().enumerate() {
        let b = points[(index + 1) % points.len()];
        if a.y == b.y {
            continue;
        }
        let (ax, ay, bx, by) = (units(a.x), units(a.y), units(b.x), units(b.y));
        crossings.push(format!(
            "abs(gt(H*{ay:.4},Y)-gt(H*{by:.4},Y))*lt(X,W*{ax:.4}+(Y-H*{ay:.4})*W*{:.4}/(H*{:.4}))",
            bx - ax,
            by - ay
        ));
    }
    let inside = if crossings.is_empty() {
        // Every point on one row: a line, which encloses nothing.
        "0".to_string()
    } else {
        format!("mod({},2)", crossings.join("+"))
    };
    let shown = if invert {
        format!("(1-{inside})")
    } else {
        inside
    };
    format!(
        "geq=lum={p}:cb={p}:cr={p}:a={a}",
        p = filter_value("p(X,Y)"),
        a = filter_value(&format!("alpha(X,Y)*{shown}"))
    )
}

/// The `drawtext` that puts a text effect on a picture.
///
/// Placed by expressions over the picture it is drawn on, whose size is not known
/// here: it is whatever the fit made of the source. Sized by a number and not an
/// expression, against `height`, the frame's height times the clip's own zoom, so a
/// title is the same size on every clip of a sequence whatever shape its media is and
/// grows when its clip does. `drawtext` does take an expression for a size, but with
/// some fonts (the system's Helvetica among them) it then fails to start at all.
pub(crate) fn draw_text(effect: &Effect, height: f64, font: Option<&Path>) -> String {
    let Effect::Text {
        text,
        size,
        color,
        x,
        y,
        plate,
        font: family,
    } = effect
    else {
        unreachable!("asked to draw an effect that is not text");
    };
    let mut options = Vec::new();
    if let Some(family) = family {
        // By name, and found by FFmpeg's own font matching among what is installed.
        // A hyphen in a font pattern starts a size, so one in a name is escaped for
        // the matcher before the whole is escaped for the filter.
        options.push(format!(
            "font={}",
            filter_value(&family.replace('-', "\\-"))
        ));
    } else if let Some(font) = font {
        options.push(format!(
            "fontfile={}",
            filter_value(&font.to_string_lossy())
        ));
    }
    options.push(format!("text={}", filter_value(text)));
    // Taken as written: without this `%{...}` in a title would be run as a function.
    options.push("expansion=none".into());
    let size = (height * units(*size)).round().max(1.0);
    options.push(format!("fontsize={size}"));
    options.push(format!(
        "fontcolor=0x{:02X}{:02X}{:02X}",
        color.r, color.g, color.b
    ));
    options.push(format!("x=(w-text_w)*{:.3}", units(*x)));
    options.push(format!("y=(h-text_h)*{:.3}", units(*y)));
    options.push(format!("line_spacing={}", (size * 0.2).round()));
    if *plate > 0 {
        let margin = (size * 0.3).round().max(1.0);
        options.push(format!(
            "box=1:boxcolor=0x000000@{:.3}:boxborderw={margin}",
            units(*plate)
        ));
    }
    format!("drawtext={}", options.join(":"))
}

/// A string as the value of a filter's option, so that the filter is handed exactly
/// these characters whatever they are.
///
/// A filter graph is read twice. The graph reads it first, taking `,` `;` `[` `]` as
/// its own and stripping one level of quotes and backslashes; the filter then reads
/// what is left, taking `:` as the end of an option and stripping another. So the
/// value is escaped for the filter, then that is escaped again for the graph. Every
/// character either reader gives a meaning to gets a backslash, rather than the whole
/// being quoted: inside quotes a quote cannot be written at all, and titles have
/// apostrophes in them.
pub(crate) fn filter_value(raw: &str) -> String {
    let once = backslashed(raw, &['\\', '\'', ':']);
    backslashed(&once, &['\\', '\'', ',', ';', '[', ']', ' ', '\n'])
}

pub(crate) fn backslashed(raw: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for c in raw.chars() {
        if special.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A font to draw text in: the one named by `STUDIO_FONT`, or the first of the
/// system's own plain sans serifs that is there. None leaves FFmpeg to find one,
/// which works only where it was built with a font configuration.
///
/// One font and not a choice of them, for now: a font named in the document has to be
/// on every machine that opens it, and that is a thing to solve on purpose (packaging
/// already collects media and could collect fonts) rather than by storing a path.
pub fn title_font() -> Option<PathBuf> {
    const KNOWN: &[&str] = &[
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "C:/Windows/Fonts/arial.ttf",
    ];
    std::env::var_os("STUDIO_FONT")
        .map(PathBuf::from)
        .into_iter()
        .chain(KNOWN.iter().map(PathBuf::from))
        .find(|font| font.is_file())
}
