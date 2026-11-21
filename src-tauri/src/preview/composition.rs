//! A sequence as something a preview engine can play.
//!
//! Flattening a timeline into pieces of media is the document's business, not any one
//! engine's: an engine decides how to show a composition, not what the composition is.
//! It lived inside the macOS module until the trait went in, which meant a second
//! engine would have had to either reach into AppKit code or work it out again.
//!
//! Nothing here touches a window, a platform API or a clock. It reads a validated
//! project and answers with plain data that can cross a thread.

use studio_core::compositing;
use studio_core::model::{MediaKind, Project, Sequence, TrackKind, Transform};
use studio_core::time::Rational;

/// One piece of media on the preview timeline. Plain data so it can cross threads.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub path: String,
    /// Position on the sequence timeline.
    pub start_us: i64,
    pub duration_us: i64,
    /// Offset into the source file.
    pub source_start_us: i64,
    /// How much of the source file plays in `duration_us`. The same as the duration
    /// unless the clip is retimed, and then the composition stretches or squeezes
    /// the one into the other.
    pub source_duration_us: i64,
    /// How long the clip takes to come up from nothing, and to go back down.
    pub fade_in_us: i64,
    pub fade_out_us: i64,
    /// The clip's own loudness as a multiplier. One for a picture, which has none.
    pub volume: f32,
    pub audio: bool,
    /// Which composition track this goes on: one per track of the sequence, counting
    /// from the bottom of its kind, so lane 0 is V1 or A1. Clips never overlap within a
    /// track, which is exactly what a composition track requires.
    pub lane: usize,
    /// Where the picture sits in the frame. Identity for audio, which has none.
    pub transform: Transform,
    /// For a picture that moves: where it is at each of a run of instants on the
    /// timeline, in order, to be joined up by ramps. Empty for one that sits still.
    pub stops: Vec<(i64, Transform)>,
}
/// The instants a keyframed clip's transform is given at.
///
/// A ramp between two transforms mixes their matrices, which is a straight line for a
/// move or a change of size but not for a turn: half way between upright and a quarter
/// turn it gives a picture that has shrunk. So a stretch over which the clip turns is
/// given frame by frame, each short enough that the difference cannot be seen, and
/// every other stretch as its two ends.
fn stops_of(clip: &studio_core::model::Clip, rate: Rational) -> Vec<(i64, Transform)> {
    let mut frames: Vec<i64> = Vec::new();
    for pair in clip.keyframes.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let straight = a.ease == studio_core::model::Ease::Linear
            && a.transform.rotation == b.transform.rotation;
        if straight {
            frames.push(a.at);
        } else {
            frames.extend(a.at..b.at);
        }
    }
    frames.extend(clip.keyframes.last().map(|k| k.at));
    frames
        .into_iter()
        .map(|at| {
            (
                rate.frames_to_micros(clip.start + at),
                clip.transform_at(at),
            )
        })
        .collect()
}
/// The sequence's picture: the frame the preview renders into.
///
/// The renderer fits every clip into this frame and pads the rest black, so the preview
/// has to do the same or what plays is not what exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rate: Rational,
}
impl Canvas {
    pub fn of(sequence: &Sequence) -> Self {
        Self {
            width: sequence.format.width,
            height: sequence.format.height,
            rate: sequence.format.frame_rate,
        }
    }

    /// The frame as the compositing module measures it.
    pub fn frame(self) -> compositing::Size {
        compositing::Size::of(self.width, self.height)
    }
}
/// Spread one sequence over composition lanes: one per enabled track, keeping the stack.
///
/// The sequence is passed in rather than looked up, because the preview shows whichever
/// sequence is open and the document does not record that (ADR-0004).
///
/// Every enabled clip gets a segment. The preview used to keep only the highest video
/// track's clip at each instant, which matched the renderer while the renderer covered
/// the frame with each clip's own black padding. Both composite now, so a clip that is
/// scaled, rotated or faded has to let the layers below it through, and that needs them
/// all present. Clips never overlap within a track, which is what a composition track
/// requires, so one lane per track is the natural fit for video as it already was for
/// audio.
pub fn segments(project: &Project, sequence: &Sequence) -> Vec<Segment> {
    let rate = sequence.format.frame_rate;
    let mut out = Vec::new();

    for kind in [TrackKind::Video, TrackKind::Audio] {
        // Bottom to top within the kind, so lane 0 is V1 or A1.
        for (lane, track) in sequence
            .tracks
            .iter()
            .filter(|t| t.kind == kind && t.enabled)
            .enumerate()
        {
            let audio = kind == TrackKind::Audio;
            for clip in track.clips.iter().filter(|c| c.enabled) {
                let Some(media) = project.media(clip.source.media_id()) else {
                    continue;
                };
                let usable = if audio {
                    media.has_audio()
                } else {
                    media.kind != MediaKind::Image && media.has_video()
                };
                if !usable {
                    continue;
                }
                let start = rate.frames_to_micros(clip.start);
                let end = rate.frames_to_micros(clip.start + clip.duration);
                out.push(Segment {
                    // The picture plays from the proxy when there is one and its file
                    // is there: it is the same length and rate, so every offset below
                    // means the same in it. The sound stays the original's, which is
                    // light to play and is what will be heard in the export.
                    path: media
                        .proxy
                        .as_ref()
                        .filter(|proxy| !audio && std::path::Path::new(proxy).is_file())
                        .unwrap_or(&media.path)
                        .clone(),
                    start_us: start,
                    duration_us: end - start,
                    source_start_us: rate.frames_to_micros(clip.source.source_start()),
                    // Exactly the timeline length at normal speed, so an ordinary clip
                    // is never scaled at all, not even by a rounding error.
                    source_duration_us: if clip.speed == studio_core::model::MILLI {
                        end - start
                    } else {
                        rate.frames_to_micros(clip.source_duration())
                    },
                    fade_in_us: rate.frames_to_micros(clip.fade_in),
                    fade_out_us: rate.frames_to_micros(clip.fade_out),
                    volume: 10f32.powf(studio_core::model::units(clip.gain) as f32 / 20.0),
                    audio,
                    lane,
                    transform: clip.transform,
                    stops: if audio {
                        Vec::new()
                    } else {
                        stops_of(clip, rate)
                    },
                });
            }
        }
    }
    out
}
/// Where the handles go: the clip's own box, and the transform that puts it on screen.
///
/// Both arrive already in the surface's coordinates with y measured from the bottom, the
/// way AppKit measures. The web layer does that conversion, because it is the side that
/// knows the stage's size and already converts the surface's own rect the same way. This
/// module positions what it is given and works nothing out (ADR-0006).
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// `a`, `b`, `c`, `d`, `tx`, `ty` of the clip's transform.
    pub transform: [f64; 6],
    /// The corners of the clip's drawn mask, as shares of the box from its top left.
    pub points: Vec<[f64; 2]>,
}
/// A mouse event over the picture, in the surface's own coordinates with y measured from
/// the top, so the web layer reads them the way it reads every other pointer event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pointer {
    pub phase: PointerPhase,
    pub x: f64,
    pub y: f64,
    pub shift: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Moved,
    Up,
}
impl PointerPhase {
    pub fn name(self) -> &'static str {
        match self {
            PointerPhase::Down => "down",
            PointerPhase::Moved => "moved",
            PointerPhase::Up => "up",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_core::model::{Clip, ClipSource, Track};
    use studio_core::testing::sample_edit;

    /// `sample_edit` puts linked clips at frames 12..60 (source from 6) and 100..124 at
    /// 24 fps, so the expected microseconds are exact.
    #[test]
    fn flattens_linked_clips_into_video_and_audio_lanes() {
        let project = sample_edit();
        let all = segments(&project, project.first_sequence());
        let video: Vec<_> = all.iter().filter(|s| !s.audio).collect();
        let audio: Vec<_> = all.iter().filter(|s| s.audio).collect();

        assert_eq!(video.len(), 2, "one segment per video clip");
        assert_eq!(audio.len(), 2, "one segment per audio clip");
        assert_eq!(video[0].start_us, 500_000);
        assert_eq!(video[0].duration_us, 2_000_000);
        assert_eq!(video[0].source_start_us, 250_000);
        assert_eq!(video[1].start_us, 4_166_667);
        assert_eq!(video[1].source_start_us, 0);
        assert!(
            audio.iter().all(|s| s.lane == 0),
            "one audio track, one lane"
        );
    }

    /// Add a V2 covering the first V1 clip exactly.
    fn with_a_track_on_top(project: &mut Project) {
        let media_id = project.media[0].id;
        let mut over = Track::new(studio_core::model::TrackKind::Video, "V2");
        over.clips.push(Clip::placed(
            "over",
            12,
            48,
            None,
            ClipSource::Media {
                media_id,
                source_start: 0,
            },
        ));
        // Video tracks are stored bottom to top, before the audio tracks.
        project.first_sequence_mut().tracks.insert(1, over);
    }

    #[test]
    fn a_covered_clip_is_kept_on_its_own_lane() {
        // The preview used to drop whatever a higher track covered. It cannot any more:
        // the clip on top may be scaled, turned or faded, and then what is under it has
        // to be there to show through.
        let mut project = sample_edit();
        with_a_track_on_top(&mut project);

        let video: Vec<_> = segments(&project, project.first_sequence())
            .into_iter()
            .filter(|s| !s.audio)
            .collect();
        assert_eq!(video.len(), 3, "both V1 clips and the V2 clip");

        let covered = video
            .iter()
            .find(|s| s.lane == 0 && s.start_us == 500_000)
            .expect("the covered V1 clip survives");
        assert_eq!(covered.source_start_us, 250_000);
        let on_top = video
            .iter()
            .find(|s| s.lane == 1)
            .expect("the V2 clip has its own lane");
        assert_eq!(on_top.source_start_us, 0);
    }

    #[test]
    fn lanes_count_from_the_bottom_of_each_kind() {
        let mut project = sample_edit();
        with_a_track_on_top(&mut project);
        let all = segments(&project, project.first_sequence());
        assert!(
            all.iter().filter(|s| s.audio).all(|s| s.lane == 0),
            "one audio track, one lane"
        );
        let video_lanes: std::collections::BTreeSet<_> =
            all.iter().filter(|s| !s.audio).map(|s| s.lane).collect();
        assert_eq!(video_lanes, [0, 1].into_iter().collect());
    }

    #[test]
    fn a_disabled_track_contributes_nothing() {
        let mut project = sample_edit();
        for track in &mut project.first_sequence_mut().tracks {
            track.enabled = false;
        }
        assert!(segments(&project, project.first_sequence()).is_empty());
    }
}
