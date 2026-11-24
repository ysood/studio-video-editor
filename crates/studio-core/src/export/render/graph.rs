//! The shape of the filter graph: what is in the window, and how the layers stack.
//!
//! A black canvas and a silent bed set the length, each clip becomes a piece of a
//! track, and the pieces are overlaid in track order. What happens to one clip's
//! picture on the way is `video`'s, and to its sound `audio`'s; this decides what is
//! rendered at all and where each piece lands.

use super::managed::{self, ManagedFrames};
use super::{invalid, RenderError};
use crate::compositing::{Placement, Size};
use crate::effect::{Effect, EffectKind};
use crate::model::{units, BlendMode, Clip, MediaKind, Project, Sequence, TrackKind};
use crate::time::{Frame, Rational};
use std::fmt::Write;

use super::audio::audio_chain;
use super::common_args;
use super::settings::*;
use super::video::{retime, title_font, video_chain};

/// The part of the timeline being rendered.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window {
    pub(crate) start: Frame,
    pub(crate) end: Frame,
}

impl Window {
    pub(crate) fn len(self) -> Frame {
        self.end - self.start
    }
}

/// The stretch of one clip that falls inside the window.
pub(crate) struct Piece<'a> {
    pub(crate) clip: &'a Clip,
    /// Frames into the clip at which this stretch begins.
    pub(crate) into: Frame,
    /// Frames of timeline it lasts.
    pub(crate) length: Frame,
    /// Frames from the start of the output at which it begins.
    pub(crate) at: Frame,
    /// Frames at the end of the stretch that are past the clip's own end: the clip
    /// held on underneath the next one while that one dissolves in. Counted in
    /// `length`.
    pub(crate) held: Frame,
    /// Whether the clip's fade in is drawn by a transition filter over this stretch,
    /// and so is not also to be faded in on its alpha.
    pub(crate) wiped: bool,
}

/// What becomes of one stretch of picture once it is drawn.
enum Lay {
    /// Laid over everything under it, as most are.
    Stack,
    /// The earlier side of a transition: kept until the later side arrives.
    Out,
    /// The later side: the two are run through the transition and the result laid
    /// over what is under them.
    In {
        name: &'static str,
        /// The frames of the transition that fall inside the window.
        from: Frame,
        to: Frame,
        /// Frames from the start of the output at which the first of them lands.
        at: Frame,
    },
}

impl<'a> Piece<'a> {
    /// `hold` is how far past its own end the clip keeps playing, for the clip after
    /// it to dissolve in over.
    pub(crate) fn of(clip: &'a Clip, window: Window, hold: Frame) -> Option<Self> {
        Self::past(clip, window, hold, 0)
    }

    /// The same, leaving out the first `skip` frames of the clip: the ones a
    /// transition into it draws.
    pub(crate) fn past(clip: &'a Clip, window: Window, hold: Frame, skip: Frame) -> Option<Self> {
        let begin = (clip.start + skip).max(window.start);
        let end = (clip.end() + hold).min(window.end);
        (end > begin).then(|| Self {
            clip,
            into: begin - clip.start,
            length: end - begin,
            at: begin - window.start,
            held: (end - clip.end().max(begin)).max(0),
            wiped: false,
        })
    }

    /// Where in the media this stretch starts, and how much of the media it reads.
    pub(crate) fn source(&self) -> (Frame, Frame) {
        self.clip.source_span(self.into, self.length)
    }

    /// The fades of the clip that this stretch of it reaches, timed on the clip's own
    /// clock rather than the stretch's.
    ///
    /// A range that begins part way through a fade has to begin part way up it, so the
    /// fade is described as the clip has it (from frame 0 of the clip, to its tail) and
    /// [`Piece::clock`] says how far into the clip the first frame of the stretch is.
    /// Timing the fade against the stretch instead would start it again from nothing at
    /// the first frame, which for a still is the whole picture.
    pub(crate) fn fades(&self, sound: bool) -> Fades {
        let clip = self.clip;
        if self.held > 0 {
            // Dissolving out, under the clip that is dissolving in. The picture needs
            // nothing done to it: the next clip comes up over it and covers it. The
            // sound does, or the two would simply be added together, so it goes down
            // over the stretch it is held for while the next comes up. That takes the
            // place of the clip's own fade out, which was a fade to nothing at a point
            // where there is now something to go to.
            return Fades {
                fade_in: if self.into < clip.fade_in && !self.wiped {
                    clip.fade_in
                } else {
                    0
                },
                fade_out: if sound { self.held } else { 0 },
                fade_out_from: self.into + self.length - self.held,
            };
        }
        let fade_out_from = clip.duration - clip.fade_out;
        Fades {
            fade_in: if self.into < clip.fade_in && !self.wiped {
                clip.fade_in
            } else {
                0
            },
            fade_out: if clip.fade_out > 0 && self.into + self.length > fade_out_from {
                clip.fade_out
            } else {
                0
            },
            fade_out_from,
        }
    }

    /// The `setpts` that puts the first frame of this stretch where it is in the clip,
    /// which is what [`Piece::fades`] counts from, when there is a fade to time. The
    /// stretch is placed on the output's clock again straight after.
    pub(crate) fn clock(&self, fades: &Fades, rate: Rational) -> Option<String> {
        (self.into > 0 && (fades.fade_in > 0 || fades.fade_out > 0))
            .then(|| format!("PTS-STARTPTS+round({}/TB)", seconds(rate, self.into)))
    }
}

/// Fades on a clip's own clock: in frames from its first frame.
pub(crate) struct Fades {
    /// How long the fade in lasts, or zero if the stretch is past it.
    pub(crate) fade_in: Frame,
    /// How long the fade out lasts, or zero if the stretch ends before it.
    pub(crate) fade_out: Frame,
    /// The frame of the clip the fade out begins at.
    pub(crate) fade_out_from: Frame,
}

pub(crate) fn window_of(
    sequence: &Sequence,
    range: Option<FrameRange>,
) -> Result<Window, RenderError> {
    let total = sequence.duration();
    if total == 0 {
        return Err(RenderError::EmptyTimeline);
    }
    let Some(range) = range else {
        return Ok(Window {
            start: 0,
            end: total,
        });
    };
    if range.start < 0 || range.end <= range.start {
        return Err(invalid("the range has to end after it starts"));
    }
    if range.start >= total {
        return Err(invalid("the range starts after the end of the timeline"));
    }
    Ok(Window {
        start: range.start,
        // Past the last clip there is only black, and a caller asking for "to the
        // end" by a large number should get the end.
        end: range.end.min(total),
    })
}

/// How far past its own end a clip keeps playing, for the clip after it to come in
/// over: the length of that clip's transition.
///
/// Drawn in track order, the earlier clip is under the later one, and the later one
/// fades in on its alpha. So holding the earlier clip on for those frames is all a
/// cross dissolve of the picture takes: no filter of its own, and nothing in the
/// document overlaps. Where the earlier clip's media runs out first, its last frame
/// is what is held.
pub(crate) fn held_for(clip: &Clip, next: Option<&Clip>) -> Frame {
    next.filter(|n| n.transition_in.is_some() && n.start == clip.end())
        .map_or(0, |n| n.fade_in.max(0))
}

/// The `xfade` transition a clip comes in by, and the clip it comes from. None for a
/// cut, a plain fade and a cross dissolve, which are all drawn on the clip's alpha.
fn wipe_of<'a>(clip: &Clip, before: Option<&'a Clip>) -> Option<(&'a Clip, &'static str)> {
    let name = clip.transition_in?.kind.xfade()?;
    let before = before.filter(|b| b.end() == clip.start)?;
    (clip.fade_in > 0).then_some((before, name))
}

/// The inputs and the filter graph for the window, without an encoder.
pub(crate) struct Graph {
    pub(crate) managed: Option<ManagedFrames>,
    pub(crate) inputs: Vec<String>,
    pub(crate) filters: String,
    /// The label the finished picture is on.
    pub(crate) video: String,
    /// The labels of everything to be mixed, the silent bed first.
    pub(crate) audio: Vec<String>,
}

pub(crate) fn build(
    project: &Project,
    sequence: &Sequence,
    window: Window,
    with_audio: bool,
    review: bool,
    exact: bool,
) -> Result<Graph, RenderError> {
    let format = sequence.format;
    let rate = format.frame_rate;
    let length_s = seconds(rate, window.len());
    let fps = format!("{}/{}", rate.num, rate.den);
    let (w, h, sr) = (format.width, format.height, format.sample_rate);

    let mut inputs = strings(&["-f", "lavfi", "-i"]);
    inputs.push(format!("color=c=black:s={w}x{h}:r={fps}:d={length_s}"));
    let mut managed = sequence.timeline_color.map(|timeline| ManagedFrames {
        timeline,
        width: w,
        height: h,
        frames: window.len(),
        still: !with_audio,
        scope: None,
        font: title_font(),
        layers: Vec::new(),
        // A master that keeps more than eight bits is drawn by the frame server,
        // which works in float: the graph FFmpeg draws carries eight. Everything
        // looked at, and every delivery that is eight bits anyway, reads tables.
        piped: exact || managed::reference(),
        bakes: Vec::new(),
        encoding: if with_audio {
            managed::Encoding::Video
        } else {
            managed::Encoding::Still
        },
    });
    let piped = managed.as_ref().is_some_and(|frames| frames.piped);
    if piped {
        inputs = strings(&[
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb48le",
            "-video_size",
            &format!("{w}x{h}"),
            "-framerate",
            &fps,
            "-i",
            "pipe:0",
        ]);
    }
    let mut audio = Vec::new();
    let mut input = 1usize;
    if with_audio {
        inputs.extend(strings(&["-f", "lavfi", "-t", &length_s, "-i"]));
        inputs.push(format!("anullsrc=r={sr}:cl=stereo"));
        audio.push("1:a".to_string());
        input = 2;
    }

    let mut filters = String::new();
    let mut video = "0:v".to_string();
    // The earlier side of a transition, waiting for the later.
    let mut wiping: Option<String> = None;
    // Files several plain picture clips read. Those clips are fed from one decoder
    // between them where their stretches of the file meet, instead of one each:
    // fifteen cuts of the same two seconds are otherwise fifteen decoders holding
    // fifteen sets of frames.
    let shareable = shared_media(sequence, piped);
    let mut uses: Vec<Use> = Vec::new();

    for track in sequence.tracks.iter().filter(|t| t.enabled) {
        if track.kind == TrackKind::Audio && !with_audio {
            continue;
        }
        let playing: Vec<&Clip> = track.clips.iter().filter(|c| c.enabled).collect();
        // A transition that is not a dissolve is a filter over two whole frames, so
        // each side of it is drawn on a frame of its own. The frame server draws
        // every transition as a dissolve, and sound is cross faded whatever the kind.
        let wipes = track.kind == TrackKind::Video && !piped;
        for (index, clip) in playing.iter().copied().enumerate() {
            let next = playing.get(index + 1).copied();
            let before = index.checked_sub(1).map(|i| playing[i]);
            let wipe = wipe_of(clip, before).filter(|_| wipes);
            let wiped_out = wipes && next.is_some_and(|n| wipe_of(n, Some(clip)).is_some());
            let hold = if wiped_out { 0 } else { held_for(clip, next) };
            let mut jobs = Vec::new();
            if let Some((from, name)) = wipe {
                let length = clip.fade_in;
                let first = (window.start - clip.start).clamp(0, length);
                let last = (window.end - clip.start).clamp(0, length);
                if last > first {
                    // Both sides from the first frame of the transition, even when
                    // the window opens part way through it: the filter counts from
                    // the first frame it is given, and the frames before the window
                    // are cut off what it makes.
                    jobs.push((
                        Piece {
                            clip: from,
                            into: from.duration,
                            length,
                            at: 0,
                            held: length,
                            wiped: false,
                        },
                        Lay::Out,
                    ));
                    jobs.push((
                        Piece {
                            clip,
                            into: 0,
                            length,
                            at: 0,
                            held: 0,
                            wiped: true,
                        },
                        Lay::In {
                            name,
                            from: first,
                            to: last,
                            at: clip.start + first - window.start,
                        },
                    ));
                }
                jobs.extend(Piece::past(clip, window, hold, length).map(|p| (p, Lay::Stack)));
            } else {
                jobs.extend(Piece::of(clip, window, hold).map(|p| (p, Lay::Stack)));
            }
            for (piece, lay) in jobs {
                let clip = piece.clip;
                // A clip with no media is a layer that was not baked: it draws nothing.
                let Some(media) = project.media_for(&clip.source) else {
                    continue;
                };
                if !media.path.starts_with('/') {
                    return Err(RenderError::RelativePath(media.path.clone()));
                }
                let (mut source_start, mut source_length) = piece.source();
                let still = media.kind == MediaKind::Image;
                // A stretch held on wholly past the end of its media has nothing to read,
                // so it reads the last frame there is, and that is what is held.
                if let Some(total) = media.frames_at(rate).filter(|_| !still) {
                    if source_start >= total {
                        (source_start, source_length) = ((total - 1).max(0), 1);
                    }
                }
                let share = track.kind == TrackKind::Video
                    && matches!(lay, Lay::Stack)
                    && !still
                    && plain(clip)
                    && shareable.contains(&media.id)
                    && (source_start, source_length) == piece.source();
                // What this piece's labels are numbered by: its input, or for a piece
                // that has none of its own, a number no input will have.
                let id = if share {
                    SHARED_FROM + uses.len()
                } else {
                    input
                };
                let input_start = inputs.len();
                if share {
                    uses.push(Use {
                        path: media.path.clone(),
                        start: source_start,
                        length: source_length,
                        id,
                        frame_rate: media.video.as_ref().map(|v| v.frame_rate),
                    });
                } else if still {
                    inputs.extend(strings(&["-loop", "1", "-framerate", &fps]));
                    inputs.extend(strings(&["-t", &seconds(rate, piece.length), "-i"]));
                } else {
                    inputs.extend(strings(&["-ss", &seconds(rate, source_start)]));
                    inputs.extend(strings(&["-t", &seconds(rate, source_length), "-i"]));
                }
                if !share {
                    inputs.push(format!("file:{}", media.path));
                }

                if let Some(frames) = managed
                    .as_mut()
                    .filter(|_| piped && track.kind == TrackKind::Video)
                {
                    let mut decode = common_args();
                    decode.push("-noautorotate".into());
                    decode.extend(inputs.drain(input_start..));
                    let decoding = managed::decoding(media)?;
                    let mut filters = Vec::new();
                    if clip.effect(EffectKind::ColorSpace).is_some()
                        || clip.effect(EffectKind::Lut).is_some()
                    {
                        return Err(invalid(format!("{}: replace the legacy input conversion or LUT effect with a color space transform or LUT node", clip.name)));
                    }
                    if clip.effect(EffectKind::Deinterlace).is_some() {
                        filters.push("yadif".into());
                    }
                    retime(&mut filters, &piece, still, &fps, rate);
                    for effect in &clip.effects {
                        match effect {
                            Effect::Denoise { strength } => {
                                let spatial = units(*strength) * 8.0;
                                filters.push(format!(
                                    "hqdn3d={spatial:.3}:{:.3}:{:.3}:{:.3}",
                                    spatial * 0.75,
                                    spatial * 1.5,
                                    spatial * 1.125
                                ));
                            }
                            Effect::Stabilize => filters.push("deshake".into()),
                            _ => {}
                        }
                    }
                    let info = media.video.as_ref().expect("video track has video media");
                    let rotation = info.rotation.unwrap_or(0);
                    let swapped = rotation.rem_euclid(180) == 90;
                    let (fw, fh) = if swapped { (h, w) } else { (w, h) };
                    // Decode at the fitted size for review. The float compositor fits originals in linear light for masters.
                    let ratio = if review {
                        (f64::from(fw) / f64::from(info.width))
                            .min(f64::from(fh) / f64::from(info.height))
                            .min(1.0)
                    } else {
                        1.0
                    };
                    let dw = (f64::from(info.width) * ratio).round().max(1.0) as u32;
                    let dh = (f64::from(info.height) * ratio).round().max(1.0) as u32;
                    filters.push(format!("scale={dw}:{dh}:{decoding},format=gbrapf32le"));
                    decode.extend(strings(&[
                        "-map",
                        "0:V:0",
                        "-an",
                        "-vf",
                        &filters.join(","),
                        "-frames:v",
                        &piece.length.to_string(),
                        "-pix_fmt",
                        "gbrapf32le",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ]));
                    frames.layers.push(managed::Layer {
                        decode,
                        width: dw,
                        height: dh,
                        rotation,
                        at: piece.at,
                        into: piece.into,
                        length: piece.length,
                        held: piece.held,
                        clip: clip.clone(),
                    });
                    continue;
                }

                match track.kind {
                    TrackKind::Video => {
                        let fitted = format!("v{id}");
                        let stacked = format!("s{id}");
                        let chain_from = filters.len();
                        if share {
                            let _ = write!(filters, "[sh{id}]");
                        } else {
                            let _ = write!(filters, "[{input}:v]");
                        }
                        // In a managed sequence the clip's colour is one table, made from
                        // its nodes, and the graph only has to look it up.
                        let table = match managed.as_mut() {
                            Some(frames) => {
                                managed::bake_for(media, clip, frames.timeline, frames.encoding)?
                                    .map(|(bake, decoding)| {
                                        let path = bake.path.clone();
                                        if !frames.bakes.iter().any(|known| known.path == path) {
                                            frames.bakes.push(bake);
                                        }
                                        (path, decoding)
                                    })
                            }
                            None => None,
                        };
                        video_chain(
                            &mut filters,
                            &piece,
                            still,
                            &fps,
                            (w, h),
                            rate,
                            table.as_ref(),
                        );
                        if share {
                            // A stretch cut out of a longer stream ends where `trim`
                            // says, at a time `fps` reads as room for one frame more,
                            // and a cut would hold its last frame over the next clip's
                            // first. So the count is said again after it.
                            let paced = format!("fps={fps},");
                            if let Some(found) = filters[chain_from..].find(&paced) {
                                filters.insert_str(
                                    chain_from + found + paced.len(),
                                    &format!("trim=end_frame={},", piece.length),
                                );
                            }
                        }
                        let (x, y) = if clip.keyframes.is_empty() {
                            let (dx, dy) =
                                Placement::of(clip.transform, Size::of(w, h)).centre_offset();
                            (placed("W", "w", dx), placed("H", "h", dy))
                        } else {
                            // Already where it goes, on a frame of its own that is a
                            // margin larger than this one all round.
                            (format!("-{MOTION_MARGIN}"), format!("-{MOTION_MARGIN}"))
                        };
                        let _ = write!(filters, "[{fitted}];");
                        let on_frame = |filters: &mut String, out: &str| {
                            let _ = write!(
                            filters,
                            "color=c=black@0:s={w}x{h}:r={fps}:d={},format=yuva444p[wc{input}];\
                             [wc{input}][{fitted}]overlay=x={x}:y={y}:eval=init:\
                             eof_action=repeat:format=auto,format=yuva444p[{out}];",
                            seconds(rate, piece.length)
                        );
                        };
                        match lay {
                            Lay::Out => {
                                let label = format!("wo{input}");
                                on_frame(&mut filters, &label);
                                wiping = Some(label);
                                input += 1;
                                continue;
                            }
                            Lay::In { name, from, to, at } => {
                                on_frame(&mut filters, &format!("wi{input}"));
                                let out = wiping.take().expect("the earlier side is drawn first");
                                let _ = write!(
                                filters,
                                "[{out}][wi{input}]xfade=transition={name}:duration={}:offset=0,\
                                 trim=start_frame={from}:end_frame={to},\
                                 setpts=PTS-STARTPTS+round({}/TB)[wx{input}];\
                                 [{video}][wx{input}]overlay=eof_action=pass:format=auto[{stacked}];",
                                seconds(rate, piece.length),
                                seconds(rate, at),
                            );
                                video = stacked;
                                input += 1;
                                continue;
                            }
                            Lay::Stack => {}
                        }
                        match blend_name(clip.blend) {
                            // No pad: the picture is overlaid at its own size, so everywhere
                            // it does not cover, the layer underneath shows through.
                            None => {
                                let _ = write!(
                                    filters,
                                    "[{video}][{fitted}]overlay=x={x}:y={y}:eval=init:\
                                 eof_action=pass:format=auto[{stacked}];"
                                );
                            }
                            Some(mode) => blended(
                                &mut filters,
                                Layer {
                                    under: &video,
                                    over: &fitted,
                                    out: &stacked,
                                    n: id,
                                },
                                mode,
                                (&x, &y),
                                &format!("s={w}x{h}:r={fps}:d={length_s}"),
                            ),
                        }
                        video = stacked;
                    }
                    TrackKind::Audio => {
                        let label = format!("a{input}");
                        let _ = write!(filters, "[{input}:a]");
                        audio_chain(&mut filters, &piece, rate, sr, input);
                        let _ = write!(filters, "[{label}];");
                        audio.push(label);
                    }
                }
                if !share {
                    input += 1;
                }
            }
        }
    }
    filters.insert_str(0, &shared_inputs(&uses, rate, &mut inputs, &mut input));
    if !piped {
        cap_decoder_threads(&mut inputs);
    }

    Ok(Graph {
        managed,
        inputs,
        filters,
        video,
        audio,
    })
}

/// Labels of pieces fed from a shared decoder are numbered from here, well clear of
/// any input's own number.
const SHARED_FROM: usize = 100_000;

/// One piece's stretch of a file it shares a decoder for.
struct Use {
    path: String,
    start: Frame,
    length: Frame,
    id: usize,
    frame_rate: Option<Rational>,
}

/// Whether a clip plays its file as it was recorded: one frame for each frame, in
/// order. Only those can be cut out of a decoder shared with another clip.
fn plain(clip: &Clip) -> bool {
    clip.speed == crate::model::MILLI && clip.ramp == 0
}

/// The files enough plain picture clips read for a decoder between them to pay.
///
/// Two decoders are cheap, and a graph with an input for each clip is the simple one
/// it always was, so a file read once or twice is left alone. From the third clip on
/// (one take cut into pieces, a picture shown in a grid) each further decoder is
/// buffers and threads spent on frames another decoder already has.
fn shared_media(sequence: &Sequence, piped: bool) -> std::collections::HashSet<crate::MediaId> {
    let mut seen = std::collections::HashMap::new();
    if !piped {
        for clip in sequence
            .tracks
            .iter()
            .filter(|t| t.enabled && t.kind == TrackKind::Video)
            .flat_map(|t| &t.clips)
            .filter(|c| c.enabled && plain(c))
        {
            if let Some(id) = clip.source.media_id() {
                *seen.entry(id).or_insert(0usize) += 1;
            }
        }
    }
    seen.into_iter()
        .filter(|(_, count)| *count > 2)
        .map(|(media, _)| media)
        .collect()
}

/// The inputs shared pieces read from, and the filters that hand each its stretch.
///
/// Stretches of one file that overlap, touch, or come within a second of each other
/// are read by one decoder across all of them, split once for each piece, and each
/// piece trims its own stretch out. A frame nobody wants is dropped by `trim` as it
/// arrives, so what a shared decoder costs is the frames between the stretches,
/// against a whole decoder and its buffers for each piece.
fn shared_inputs(
    uses: &[Use],
    rate: Rational,
    inputs: &mut Vec<String>,
    input: &mut usize,
) -> String {
    let mut filters = String::new();
    let mut order: Vec<&Use> = uses.iter().collect();
    order.sort_by(|a, b| (&a.path, a.start, a.id).cmp(&(&b.path, b.start, b.id)));
    let gap = rate.frames_in_seconds(1);
    let mut at = 0;
    while at < order.len() {
        let first = order[at];
        let mut end = first.start + first.length;
        let mut group = vec![first];
        while let Some(next) = order.get(at + group.len()).copied() {
            if next.path != first.path || next.start > end + gap {
                break;
            }
            end = end.max(next.start + next.length);
            group.push(next);
        }
        at += group.len();
        inputs.extend(strings(&["-ss", &seconds(rate, first.start)]));
        inputs.extend(strings(&["-t", &seconds(rate, end - first.start), "-i"]));
        inputs.push(format!("file:{}", first.path));
        let _ = write!(filters, "[{input}:v]");
        if group.len() > 1 {
            let _ = write!(filters, "split={}", group.len());
            for piece in &group {
                let _ = write!(filters, "[shs{}]", piece.id);
            }
            filters.push(';');
        }
        for piece in &group {
            if group.len() > 1 {
                let _ = write!(filters, "[shs{}]", piece.id);
            }
            // From half a frame of the file before the stretch, so that the frame
            // the stretch starts on is kept whichever side of the exact time a
            // decoder's clock puts it.
            let half = piece
                .frame_rate
                .map_or(0.0, |r| 0.5 * f64::from(r.den) / f64::from(r.num).max(1.0));
            let from = (piece.start - first.start) as f64 * f64::from(rate.den)
                / f64::from(rate.num)
                - half;
            let _ = write!(
                filters,
                "trim=start={:.6}:duration={},setpts=PTS-STARTPTS[sh{}];",
                from.max(0.0),
                seconds(rate, piece.length),
                piece.id
            );
        }
        *input += 1;
    }
    filters
}

/// How many decoder threads a graph gives its files between them.
const DECODER_THREADS: usize = 16;

/// Hold each file's decoder to a share of the threads once there are several.
///
/// Left alone, every decoder takes a thread for every core and keeps a frame in hand
/// for each, which for a 4K file is tens of megabytes a thread. A few files never
/// notice; a timeline of fifty cuts asked for two and a half thousand threads and
/// more memory than the machine had.
fn cap_decoder_threads(inputs: &mut Vec<String>) {
    let files: Vec<usize> = (0..inputs.len().saturating_sub(1))
        .filter(|i| inputs[*i] == "-i" && inputs[i + 1].starts_with("file:"))
        .collect();
    if files.len() <= 4 {
        return;
    }
    let each = (DECODER_THREADS / files.len()).max(1).to_string();
    for at in files.into_iter().rev() {
        inputs.splice(at..at, ["-threads".to_string(), each.clone()]);
    }
}

/// The transparent border a moving picture's frame has all round. `perspective` fills
/// what its picture does not cover by repeating the picture's edge, so a picture that
/// reached the edge of its frame would smear outwards when made smaller; with a border
/// that is transparent, what is repeated is nothing.
pub(crate) const MOTION_MARGIN: u32 = 8;

/// One number of a keyframed transform as an expression of the clip's frame.
///
/// `frame` is an expression for how many frames into the clip the picture is. Between
/// two keyframes the value goes from one to the other in a straight line; before the
/// first and after the last it holds. A number that is the same at every keyframe is
/// written as that number, which keeps the common case (a move, with nothing else
/// changing) short.
pub(crate) fn over_time(
    keys: &[crate::model::Keyframe],
    frame: &str,
    value: impl Fn(&crate::model::Keyframe) -> f64,
) -> String {
    let values: Vec<f64> = keys.iter().map(value).collect();
    let last = *values.last().expect("a keyframed clip has keyframes");
    if values.iter().all(|v| (*v - last).abs() < 1e-9) {
        return format!("{last:.6}");
    }
    let mut out = format!("{last:.6}");
    for index in (0..keys.len() - 1).rev() {
        let (from, to) = (keys[index].at, keys[index + 1].at);
        let (a, b) = (values[index], values[index + 1]);
        let along = format!("clip(({frame}-{from})/{},0,1)", to - from);
        let along = match keys[index].ease {
            crate::model::Ease::Linear => along,
            // 3t² - 2t³ of how far along the leg it is, as `Ease::progress` has it.
            // Kept in a variable so the leg is worked out once and not three times.
            crate::model::Ease::Smooth => format!("(st(1,{along})*ld(1)*(3-2*ld(1)))"),
        };
        let leg = format!("({a:.6}+{:.6}*{along})", b - a);
        out = format!("if(lt({frame},{to}),{leg},{out})");
    }
    out
}

/// FFmpeg's name for a blend mode, or none for the one that is just an overlay.
pub(crate) fn blend_name(mode: BlendMode) -> Option<&'static str> {
    match mode {
        BlendMode::Normal => None,
        BlendMode::Multiply => Some("multiply"),
        BlendMode::Screen => Some("screen"),
        BlendMode::Overlay => Some("overlay"),
        BlendMode::SoftLight => Some("softlight"),
        BlendMode::Add => Some("addition"),
        BlendMode::Darken => Some("darken"),
        BlendMode::Lighten => Some("lighten"),
        BlendMode::Difference => Some("difference"),
    }
}

/// The labels one blended layer is built between.
pub(crate) struct Layer<'a> {
    /// Everything composited so far.
    pub(crate) under: &'a str,
    /// The clip's own picture, at its own size, with its alpha.
    pub(crate) over: &'a str,
    /// What the result is called.
    pub(crate) out: &'a str,
    /// A number no other layer has, for the labels in between.
    pub(crate) n: usize,
}

/// Composite one clip onto the layers under it with a blend mode.
///
/// `blend` works on two whole frames and knows nothing of alpha, and a clip is neither
/// a whole frame nor opaque: it may be scaled down, keyed, masked, faded or part way
/// through its opacity. So the clip is first put where it goes on a transparent frame,
/// and that is taken apart: its alpha is what says where and how much of the blend is
/// used, and its colours, with the alpha dropped rather than multiplied in, are what is
/// blended. The blend is done over the whole frame in RGB, since multiplying two
/// chroma planes is not multiplying two colours, and the result is laid over the
/// layers under it through the clip's alpha. Where the clip is not, nothing changes.
///
/// The layers under are the first input to `blend` and the clip the second, because
/// the modes that are not symmetrical (overlay, soft light) turn on what is
/// underneath.
pub(crate) fn blended(
    filters: &mut String,
    layer: Layer<'_>,
    mode: &str,
    (x, y): (&str, &str),
    canvas: &str,
) {
    let Layer {
        under,
        over,
        out,
        n,
    } = layer;
    let _ = write!(
        filters,
        "color=c=black@0:{canvas},format=yuva420p[bc{n}];\
         [bc{n}][{over}]overlay=x={x}:y={y}:eval=init:eof_action=pass:format=auto,\
         split[bl{n}][bk{n}];\
         [bl{n}]alphaextract[ba{n}];\
         [bk{n}]format=gbrp[bo{n}];\
         [{under}]split[bu{n}][bv{n}];\
         [bu{n}]format=gbrp[bw{n}];\
         [bw{n}][bo{n}]blend=all_mode={mode}[bm{n}];\
         [bm{n}][ba{n}]alphamerge[bx{n}];\
         [bv{n}][bx{n}]overlay=eof_action=pass:format=auto[{out}];"
    );
}

/// How far the picture's centre sits from the middle of the frame, in frame pixels.
///
/// `position` places the clip's anchor, Premiere's convention, so moving the anchor
/// alone moves the picture. Scale and rotation turn about that anchor, but FFmpeg's
/// `rotate` turns about the picture's own centre, so the difference between the two is
/// worked out here and the overlay does the moving.
/// An overlay coordinate: centred in the frame, then shifted by the transform.
///
/// The picture's size is left to FFmpeg (`w`, `h`) rather than worked out here, because
/// the real size after a camera's rotation metadata is only known once the file is
/// decoded, and the stored dimensions would fit a sideways clip wrong.
pub(crate) fn placed(frame: &str, picture: &str, delta: f64) -> String {
    if delta == 0.0 {
        format!("({frame}-{picture})/2")
    } else {
        format!("({frame}-{picture})/2{delta:+.3}")
    }
}

/// Seconds with microsecond precision. Floats only exist here, at the tool boundary.
pub(crate) fn seconds(rate: Rational, frames: Frame) -> String {
    format!("{:.6}", rate.frames_to_seconds(frames))
}

/// Exact sample offset for a frame, so audio lines up with video on any frame rate.
pub(crate) fn samples(rate: Rational, frames: Frame, sample_rate: u32) -> i64 {
    let value =
        i128::from(frames) * i128::from(rate.den) * i128::from(sample_rate) / i128::from(rate.num);
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}
