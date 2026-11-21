//! One clip's sound: retimed, levelled, faded, and delayed to where it starts.

use crate::effect::Effect;
use crate::model::{units, Milli, MILLI};
use crate::time::{Frame, Rational};
use std::fmt::Write;

use super::graph::*;

/// Everything done to one stretch of sound, up to but not including the mix.
///
/// `n` is a number no other stretch has, for the labels a ramp needs inside it.
pub(crate) fn audio_chain(
    graph: &mut String,
    piece: &Piece<'_>,
    rate: Rational,
    sr: u32,
    n: usize,
) {
    let clip = piece.clip;
    let mut chain = vec![
        format!("aresample={sr}"),
        "aformat=sample_fmts=fltp:channel_layouts=stereo".to_string(),
        "asetpts=PTS-STARTPTS".to_string(),
    ];
    if clip.ramp == 0 {
        chain.extend(tempo(clip.speed));
    } else {
        chain.push(ramped_sound(piece, rate, n));
    }
    if clip.speed != MILLI || clip.ramp != 0 {
        // The same over-read as the picture's, which for sound would be heard under
        // whatever comes next on the track.
        chain.push(format!("atrim=end={}", seconds(rate, piece.length)));
    }
    if clip.gain != 0 {
        chain.push(format!("volume={:.3}dB", units(clip.gain)));
    }
    for effect in &clip.effects {
        match effect {
            Effect::Pan { balance } => {
                // Turning to one side takes the other side down and leaves the near
                // side as it was, which is what a balance control does: nothing gets
                // louder, so nothing clips.
                let b = units(*balance);
                let (left, right) = ((1.0 - b).min(1.0), (1.0 + b).min(1.0));
                chain.push(format!("pan=stereo|c0={left:.3}*c0|c1={right:.3}*c1"));
            }
            Effect::Loudness { target_lufs } => {
                chain.push(format!(
                    "loudnorm=I={:.1}:TP=-1.5:LRA=11",
                    units(*target_lufs)
                ));
                // The normaliser works at 192 kHz and hands that back.
                chain.push(format!("aresample={sr}"));
            }
            Effect::Deinterlace
            | Effect::Denoise { .. }
            | Effect::Stabilize
            | Effect::Color { .. }
            | Effect::Lut { .. }
            | Effect::Blur { .. }
            | Effect::Sharpen { .. }
            | Effect::ColorSpace { .. }
            | Effect::Curves { .. }
            | Effect::Mask { .. }
            | Effect::ChromaKey { .. }
            | Effect::Text { .. } => {}
        }
    }
    let fades = piece.fades(true);
    let clock = piece.clock(&fades, rate);
    if let Some(clock) = &clock {
        chain.push(format!("asetpts={clock}"));
    }
    if fades.fade_in > 0 {
        chain.push(format!(
            "afade=t=in:st=0:d={}",
            seconds(rate, fades.fade_in)
        ));
    }
    if fades.fade_out > 0 {
        chain.push(format!(
            "afade=t=out:st={}:d={}",
            seconds(rate, fades.fade_out_from),
            seconds(rate, fades.fade_out)
        ));
    }
    if clock.is_some() {
        // The mix lines sounds up by their timestamps, so back onto the output's clock.
        chain.push("asetpts=PTS-STARTPTS".to_string());
    }
    chain.push(format!("adelay={}S:all=1", samples(rate, piece.at, sr)));
    graph.push_str(&chain.join(","));
}

/// The filters that change a sound's speed without changing its pitch.
///
/// The sound of a ramped stretch: cut into short lengths, each played at the speed
/// the clip has there, and joined again.
///
/// The filter that changes a sound's speed without changing its pitch takes one speed
/// for the whole of what it is given, so a speed that changes has to be handed over a
/// little at a time. A quarter of a second or so each: short enough that the steps
/// from one to the next are not heard as steps, and long enough for the filter to
/// work with. Each length is exactly the media the picture reads over the same
/// frames, so the two stay together to the frame however long the clip is.
pub(crate) fn ramped_sound(piece: &Piece<'_>, rate: Rational, n: usize) -> String {
    let clip = piece.clip;
    // Frames of timeline to a length, and no more than sixty-four lengths.
    let quarter = (rate.micros_to_frames_floor(250_000)).max(1);
    let step = quarter.max((piece.length + 63) / 64).max(1);
    let edges: Vec<Frame> = (0..piece.length)
        .step_by(usize::try_from(step).unwrap_or(1))
        .chain([piece.length])
        .collect();
    let lengths = edges.len() - 1;
    let read = |frames: Frame| {
        clip.source_frame_at(piece.into + frames) - clip.source_frame_at(piece.into)
    };
    let mut out = format!("asplit={lengths}");
    for index in 0..lengths {
        let _ = write!(out, "[rs{n}_{index}]");
    }
    let mut joined = String::new();
    for (index, pair) in edges.windows(2).enumerate() {
        let (from, to) = (read(pair[0]), read(pair[1]));
        // What this length has to be squeezed or stretched by to last as long on the
        // timeline as the frames it covers.
        let factor = rate.frames_to_seconds((to - from).max(1))
            / rate.frames_to_seconds((pair[1] - pair[0]).max(1));
        let speed = ((factor * f64::from(MILLI)).round() as Milli).max(1);
        // A length that happens to play at its own speed needs nothing done, and a
        // chain has to have something in it.
        let retime = match tempo(speed) {
            steps if steps.is_empty() => "anull".to_string(),
            steps => steps.join(","),
        };
        let _ = write!(
            out,
            ";[rs{n}_{index}]atrim=start={}:end={},asetpts=PTS-STARTPTS,{}[rt{n}_{index}]",
            seconds(rate, from),
            seconds(rate, to.max(from + 1)),
            retime
        );
        let _ = write!(joined, "[rt{n}_{index}]");
    }
    let _ = write!(out, ";{joined}concat=n={lengths}:v=0:a=1");
    out
}

/// One `atempo` is only trusted between half and double speed, so a larger change is
/// made of several: four times as fast is twice as fast, twice.
pub(crate) fn tempo(speed: Milli) -> Vec<String> {
    let mut left = units(speed);
    let mut out = Vec::new();
    if speed == MILLI {
        return out;
    }
    while left > 2.0 {
        out.push("atempo=2.0".to_string());
        left /= 2.0;
    }
    while left < 0.5 {
        out.push("atempo=0.5".to_string());
        left /= 0.5;
    }
    out.push(format!("atempo={left:.6}"));
    out
}
