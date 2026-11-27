//! End-to-end renders of what a clip can have done to it (speed, fades, level, effects)
//! and of the render controls (range, stills, codecs, metadata), through the real FFmpeg.
//!
//! Every test returns early, and so passes, when `ffmpeg` or `ffprobe` cannot be run, so
//! the suite still works on a machine without them. Frames are small and clips short;
//! the tolerances allow for lossy encoding rather than for sloppiness: a fade is judged
//! by where on the way between black and white a frame sits, not by an exact value.

use std::path::{Path, PathBuf};
use std::process::Command;
use studio_core::export::render::{
    plan, still_plan, Encoder, FrameRange, Quality, RenderPlan, RenderSettings, VideoCodec,
};
use studio_core::*;

fn have(tool: &str) -> bool {
    Command::new(tool).arg("-version").output().is_ok()
}

/// Ends the test, as a pass, when FFmpeg is not here to render with.
macro_rules! require_ffmpeg {
    () => {
        if !have("ffmpeg") || !have("ffprobe") {
            eprintln!("skipping: ffmpeg not installed");
            return;
        }
    };
}

fn run(tool: &str, args: &[&str]) -> String {
    let out = Command::new(tool).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{tool} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn probe(path: &Path) -> MediaAsset {
    let mut args: Vec<&str> = probe::FFPROBE_ARGS.to_vec();
    args.push(path.to_str().unwrap());
    let json = run("ffprobe", &args);
    probe::parse(&json, path, probe::fingerprint(path).unwrap()).unwrap()
}

/// Whether this FFmpeg build has an encoder.
fn has_encoder(name: &str) -> bool {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(name))
}

// ---- measuring a picture ----

fn frame_bytes(path: &Path, seconds: f64, filter: &str, pix_fmt: &str) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", filter, "-f", "rawvideo"])
        .args(["-pix_fmt", pix_fmt, "-"])
        .output()
        .unwrap();
    assert!(
        !out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Mean luma of the whole frame at `seconds`, 0 to 255.
fn luma_at(path: &Path, seconds: f64) -> u8 {
    frame_bytes(path, seconds, "scale=1:1", "gray")[0]
}

/// Luma of the single pixel at `x`, `y`.
fn gray_at(path: &Path, seconds: f64, x: u32, y: u32) -> u8 {
    frame_bytes(
        path,
        seconds,
        &format!("format=gray,crop=1:1:{x}:{y}"),
        "gray",
    )[0]
}

/// Red, green and blue of the single pixel at `x`, `y`.
fn rgb_at(path: &Path, seconds: f64, x: u32, y: u32) -> [u8; 3] {
    let bytes = frame_bytes(
        path,
        seconds,
        &format!("format=rgb24,crop=1:1:{x}:{y}"),
        "rgb24",
    );
    [bytes[0], bytes[1], bytes[2]]
}

fn near(actual: u8, expected: u8, within: u8) -> bool {
    actual.abs_diff(expected) <= within
}

// ---- measuring a sound ----

/// The text FFmpeg logs about `filter` run over `seconds` of the file from `from`.
fn audio_report(path: &Path, from: f64, length: f64, filter: &str) -> String {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-ss", &from.to_string()])
        .args(["-t", &length.to_string(), "-i"])
        .arg(path)
        .args(["-af", filter, "-vn", "-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Mean volume in dB of a stretch of the file, through `volumedetect`.
fn mean_volume(path: &Path, from: f64, length: f64) -> f64 {
    mean_volume_through(path, from, length, "volumedetect")
}

/// As [`mean_volume`] with other filters first, to look at one channel for example.
fn mean_volume_through(path: &Path, from: f64, length: f64, filters: &str) -> f64 {
    let report = audio_report(path, from, length, filters);
    let at = report
        .find("mean_volume:")
        .unwrap_or_else(|| panic!("no mean_volume in {report}"))
        + "mean_volume:".len();
    report[at..]
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// Integrated loudness in LUFS, from the summary `ebur128` ends with.
fn integrated_loudness(path: &Path) -> f64 {
    let report = audio_report(path, 0.0, 100.0, "ebur128");
    let at = report
        .rfind("Integrated loudness:")
        .unwrap_or_else(|| panic!("no summary in {report}"));
    let rest = &report[at..];
    let i = rest.find("I:").unwrap() + 2;
    rest[i..]
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// The duration the container gives one stream, in seconds.
fn stream_seconds(path: &Path, selector: &str) -> f64 {
    let text = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            selector,
            "-show_entries",
            "stream=duration",
            "-of",
            "csv=p=0",
            path.to_str().unwrap(),
        ],
    );
    text.trim()
        .parse()
        .unwrap_or_else(|_| panic!("duration {text:?}"))
}

fn probe_json(path: &Path) -> serde_json::Value {
    let text = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "json",
            path.to_str().unwrap(),
        ],
    );
    serde_json::from_str(&text).unwrap()
}

fn stream_of<'a>(json: &'a serde_json::Value, kind: &str) -> &'a serde_json::Value {
    json["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["codec_type"] == kind)
        .unwrap_or_else(|| panic!("no {kind} stream in {json}"))
}

fn seconds(asset: &MediaAsset) -> f64 {
    asset.duration_us.unwrap() as f64 / 1_000_000.0
}

// ---- making sources ----

/// Runs FFmpeg to write `name` in `dir`, with the arguments before the output.
fn make(dir: &Path, name: &str, args: &[&str]) -> PathBuf {
    let path = dir.join(name);
    let mut all = vec!["-v", "error", "-y"];
    all.extend(args);
    all.push(path.to_str().unwrap());
    run("ffmpeg", &all);
    path
}

const H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p"];

/// A flat colour, 640x360 at 24 fps, with no sound.
fn colour(dir: &Path, name: &str, colour: &str, seconds: u32) -> PathBuf {
    let source = format!("color=c={colour}:s=640x360:r=24:d={seconds}");
    let mut args = vec!["-f", "lavfi", "-i", &source];
    args.extend(H264);
    make(dir, name, &args)
}

/// One second of each colour in turn, 640x360 at 24 fps, with no sound.
fn colours_in_turn(dir: &Path, name: &str, colours: &[&str]) -> PathBuf {
    let mut graph = String::new();
    let mut labels = String::new();
    for (i, c) in colours.iter().enumerate() {
        graph.push_str(&format!("color=c={c}:s=640x360:r=24:d=1[c{i}];"));
        labels.push_str(&format!("[c{i}]"));
    }
    graph.push_str(&format!("{labels}concat=n={}:v=1:a=0[v]", colours.len()));
    let mut args = vec!["-filter_complex", &graph, "-map", "[v]"];
    args.extend(H264);
    make(dir, name, &args)
}

/// A hard edge: black on the left half of a 320x180 frame and white on the right, so a
/// clip of it fills the sequence exactly and the edge sits at x = 160.
fn hard_edge(dir: &Path) -> PathBuf {
    let graph = "color=c=black:s=160x180:r=24:d=2[l];color=c=white:s=160x180:r=24:d=2[r];\
                 [l][r]hstack[v]";
    let mut args = vec!["-filter_complex", graph, "-map", "[v]"];
    args.extend(H264);
    make(dir, "edge.mp4", &args)
}

/// Grey video with a steady tone, `seconds` long.
fn with_tone(dir: &Path, name: &str, seconds: u32) -> PathBuf {
    let video = format!("color=c=gray:s=640x360:r=24:d={seconds}");
    let tone = format!("sine=frequency=440:sample_rate=48000:duration={seconds}");
    let mut args = vec!["-f", "lavfi", "-i", &video, "-f", "lavfi", "-i", &tone];
    args.extend(H264);
    args.extend(["-c:a", "aac", "-shortest"]);
    make(dir, name, &args)
}

/// Detailed moving picture, which takes bits to encode, so quality settings show.
fn busy(dir: &Path) -> PathBuf {
    let mut args = vec!["-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=2"];
    args.extend(H264);
    make(dir, "busy.mp4", &args)
}

/// A lookup table, as a .cube file, that turns every colour into its opposite.
fn inverting_lut(dir: &Path) -> PathBuf {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                text.push_str(&format!("{} {} {}\n", 1 - r, 1 - g, 1 - b));
            }
        }
    }
    let path = dir.join("invert.cube");
    std::fs::write(&path, text).unwrap();
    path
}

// ---- building a project ----

struct Scene {
    editor: Editor,
    sequence: SequenceId,
    v1: TrackId,
    a1: TrackId,
}

/// An empty 320x180 sequence at 24 fps.
fn scene() -> Scene {
    let format = SequenceFormat {
        width: 320,
        height: 180,
        ..SequenceFormat::default()
    };
    let editor = Editor::new(Project::new("Features", format));
    let sequence = editor.project().first_sequence().id;
    let tracks = &editor.project().first_sequence().tracks;
    Scene {
        sequence,
        v1: tracks[0].id,
        a1: tracks[1].id,
        editor,
    }
}

impl Scene {
    fn import(&mut self, path: &Path) -> MediaId {
        let asset = probe(path);
        let id = asset.id;
        self.apply(EditCommand::ImportMedia {
            assets: vec![asset],
        });
        id
    }

    fn apply(&mut self, command: EditCommand) -> EditReport {
        self.editor
            .apply(&command)
            .unwrap_or_else(|e| panic!("{command:?}: {e}"))
    }

    fn add_video_track(&mut self) -> TrackId {
        self.apply(EditCommand::AddTrack {
            sequence_id: self.sequence,
            kind: TrackKind::Video,
        })
        .created_tracks[0]
    }

    /// Places media, returning the clips made: the picture first, then the sound.
    fn place(
        &mut self,
        media: MediaId,
        video: TrackChoice,
        audio: TrackChoice,
        start: Frame,
        source_start: Frame,
        duration: Frame,
    ) -> Vec<ClipId> {
        self.apply(EditCommand::InsertMedia {
            sequence_id: self.sequence,
            media_id: media,
            start,
            source_start,
            duration: Some(duration),
            video_track: video,
            audio_track: audio,
        })
        .created_clips
    }

    /// A picture clip on `track` with the sound left off.
    fn picture(&mut self, media: MediaId, track: TrackId, start: Frame, duration: Frame) -> ClipId {
        self.place(
            media,
            TrackChoice::Track(track),
            TrackChoice::Skip,
            start,
            0,
            duration,
        )[0]
    }

    /// A sound clip on A1 with the picture left off.
    fn sound(&mut self, media: MediaId, start: Frame, duration: Frame) -> ClipId {
        self.place(
            media,
            TrackChoice::Skip,
            TrackChoice::Track(self.a1),
            start,
            0,
            duration,
        )[0]
    }

    fn fade(&mut self, clip: ClipId, fade_in: Frame, fade_out: Frame) {
        self.apply(EditCommand::SetClipsFade {
            clip_ids: vec![clip],
            fade_in: Some(fade_in),
            fade_out: Some(fade_out),
        });
    }

    fn effect(&mut self, clip: ClipId, effect: Effect) {
        self.apply(EditCommand::SetClipsEffect {
            clip_ids: vec![clip],
            effect,
        });
    }

    fn speed(&mut self, clip: ClipId, speed: Milli) {
        self.apply(EditCommand::SetClipsSpeed {
            clip_ids: vec![clip],
            speed,
        });
    }

    fn gain(&mut self, clip: ClipId, gain: Milli) {
        self.apply(EditCommand::SetClipsGain {
            clip_ids: vec![clip],
            gain,
        });
    }

    fn project(&self) -> &Project {
        self.editor.project()
    }

    /// Renders the first sequence with `settings` to `output`, or says why it could not.
    fn try_render(&self, settings: &RenderSettings, output: &Path) -> Result<RenderPlan, String> {
        let project = self.project();
        let plan =
            plan(project, project.first_sequence(), settings, output).map_err(|e| e.to_string())?;
        let run = Command::new("ffmpeg").args(&plan.args).output().unwrap();
        if run.status.success() {
            Ok(plan)
        } else {
            Err(String::from_utf8_lossy(&run.stderr).into_owned())
        }
    }

    fn render(&self, settings: &RenderSettings, output: &Path) -> RenderPlan {
        self.try_render(settings, output)
            .unwrap_or_else(|why| panic!("render failed: {why}"))
    }

    /// An H.264 render to `name` in `dir`.
    fn render_h264(&self, dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        self.render(&RenderSettings::new(VideoCodec::H264), &path);
        path
    }
}

/// Several cuts of one file are read by one decoder between them, and each still shows
/// exactly the frames it was cut to.
#[test]
fn cuts_of_one_file_share_a_decoder_and_keep_their_own_frames() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let mut s = scene();
    // Red for frames 0 to 23 of the file, then green, blue and white, a second each.
    let media = s.import(&colours_in_turn(
        dir.path(),
        "turn.mp4",
        &["red", "lime", "blue", "white"],
    ));
    let v2 = s.add_video_track();
    let cut = |s: &mut Scene, track, start, source_start, duration| {
        s.place(
            media,
            TrackChoice::Track(track),
            TrackChoice::Skip,
            start,
            source_start,
            duration,
        );
    };
    let v1 = s.v1;
    cut(&mut s, v1, 0, 6, 12); // red
    cut(&mut s, v1, 12, 30, 12); // green
    cut(&mut s, v1, 24, 54, 12); // blue
    cut(&mut s, v2, 30, 78, 6); // white, over the end of the blue
    cut(&mut s, v2, 9, 80, 3); // white over the last of the red, gone at the cut
    cut(&mut s, v1, 40, 23, 2); // the last red frame and the first green one

    let out = dir.path().join("shared.mp4");
    let plan = s.render(&RenderSettings::new(VideoCodec::H264), &out);
    let files = plan
        .args
        .iter()
        .filter(|a| a.starts_with("file:") && a.ends_with("turn.mp4"));
    assert_eq!(
        files.count(),
        1,
        "one decoder for six cuts: {:?}",
        plan.args
    );
    assert!(plan.args.iter().any(|a| a.contains("split=6")));

    // The frame read is the first at or after the time asked for, so half a frame
    // before a frame's own time is that frame.
    let at = |frame: f64| rgb_at(&out, (frame - 0.5).max(0.0) / 24.0, 160, 90);
    let is = |[r, g, b]: [u8; 3], want: [bool; 3]| {
        [r, g, b]
            .iter()
            .zip(want)
            .all(|(v, on)| if on { *v > 180 } else { *v < 80 })
    };
    assert!(is(at(5.0), [true, false, false]), "red: {:?}", at(5.0));
    assert!(
        is(at(8.0), [true, false, false]),
        "red before the cut over it: {:?}",
        at(8.0)
    );
    assert!(
        is(at(11.0), [true, true, true]),
        "white over the red: {:?}",
        at(11.0)
    );
    // The cut on the track above has ended, and its last frame is not held on.
    assert!(
        is(at(12.0), [false, true, false]),
        "green from its first: {:?}",
        at(12.0)
    );
    assert!(
        is(at(24.0), [false, false, true]),
        "blue from its first: {:?}",
        at(24.0)
    );
    assert!(is(at(26.0), [false, false, true]), "blue: {:?}", at(26.0));
    assert!(
        is(at(32.0), [true, true, true]),
        "white over the blue: {:?}",
        at(32.0)
    );
    // A cut made on the frame the colour changes: one frame of each, and neither of
    // them a frame early or late.
    assert!(
        is(at(40.0), [true, false, false]),
        "the last red frame: {:?}",
        at(40.0)
    );
    assert!(
        is(at(41.0), [false, true, false]),
        "the first green frame: {:?}",
        at(41.0)
    );
}

fn blur(radius: Milli) -> Effect {
    Effect::Blur { radius }
}

// ---- fades ----

#[test]
fn a_fade_in_brings_a_white_clip_up_from_black() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 48);
    s.fade(clip, 24, 0);
    let out = s.render_h264(dir.path(), "out.mp4");

    assert!(luma_at(&out, 0.0) < 30, "starts from black");
    let middle = luma_at(&out, 0.5);
    assert!(near(middle, 128, 15), "half way up: {middle}");
    assert!(luma_at(&out, 1.2) > 200, "full once the fade is over");
    assert!(luma_at(&out, 1.8) > 200);
}

#[test]
fn a_fade_out_takes_a_white_clip_down_to_black() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 48);
    s.fade(clip, 0, 24);
    let out = s.render_h264(dir.path(), "out.mp4");

    assert!(luma_at(&out, 0.0) > 200, "starts at full");
    assert!(luma_at(&out, 0.8) > 200, "full until the fade begins");
    let middle = luma_at(&out, 1.5);
    assert!(near(middle, 128, 15), "half way down: {middle}");
    let last = luma_at(&out, 1.95);
    assert!(last < 50, "nearly gone at the last frame: {last}");
}

#[test]
fn a_faded_clip_reveals_the_track_under_it_rather_than_passing_through_black() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let black = colour(dir.path(), "black.mp4", "black", 3);
    let mut s = scene();
    let (under, over) = (s.import(&white), s.import(&black));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 48);
    let top = s.picture(over, v2, 0, 48);
    s.fade(top, 24, 24);
    let out = s.render_h264(dir.path(), "out.mp4");

    // A fade through black would start at black. This one starts at what is under it.
    let first = luma_at(&out, 0.0);
    assert!(first > 200, "V1 shows where V2 is not there yet: {first}");
    let rising = luma_at(&out, 0.5);
    assert!(near(rising, 128, 20), "half way between the two: {rising}");
    let middle = luma_at(&out, 1.0);
    assert!(middle < 40, "V2 is fully there between the fades: {middle}");
    let last = luma_at(&out, 1.95);
    assert!(last > 200, "and V1 is back as V2 goes: {last}");
}

#[test]
fn a_still_taken_inside_a_fade_is_the_frame_the_render_made() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 48);
    s.fade(clip, 24, 0);
    let render = s.render_h264(dir.path(), "out.mp4");

    let png = dir.path().join("mid-fade.png");
    let args = still_plan(s.project(), s.project().first_sequence(), 12, &png).unwrap();
    run_args(&args);
    let from_render = luma_at(&render, 0.5);
    let from_still = luma_at(&png, 0.0);
    // The one frame of a still is half way up the fade, not at the start of one that
    // begins again from nothing, which would make it fully transparent.
    assert!(
        near(from_still, from_render, 20),
        "render {from_render}, still {from_still}"
    );
}

#[test]
fn a_still_keeps_the_colour_the_render_has() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // A saturated red, encoded and tagged as Rec. 709: grey would pass whichever
    // matrix read it, and a colour does not.
    let mut args = vec![
        "-f",
        "lavfi",
        "-i",
        "color=c=0xC81E1E:s=640x360:r=24:d=2,format=rgb24",
        "-vf",
        "scale=out_color_matrix=bt709:out_range=tv",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
    ];
    args.extend(H264);
    let red = make(dir.path(), "red.mp4", &args);
    let mut s = scene();
    let media = s.import(&red);
    s.picture(media, s.v1, 0, 24);

    let png = dir.path().join("red.png");
    let args = still_plan(s.project(), s.project().first_sequence(), 12, &png).unwrap();
    run_args(&args);
    let [r, g, b] = rgb_at(&png, 0.0, 160, 90);
    assert!(
        near(r, 200, 4) && near(g, 30, 4) && near(b, 30, 4),
        "the still is {r}, {g}, {b}"
    );
}

#[test]
fn a_still_inside_a_fade_out_is_part_way_down_not_fully_opaque() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 48);
    s.fade(clip, 0, 24);
    let png = dir.path().join("mid-fade-out.png");
    // Frame 36 is half way through the 24 frames that fade out.
    let args = still_plan(s.project(), s.project().first_sequence(), 36, &png).unwrap();
    run_args(&args);
    let luma = luma_at(&png, 0.0);
    assert!(near(luma, 128, 20), "half way down: {luma}");
}

#[test]
fn a_range_that_begins_part_way_up_a_fade_begins_part_way_up_it() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 3);
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 48);
    s.fade(clip, 24, 0);
    // The second half of the fade in, and a little after it.
    let settings = RenderSettings {
        range: Some(FrameRange { start: 12, end: 36 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let out = dir.path().join("ranged.mp4");
    s.render(&settings, &out);
    let first = luma_at(&out, 0.0);
    assert!(
        near(first, 128, 20),
        "starts half way up, not from black: {first}"
    );
    assert!(luma_at(&out, 0.9) > 200, "and is full by the end");
}

#[test]
fn a_range_that_begins_part_way_up_an_audio_fade_begins_part_way_up_it() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 72);
    s.fade(clip, 24, 0);
    let whole = s.render_h264(dir.path(), "whole.mp4");
    let settings = RenderSettings {
        range: Some(FrameRange { start: 12, end: 60 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let ranged = dir.path().join("ranged.mp4");
    s.render(&settings, &ranged);
    // The range begins half a second into a one second fade, so it sounds like the
    // render does there and not like a fade that has only just begun.
    let from_render = mean_volume(&whole, 0.5, 0.1);
    let from_range = mean_volume(&ranged, 0.0, 0.1);
    assert!(
        (from_render - from_range).abs() < 5.0,
        "render {from_render} dB, range {from_range} dB"
    );
    let steady = mean_volume(&ranged, 1.2, 0.5);
    assert!(
        steady - from_range < 10.0,
        "{from_range} dB then {steady} dB"
    );
}

fn run_args(args: &[String]) {
    let out = Command::new("ffmpeg").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}\n{args:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// ---- speed ----

#[test]
fn double_speed_halves_the_length_and_plays_the_media_twice_as_fast() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // A second of black and then a second of white.
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white"]);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.picture(media, s.v1, 0, 48);
    s.speed(clip, 2000);
    assert_eq!(s.project().first_sequence().tracks[0].clips[0].duration, 24);
    let out = s.render_h264(dir.path(), "out.mp4");

    let length = seconds(&probe(&out));
    assert!((0.95..=1.1).contains(&length), "{length} s");
    // The switch was at one second of media, which is half a second now.
    assert!(luma_at(&out, 0.3) < 30, "still black at 0.3 s");
    assert!(luma_at(&out, 0.7) > 200, "already white at 0.7 s");
}

#[test]
fn half_speed_doubles_the_length_and_plays_the_media_half_as_fast() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white"]);
    let mut s = scene();
    let media = s.import(&source);
    // Media from 0.5 s to 1.5 s: half a second of black, then half a second of white.
    let clip = s.place(
        media,
        TrackChoice::Track(s.v1),
        TrackChoice::Skip,
        0,
        12,
        24,
    )[0];
    s.speed(clip, 500);
    assert_eq!(s.project().first_sequence().tracks[0].clips[0].duration, 48);
    let out = s.render_h264(dir.path(), "out.mp4");

    let length = seconds(&probe(&out));
    assert!((1.95..=2.15).contains(&length), "{length} s");
    // Each half second of media is a whole second now, so the switch is at 1 s.
    assert!(luma_at(&out, 0.7) < 30, "black until 1 s: at 0.7 s");
    assert!(luma_at(&out, 1.3) > 200, "white after it: at 1.3 s");
}

#[test]
fn double_speed_sound_is_half_as_long_and_still_there() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 4);
    let mut s = scene();
    let media = s.import(&source);
    let clips = s.place(
        media,
        TrackChoice::Track(s.v1),
        TrackChoice::Track(s.a1),
        0,
        0,
        96,
    );
    s.speed(clips[0], 2000);
    assert_eq!(s.project().first_sequence().tracks[1].clips[0].duration, 48);
    let out = s.render_h264(dir.path(), "out.mp4");

    let audio = stream_seconds(&out, "a:0");
    assert!((1.9..=2.15).contains(&audio), "audio lasts {audio} s");
    let video = stream_seconds(&out, "v:0");
    assert!((1.9..=2.15).contains(&video), "picture lasts {video} s");
    let level = mean_volume(&out, 0.2, 1.5);
    assert!(level > -35.0, "the tone survived the retime: {level} dB");
}

#[test]
fn a_range_of_a_retimed_clip_shows_the_stretch_of_media_that_part_of_the_timeline_shows() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white"]);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.picture(media, s.v1, 0, 48);
    s.speed(clip, 2000);
    // At 2x the clip is 24 frames and turns white at frame 12. Frames 14..24 are white.
    let path = dir.path().join("out.mp4");
    let settings = RenderSettings {
        range: Some(FrameRange { start: 14, end: 24 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    s.render(&settings, &path);
    assert!(luma_at(&path, 0.0) > 200);
    assert!(luma_at(&path, 0.3) > 200);
}

// ---- level ----

#[test]
fn a_gain_of_minus_twelve_decibels_lowers_the_level_by_about_twelve() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 72);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    s.gain(clip, -12_000);
    let quiet = s.render_h264(dir.path(), "quiet.mp4");
    s.gain(clip, 6000);
    let loud = s.render_h264(dir.path(), "loud.mp4");

    let (plain, quiet, loud) = (
        mean_volume(&plain, 0.2, 2.5),
        mean_volume(&quiet, 0.2, 2.5),
        mean_volume(&loud, 0.2, 2.5),
    );
    assert!(plain > -40.0, "there is sound to measure: {plain} dB");
    assert!(
        (plain - quiet - 12.0).abs() < 2.0,
        "{plain} dB lowered to {quiet} dB"
    );
    assert!(
        (loud - plain - 6.0).abs() < 2.0,
        "{plain} dB raised to {loud} dB"
    );
}

#[test]
fn an_audio_fade_in_starts_nearly_silent() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 72);
    s.fade(clip, 12, 0);
    let out = s.render_h264(dir.path(), "out.mp4");

    let start = mean_volume(&out, 0.0, 0.1);
    let later = mean_volume(&out, 1.0, 0.5);
    assert!(
        later - start > 10.0,
        "first 100 ms {start} dB, later {later} dB"
    );
}

#[test]
fn an_audio_fade_out_ends_nearly_silent() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 72);
    s.fade(clip, 0, 12);
    let out = s.render_h264(dir.path(), "out.mp4");

    let end = mean_volume(&out, 2.85, 0.1);
    let before = mean_volume(&out, 1.0, 0.5);
    assert!(
        before - end > 10.0,
        "before {before} dB, last 100 ms {end} dB"
    );
}

#[test]
fn panning_all_the_way_left_silences_the_right_channel() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 72);
    s.effect(clip, Effect::Pan { balance: -1000 });
    let out = s.render_h264(dir.path(), "out.mp4");

    let left = mean_volume_through(&out, 0.2, 2.0, "pan=mono|c0=c0,volumedetect");
    let right = mean_volume_through(&out, 0.2, 2.0, "pan=mono|c0=c1,volumedetect");
    assert!(left > -40.0, "left still sounds: {left} dB");
    assert!(right < -60.0, "right is silent: {right} dB");
}

#[test]
fn the_loudness_effect_moves_the_sound_toward_its_target() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 5);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.sound(media, 0, 120);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    let target = -14.0;
    s.effect(
        clip,
        Effect::Loudness {
            target_lufs: (target * 1000.0) as Milli,
        },
    );
    let normalised = s.render_h264(dir.path(), "normalised.mp4");

    let before = integrated_loudness(&plain);
    let after = integrated_loudness(&normalised);
    assert!(
        (after - target).abs() < (before - target).abs(),
        "target {target}: {before} LUFS became {after} LUFS"
    );
}

// ---- picture effects ----

#[test]
fn raising_the_brightness_raises_the_luma() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let grey = colour(dir.path(), "grey.mp4", "gray", 2);
    let mut s = scene();
    let media = s.import(&grey);
    let clip = s.picture(media, s.v1, 0, 24);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    s.effect(
        clip,
        Effect::Color {
            brightness: 300,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        },
    );
    let bright = s.render_h264(dir.path(), "bright.mp4");

    let (before, after) = (luma_at(&plain, 0.5), luma_at(&bright, 0.5));
    assert!(after > before + 40, "{before} became {after}");
}

#[test]
fn removing_all_the_saturation_leaves_equal_red_green_and_blue() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let mut s = scene();
    let media = s.import(&red);
    let clip = s.picture(media, s.v1, 0, 24);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    s.effect(
        clip,
        Effect::Color {
            brightness: 0,
            contrast: 1000,
            saturation: 0,
            gamma: 1000,
        },
    );
    let grey = s.render_h264(dir.path(), "grey.mp4");

    let [r, g, b] = rgb_at(&plain, 0.5, 160, 90);
    assert!(
        r > 180 && g < 80 && b < 80,
        "red to begin with: {r} {g} {b}"
    );
    let [r, g, b] = rgb_at(&grey, 0.5, 160, 90);
    assert!(
        r.abs_diff(g) <= 12 && g.abs_diff(b) <= 12,
        "grey: {r} {g} {b}"
    );
}

#[test]
fn a_blur_softens_a_hard_edge() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let edge = hard_edge(dir.path());
    let mut s = scene();
    let media = s.import(&edge);
    let clip = s.picture(media, s.v1, 0, 24);
    let sharp = s.render_h264(dir.path(), "sharp.mp4");
    s.effect(clip, blur(8000));
    let soft = s.render_h264(dir.path(), "soft.mp4");

    // Four pixels either side of the edge at x = 160.
    let (left, right) = (156, 164);
    assert!(
        gray_at(&sharp, 0.5, left, 90) < 40,
        "black left of the edge"
    );
    assert!(gray_at(&sharp, 0.5, right, 90) > 215, "white right of it");
    let (soft_left, soft_right) = (
        gray_at(&soft, 0.5, left, 90),
        gray_at(&soft, 0.5, right, 90),
    );
    assert!(
        (45..=200).contains(&soft_left),
        "grey where it was black: {soft_left}"
    );
    assert!(
        (60..=215).contains(&soft_right),
        "grey where it was white: {soft_right}"
    );
    assert!(soft_right > soft_left, "still lighter on the right");
}

#[test]
fn a_chroma_key_shows_the_track_under_the_keyed_colour() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let green = colour(dir.path(), "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 24);
    let top = s.picture(over, v2, 0, 24);
    let unkeyed = s.render_h264(dir.path(), "unkeyed.mp4");
    s.effect(
        top,
        Effect::ChromaKey {
            color: Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        },
    );
    let keyed = s.render_h264(dir.path(), "keyed.mp4");

    let [r, g, _] = rgb_at(&unkeyed, 0.5, 160, 90);
    assert!(g > 150 && r < 90, "green covers red: {r} {g}");
    let [r, g, _] = rgb_at(&keyed, 0.5, 160, 90);
    assert!(r > 180 && g < 90, "red shows through green: {r} {g}");
}

/// What a baked 3D layer is: ProRes 4444 with alpha, a flat green on the right half of
/// the frame and nothing at all on the left.
fn half_transparent_prores(dir: &Path) -> PathBuf {
    let graph = "color=c=0x00FF00:s=320x180:r=24:d=2,format=rgba,\
                 geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='if(lt(X,160),0,255)'";
    make(
        dir,
        "layer.mov",
        &[
            "-f",
            "lavfi",
            "-i",
            graph,
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4444",
            "-pix_fmt",
            "yuva444p10le",
        ],
    )
}

#[test]
fn the_alpha_of_a_prores_4444_clip_shows_the_track_under_it() {
    require_ffmpeg!();
    if !has_encoder("prores_ks") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let layer = half_transparent_prores(dir.path());
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&layer));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 24);
    s.picture(over, v2, 0, 24);
    let out = s.render_h264(dir.path(), "out.mp4");

    let [r, g, _] = rgb_at(&out, 0.5, 80, 90);
    assert!(
        r > 180 && g < 90,
        "red through the transparent half: {r} {g}"
    );
    let [r, g, _] = rgb_at(&out, 0.5, 240, 90);
    assert!(
        g > 150 && r < 90,
        "green where the layer is opaque: {r} {g}"
    );
}

#[test]
fn a_lookup_table_is_applied() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 2);
    let lut = inverting_lut(dir.path());
    let mut s = scene();
    let media = s.import(&white);
    let clip = s.picture(media, s.v1, 0, 24);
    s.effect(
        clip,
        Effect::Lut {
            path: lut.to_str().unwrap().into(),
        },
    );
    let out = s.render_h264(dir.path(), "out.mp4");
    assert!(luma_at(&out, 0.5) < 40, "white came out as its opposite");
}

#[test]
fn every_picture_effect_and_every_sound_effect_at_once_is_accepted_by_ffmpeg() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 3);
    let lut = inverting_lut(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    let clips = s.place(
        media,
        TrackChoice::Track(s.v1),
        TrackChoice::Track(s.a1),
        0,
        0,
        48,
    );
    let (video, audio) = (clips[0], clips[1]);
    for effect in [
        Effect::Deinterlace,
        Effect::Denoise { strength: 500 },
        Effect::Stabilize,
        Effect::Color {
            brightness: 100,
            contrast: 1100,
            saturation: 900,
            gamma: 1200,
        },
        Effect::Lut {
            path: lut.to_str().unwrap().into(),
        },
        blur(2000),
        Effect::Sharpen { amount: 1500 },
        Effect::ChromaKey {
            color: Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        },
    ] {
        s.effect(video, effect);
    }
    s.effect(audio, Effect::Pan { balance: 300 });
    s.effect(
        audio,
        Effect::Loudness {
            target_lufs: -16_000,
        },
    );
    s.speed(video, 1500);
    s.fade(video, 6, 6);
    s.gain(audio, -3000);
    let out = s.render_h264(dir.path(), "out.mp4");
    let json = probe_json(&out);
    assert_eq!(stream_of(&json, "video")["codec_name"], "h264");
    assert_eq!(stream_of(&json, "audio")["codec_name"], "aac");
}

// ---- ranges and stills ----

#[test]
fn a_range_renders_that_part_of_the_timeline_and_nothing_else() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // Black, white, then grey, each for a second, starting a half second in.
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white", "gray"]);
    let mut s = scene();
    let media = s.import(&source);
    s.picture(media, s.v1, 12, 72);
    let full = s.render_h264(dir.path(), "full.mp4");

    // On the timeline: gap to 12, black to 36, white to 60, grey to 84.
    let start = 40;
    let settings = RenderSettings {
        range: Some(FrameRange { start, end: 70 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let ranged = dir.path().join("ranged.mp4");
    let plan = s.render(&settings, &ranged);
    assert_eq!(plan.duration_frames, 30);
    assert_eq!(plan.duration_us, 1_250_000);

    let length = seconds(&probe(&ranged));
    assert!((1.2..=1.35).contains(&length), "{length} s");
    assert!(luma_at(&ranged, 0.0) > 200, "begins on white");
    // Frames well inside each colour, so a frame either way would not matter.
    for k in [2, 8, 14, 24, 28] {
        let inside = (f64::from(k) + 0.5) / 24.0;
        let on_timeline = (f64::from(start as i32 + k) + 0.5) / 24.0;
        let (a, b) = (luma_at(&ranged, inside), luma_at(&full, on_timeline));
        assert!(
            near(a, b, 15),
            "frame {k} of the range: {a}, on the timeline {b}"
        );
    }
}

#[test]
fn a_range_keeps_the_sound_that_goes_with_its_picture() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = with_tone(dir.path(), "tone.mp4", 4);
    let mut s = scene();
    let media = s.import(&source);
    s.place(
        media,
        TrackChoice::Track(s.v1),
        TrackChoice::Track(s.a1),
        0,
        0,
        96,
    );
    let settings = RenderSettings {
        range: Some(FrameRange { start: 24, end: 48 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let out = dir.path().join("ranged.mp4");
    s.render(&settings, &out);
    let audio = stream_seconds(&out, "a:0");
    assert!((0.95..=1.1).contains(&audio), "{audio} s");
    assert!(mean_volume(&out, 0.1, 0.8) > -40.0);
}

#[test]
fn a_still_is_a_png_whose_luma_is_the_frame_it_was_taken_from() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white"]);
    let mut s = scene();
    let media = s.import(&source);
    s.picture(media, s.v1, 0, 48);

    for (frame, white) in [(6, false), (36, true)] {
        let png = dir.path().join(format!("frame-{frame}.png"));
        let args = still_plan(s.project(), s.project().first_sequence(), frame, &png).unwrap();
        run_args(&args);
        let bytes = std::fs::read(&png).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "a PNG");
        let asset = probe(&png);
        let video = asset.video.unwrap();
        assert_eq!((video.width, video.height), (320, 180));
        let luma = luma_at(&png, 0.0);
        if white {
            assert!(luma > 200, "frame {frame}: {luma}");
        } else {
            assert!(luma < 30, "frame {frame}: {luma}");
        }
    }
}

#[test]
fn a_still_can_be_a_jpeg() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 2);
    let mut s = scene();
    let media = s.import(&white);
    s.picture(media, s.v1, 0, 24);
    let jpg = dir.path().join("frame.jpg");
    let args = still_plan(s.project(), s.project().first_sequence(), 10, &jpg).unwrap();
    run_args(&args);
    let bytes = std::fs::read(&jpg).unwrap();
    assert_eq!(&bytes[..2], b"\xFF\xD8", "a JPEG");
    assert!(luma_at(&jpg, 0.0) > 200);
}

#[test]
fn a_still_of_a_gap_is_black() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 2);
    let mut s = scene();
    let media = s.import(&white);
    s.picture(media, s.v1, 24, 24);
    let png = dir.path().join("gap.png");
    let args = still_plan(s.project(), s.project().first_sequence(), 5, &png).unwrap();
    run_args(&args);
    assert!(luma_at(&png, 0.0) < 30);
}

#[test]
fn a_still_of_a_retimed_clip_is_the_frame_the_render_shows_there() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = colours_in_turn(dir.path(), "turn.mp4", &["black", "white"]);
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.picture(media, s.v1, 0, 48);
    s.speed(clip, 2000);
    // At 2x the clip is 24 frames and turns white at frame 12.
    for (frame, white) in [(4, false), (18, true)] {
        let png = dir.path().join(format!("frame-{frame}.png"));
        let args = still_plan(s.project(), s.project().first_sequence(), frame, &png).unwrap();
        run_args(&args);
        let luma = luma_at(&png, 0.0);
        assert_eq!(luma > 128, white, "frame {frame}: {luma}");
    }
}

// ---- codecs, encoders and metadata ----

fn short_cut(dir: &Path) -> Scene {
    let source = with_tone(dir, "tone.mp4", 2);
    let mut s = scene();
    let media = s.import(&source);
    s.place(
        media,
        TrackChoice::Track(s.v1),
        TrackChoice::Track(s.a1),
        0,
        0,
        24,
    );
    s
}

#[test]
fn each_codec_writes_the_stream_it_names() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let s = short_cut(dir.path());
    for (codec, video, audio, profile) in [
        (VideoCodec::H264, "h264", "aac", None),
        (VideoCodec::Hevc, "hevc", "aac", None),
        (VideoCodec::ProRes422Hq, "prores", "pcm_s24le", Some("HQ")),
        (
            VideoCodec::ProRes422Proxy,
            "prores",
            "pcm_s24le",
            Some("Proxy"),
        ),
    ] {
        if codec == VideoCodec::Hevc && !has_encoder("libx265") {
            eprintln!("skipping HEVC: this ffmpeg has no libx265");
            continue;
        }
        let out = dir.path().join(format!("{codec:?}.{}", codec.extension()));
        s.render(&RenderSettings::new(codec), &out);
        let json = probe_json(&out);
        let stream = stream_of(&json, "video");
        assert_eq!(stream["codec_name"], video, "{codec:?}");
        assert_eq!(stream["width"], 320);
        if let Some(profile) = profile {
            assert_eq!(stream["profile"], profile, "{codec:?}");
        }
        assert_eq!(stream_of(&json, "audio")["codec_name"], audio, "{codec:?}");
        let length = seconds(&probe(&out));
        assert!((0.95..=1.1).contains(&length), "{codec:?}: {length} s");
    }
}

#[test]
fn a_hevc_file_is_tagged_hvc1_for_quicktime() {
    require_ffmpeg!();
    if !has_encoder("libx265") {
        eprintln!("skipping HEVC: this ffmpeg has no libx265");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = short_cut(dir.path());
    let out = dir.path().join("hevc.mp4");
    s.render(&RenderSettings::new(VideoCodec::Hevc), &out);
    let json = probe_json(&out);
    assert_eq!(stream_of(&json, "video")["codec_tag_string"], "hvc1");
}

#[test]
fn the_quality_changes_the_size_of_the_file() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = busy(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    s.picture(media, s.v1, 0, 48);
    let mut sizes = Vec::new();
    for quality in [Quality::Draft, Quality::Standard, Quality::High] {
        let out = dir.path().join(format!("{quality:?}.mp4"));
        let settings = RenderSettings {
            quality,
            ..RenderSettings::new(VideoCodec::H264)
        };
        s.render(&settings, &out);
        sizes.push(std::fs::metadata(&out).unwrap().len());
    }
    assert!(
        sizes[0] < sizes[1] && sizes[1] < sizes[2],
        "draft, standard, high: {sizes:?}"
    );
}

#[test]
fn the_hardware_encoder_is_used_where_the_machine_has_one() {
    require_ffmpeg!();
    if !cfg!(target_os = "macos") {
        eprintln!("skipping hardware: not a Mac");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = short_cut(dir.path());
    for (codec, encoder, name) in [
        (VideoCodec::H264, "h264_videotoolbox", "h264"),
        (VideoCodec::Hevc, "hevc_videotoolbox", "hevc"),
    ] {
        if !has_encoder(encoder) {
            eprintln!("skipping {encoder}: not in this ffmpeg build");
            continue;
        }
        let out = dir.path().join(format!("hardware-{name}.mp4"));
        let settings = RenderSettings {
            encoder: Encoder::Hardware,
            ..RenderSettings::new(codec)
        };
        match s.try_render(&settings, &out) {
            Ok(_) => {
                let json = probe_json(&out);
                assert_eq!(stream_of(&json, "video")["codec_name"], name);
                eprintln!("ran {encoder} and verified the file");
            }
            // A machine without a video session (a CI runner with no GPU) cannot start
            // the encoder, which says nothing about the plan.
            Err(why) => eprintln!("skipping {encoder}: it would not start here: {why}"),
        }
    }
}

#[test]
fn a_title_and_a_start_timecode_are_written_into_the_file() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let s = short_cut(dir.path());
    for codec in [VideoCodec::H264, VideoCodec::ProRes422Hq] {
        let out = dir
            .path()
            .join(format!("tagged-{codec:?}.{}", codec.extension()));
        let settings = RenderSettings {
            title: Some("  The Final Cut  ".into()),
            start_timecode: Some("01:00:00:00".into()),
            ..RenderSettings::new(codec)
        };
        s.render(&settings, &out);
        let json = probe_json(&out);
        assert_eq!(
            json["format"]["tags"]["title"], "The Final Cut",
            "{codec:?}"
        );
        assert!(
            json.to_string().contains("01:00:00:00"),
            "{codec:?} timecode: {json}"
        );
    }
}

#[test]
fn a_file_with_neither_title_nor_timecode_carries_neither() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let s = short_cut(dir.path());
    let out = dir.path().join("plain.mp4");
    s.render(&RenderSettings::new(VideoCodec::H264), &out);
    let json = probe_json(&out);
    assert!(json["format"]["tags"].get("title").is_none(), "{json}");
    assert!(!json.to_string().contains("timecode"), "{json}");
}

/// A retimed clip is held to its own length on the timeline.
///
/// Its media is read rounded up to a whole frame, and slowed to a tenth of its speed
/// that one extra frame is ten on the timeline, which used to run on past the clip
/// into whatever came after it.
#[test]
fn a_slowed_clip_does_not_run_on_past_its_own_end() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let white = colour(dir.path(), "white.mp4", "white", 2);
    let format = SequenceFormat {
        width: 320,
        height: 180,
        ..SequenceFormat::default()
    };
    let mut editor = Editor::new(Project::new("Bound", format));
    let asset = probe(&white);
    let media_id = asset.id;
    editor
        .apply(&EditCommand::ImportMedia {
            assets: vec![asset],
        })
        .unwrap();
    let sequence_id = editor.project().first_sequence().id;
    let v1 = editor.project().first_sequence().tracks[0].id;
    let place = |start, duration| EditCommand::InsertMedia {
        sequence_id,
        media_id,
        start,
        source_start: 0,
        duration: Some(duration),
        video_track: TrackChoice::Track(v1),
        audio_track: TrackChoice::Skip,
    };
    // One frame of white at frame 0, slowed to a tenth: it would like to be ten frames
    // long, and is given three. A second clip far along only makes the timeline long
    // enough to see the gap after the first.
    editor.apply(&place(0, 1)).unwrap();
    editor.apply(&place(72, 24)).unwrap();
    let slowed = editor.project().first_sequence().tracks[0].clips[0].id;
    editor
        .apply(&EditCommand::SetClipsSpeed {
            clip_ids: vec![slowed],
            speed: 100,
        })
        .unwrap();
    editor
        .apply(&EditCommand::TrimClip {
            clip_id: slowed,
            edge: ClipEdge::End,
            frame: 3,
        })
        .unwrap();
    assert_eq!(
        editor.project().first_sequence().tracks[0].clips[0].duration,
        3
    );

    let output = dir.path().join("out.mp4");
    let render = plan(
        editor.project(),
        editor.project().first_sequence(),
        &RenderSettings::new(VideoCodec::H264),
        &output,
    )
    .unwrap();
    let args: Vec<&str> = render.args.iter().map(String::as_str).collect();
    run("ffmpeg", &args);

    assert!(
        luma_at(&output, 1.0 / 24.0) > 200,
        "the clip itself is white"
    );
    // Frame 6 is in the gap. Unbounded, the stretched frame was still showing here.
    assert!(
        luma_at(&output, 6.5 / 24.0) < 40,
        "the slowed clip ran on into the gap after it"
    );
}

/// Two shots from one file of red then blue, cut together and dissolved across the cut.
fn dissolved(dir: &Path, frames: Frame) -> (Editor, PathBuf) {
    joined(dir, frames, TransitionKind::CrossDissolve, 48, None)
}

/// Red then blue with a transition into the blue. `red_length` is how much of the
/// red's four seconds is used: all 96 frames leaves it nothing to be held on from.
fn joined(
    dir: &Path,
    frames: Frame,
    kind: TransitionKind,
    red_length: Frame,
    range: Option<FrameRange>,
) -> (Editor, PathBuf) {
    let red = colour(dir, "red.mp4", "red", 4);
    let blue = colour(dir, "blue.mp4", "blue", 4);
    let format = SequenceFormat {
        width: 320,
        height: 180,
        ..SequenceFormat::default()
    };
    let mut editor = Editor::new(Project::new("Dissolve", format));
    let (red, blue) = (probe(&red), probe(&blue));
    let (red_id, blue_id) = (red.id, blue.id);
    editor
        .apply(&EditCommand::ImportMedia {
            assets: vec![red, blue],
        })
        .unwrap();
    let sequence_id = editor.project().first_sequence().id;
    let v1 = editor.project().first_sequence().tracks[0].id;
    // Each shot uses the first two seconds of four, so the red one has media left
    // after its end to be held on.
    for (media_id, start, duration) in [(red_id, 0, red_length), (blue_id, red_length, 48)] {
        editor
            .apply(&EditCommand::InsertMedia {
                sequence_id,
                media_id,
                start,
                source_start: 0,
                duration: Some(duration),
                video_track: TrackChoice::Track(v1),
                audio_track: TrackChoice::Skip,
            })
            .unwrap();
    }
    let incoming = editor.project().first_sequence().tracks[0].clips[1].id;
    editor
        .apply(&EditCommand::SetClipsTransition {
            clip_ids: vec![incoming],
            frames,
            kind: Some(kind),
            align: None,
        })
        .unwrap();
    let output = dir.join("out.mp4");
    let render = plan(
        editor.project(),
        editor.project().first_sequence(),
        &RenderSettings {
            range,
            ..RenderSettings::new(VideoCodec::H264)
        },
        &output,
    )
    .unwrap();
    let args: Vec<&str> = render.args.iter().map(String::as_str).collect();
    run("ffmpeg", &args);
    (editor, output)
}

#[test]
fn a_dissolve_mixes_the_two_shots_across_the_cut_rather_than_fading_through_black() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (_, output) = dissolved(dir.path(), 24);
    let at = |frame: f64| rgb_at(&output, frame / 24.0, 160, 90);

    // Before the cut, the first shot alone.
    let [r, _, b] = at(40.5);
    assert!(r > 180 && b < 60, "still red before the cut: {r} {b}");
    // Half way through the dissolve, both at once. A fade through black would have
    // almost nothing of either here; a cut would have none of the red.
    let [r, _, b] = at(60.5);
    assert!(
        r > 70 && b > 70,
        "a mix of red and blue mid dissolve: {r} {b}"
    );
    // After it, the second shot alone.
    let [r, _, b] = at(80.5);
    assert!(r < 60 && b > 180, "blue once the dissolve is done: {r} {b}");
}

#[test]
fn moving_the_clips_apart_turns_a_dissolve_back_into_a_fade() {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, _) = dissolved(dir.path(), 24);
    let incoming = editor.project().first_sequence().tracks[0].clips[1].id;
    editor
        .apply(&EditCommand::MoveClip {
            clip_id: incoming,
            start: 96,
            track_id: None,
        })
        .unwrap();
    let clip = &editor.project().first_sequence().tracks[0].clips[1];
    assert!(
        clip.transition_in.is_none(),
        "nothing ends where it begins any more"
    );
    assert_eq!(clip.fade_in, 24, "the fade itself is kept");
}

#[test]
fn a_wipe_shows_one_shot_on_each_side_of_an_edge_that_crosses_the_frame() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (_, output) = joined(dir.path(), 24, TransitionKind::WipeLeft, 48, None);
    let at = |frame: f64, x: u32| rgb_at(&output, frame / 24.0, x, 90);

    let [r, _, b] = at(40.5, 280);
    assert!(r > 180 && b < 60, "all red before the cut: {r} {b}");
    // Half way, the edge is in the middle: the blue has come in from the right.
    let [r, _, b] = at(60.5, 40);
    assert!(r > 180 && b < 60, "still red on the left mid wipe: {r} {b}");
    let [r, _, b] = at(60.5, 280);
    assert!(r < 60 && b > 180, "blue on the right mid wipe: {r} {b}");
    // A quarter of the way, the edge has only reached three quarters across.
    let [r, _, b] = at(54.5, 200);
    assert!(
        r > 180 && b < 60,
        "the edge has not reached here yet: {r} {b}"
    );
    let [r, _, b] = at(80.5, 40);
    assert!(r < 60 && b > 180, "all blue once it is done: {r} {b}");
}

#[test]
fn a_range_that_opens_part_way_through_a_wipe_opens_with_the_edge_where_it_had_got_to() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let range = Some(FrameRange { start: 60, end: 72 });
    let (_, output) = joined(dir.path(), 24, TransitionKind::WipeLeft, 48, range);
    let [r, _, b] = rgb_at(&output, 0.5 / 24.0, 40, 90);
    assert!(
        r > 180 && b < 60,
        "red on the left of the first frame: {r} {b}"
    );
    let [r, _, b] = rgb_at(&output, 0.5 / 24.0, 280, 90);
    assert!(r < 60 && b > 180, "blue on the right of it: {r} {b}");
}

#[test]
fn a_dip_to_black_goes_dark_between_the_two_shots() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (_, output) = joined(dir.path(), 24, TransitionKind::DipToBlack, 48, None);
    let [r, _, b] = rgb_at(&output, 60.5 / 24.0, 160, 90);
    assert!(r < 90 && b < 90, "dark in the middle of the dip: {r} {b}");
    let [r, _, b] = rgb_at(&output, 80.5 / 24.0, 160, 90);
    assert!(r < 60 && b > 180, "blue once it is done: {r} {b}");
}

#[test]
fn a_transition_with_no_media_left_to_come_from_holds_the_last_frame() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // The red is used to its last frame, so there is nothing after it to play.
    for kind in [TransitionKind::CrossDissolve, TransitionKind::WipeLeft] {
        let (editor, output) = joined(dir.path(), 24, kind, 96, None);
        let clip = &editor.project().first_sequence().tracks[0].clips[1];
        assert_eq!((clip.start, clip.fade_in), (96, 24));
        let [r, _, _] = rgb_at(&output, 102.5 / 24.0, 40, 90);
        assert!(r > 90, "{kind:?}: the red is still there to come from: {r}");
    }
}

// ---- placement in time ----

#[test]
fn a_clip_starts_on_the_frame_it_is_placed_at_and_not_the_one_before() {
    require_ffmpeg!();
    // Twenty frames at 24 a second is 0.8333... seconds, which no decimal says exactly.
    // Written to six places it is a hair short of twenty ticks, and a timestamp that
    // is cut off rather than rounded put the clip on frame nineteen.
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let green = colour(dir.path(), "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 48);
    s.picture(over, v2, 20, 20);
    let out = s.render_h264(dir.path(), "out.mp4");
    let green_at = |frame: f64| {
        let [r, g, _] = rgb_at(&out, frame / 24.0, 160, 90);
        g > 150 && r < 100
    };
    assert!(!green_at(19.0), "not yet at frame nineteen");
    assert!(green_at(20.0), "there at frame twenty");
    assert!(green_at(39.0), "still there on its last frame");
    assert!(!green_at(40.0), "and gone on the frame after");
}

// ---- text ----

/// Whether this FFmpeg can draw text at all: `drawtext` needs a build with FreeType,
/// and a font to draw in.
fn can_draw_text() -> bool {
    have("ffmpeg")
        && have("ffprobe")
        && run("ffmpeg", &["-hide_banner", "-filters"]).contains(" drawtext ")
        && studio_core::export::render::title_font().is_some()
}

fn title(text: &str, plate: Milli) -> Effect {
    Effect::Text {
        text: text.into(),
        size: 200,
        color: Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
        x: 500,
        y: 500,
        plate,
        font: None,
    }
}

/// How many pixels of the frame at `seconds` are close to white.
fn white_pixels(path: &Path, seconds: f64) -> usize {
    frame_bytes(path, seconds, "format=rgb24", "rgb24")
        .chunks(3)
        .filter(|p| p.iter().all(|&c| c > 200))
        .count()
}

#[test]
fn text_is_drawn_on_the_picture() {
    if !can_draw_text() {
        eprintln!("skipping: this ffmpeg cannot draw text");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let black = colour(dir.path(), "black.mp4", "black", 2);
    let mut s = scene();
    let media = s.import(&black);
    let clip = s.picture(media, s.v1, 0, 24);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    s.effect(clip, title("TITLE", 0));
    let titled = s.render_h264(dir.path(), "titled.mp4");

    assert_eq!(white_pixels(&plain, 0.5), 0);
    let lit = white_pixels(&titled, 0.5);
    assert!(lit > 200, "white lettering on black: {lit} pixels");
    // Centred, so the corners are still what they were.
    assert!(gray_at(&titled, 0.5, 4, 4) < 30);
}

#[test]
fn a_title_is_drawn_in_the_font_it_names() {
    // Found by family among what is installed, which this checks where it knows what
    // is installed: every Mac has Courier New, and its letters are far wider and
    // thinner than the default font's.
    if !can_draw_text() || !cfg!(target_os = "macos") {
        eprintln!("skipping: needs drawtext and a font known to be installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let black = colour(dir.path(), "black.mp4", "black", 2);
    let mut s = scene();
    let media = s.import(&black);
    let clip = s.picture(media, s.v1, 0, 24);
    s.effect(clip, title("TITLE", 0));
    let default = white_pixels(&s.render_h264(dir.path(), "default.mp4"), 0.5);
    let Effect::Text {
        text,
        size,
        color,
        x,
        y,
        plate,
        ..
    } = title("TITLE", 0)
    else {
        unreachable!()
    };
    s.effect(
        clip,
        Effect::Text {
            text,
            size,
            color,
            x,
            y,
            plate,
            font: Some("Courier New".into()),
        },
    );
    let named = white_pixels(&s.render_h264(dir.path(), "named.mp4"), 0.5);
    assert!(named > 200, "the title is still drawn: {named} pixels");
    assert!(
        default.abs_diff(named) > default / 10,
        "another font is another shape: {default} then {named}"
    );
}

#[test]
fn text_is_handed_to_ffmpeg_exactly_as_written_whatever_it_contains() {
    if !can_draw_text() {
        eprintln!("skipping: this ffmpeg cannot draw text");
        return;
    }
    // Each of these means something to the filter graph, to the filter, or to
    // drawtext's own expansion. A file of the same words is read with no escaping at
    // all, so a render from the file is what the words really look like, and the
    // render from the escaped option has to be the same picture.
    let awkward = [
        "It's 5:30, [ok]; a,b",
        "100% %{pts} \\n C:\\dir",
        "two\nlines",
        " 'quoted' \"double\" ",
        "a\\'b\\\\c ]]';;,,::",
        "日本語 émoji-free ünïcode",
    ];
    for (index, words) in awkward.iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let black = colour(dir.path(), "black.mp4", "black", 1);
        let mut s = scene();
        let media = s.import(&black);
        let clip = s.picture(media, s.v1, 0, 12);
        s.effect(
            clip,
            Effect::Text {
                text: (*words).into(),
                size: 120,
                color: Rgb {
                    r: 255,
                    g: 255,
                    b: 255,
                },
                x: 500,
                y: 500,
                plate: 0,
                font: None,
            },
        );
        let escaped = dir.path().join("escaped.mp4");
        let plan = s.render(&RenderSettings::new(VideoCodec::H264), &escaped);

        let file = dir.path().join("words.txt");
        std::fs::write(&file, words).unwrap();
        let from_file = dir.path().join("from_file.mp4");
        let args: Vec<String> = plan
            .retargeted(&from_file)
            .args
            .iter()
            .map(
                |arg| match (arg.find(":text="), arg.find(":expansion=none")) {
                    (Some(from), Some(to)) if arg.contains("drawtext=") => {
                        format!("{}:textfile={}{}", &arg[..from], file.display(), &arg[to..])
                    }
                    _ => arg.clone(),
                },
            )
            .collect();
        assert!(
            args.iter().any(|a| a.contains("textfile=")),
            "the comparison render reads the file"
        );
        run_args(&args);

        let ours = frame_bytes(&escaped, 0.2, "format=gray", "gray");
        let truth = frame_bytes(&from_file, 0.2, "format=gray", "gray");
        assert!(
            truth.iter().any(|&p| p > 200),
            "case {index} draws something"
        );
        assert!(
            ours == truth,
            "case {index} is not what was written: {words:?}"
        );
    }
}

#[test]
fn text_stays_on_a_keyed_clip_and_its_plate_darkens_what_is_behind_it() {
    if !can_draw_text() {
        eprintln!("skipping: this ffmpeg cannot draw text");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let green = colour(dir.path(), "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 24);
    let top = s.picture(over, v2, 0, 24);
    s.effect(
        top,
        Effect::ChromaKey {
            color: Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        },
    );
    s.effect(top, title("KEYED", 0));
    let keyed = s.render_h264(dir.path(), "keyed.mp4");
    // The green is gone and the red under it shows, but the lettering, drawn after
    // the key, is still there over the red.
    let [r, g, _] = rgb_at(&keyed, 0.5, 6, 6);
    assert!(r > 180 && g < 90, "red in the corner: {r} {g}");
    assert!(
        white_pixels(&keyed, 0.5) > 200,
        "lettering survives the key"
    );

    s.effect(top, title("KEYED", 1000));
    let plated = s.render_h264(dir.path(), "plated.mp4");
    // Just left of the lettering's middle row there is plate where there was red.
    let dark = frame_bytes(&plated, 0.5, "format=rgb24", "rgb24")
        .chunks(3)
        .filter(|p| p.iter().all(|&c| c < 40))
        .count();
    assert!(dark > 500, "a solid plate behind the lettering: {dark}");
}

// ---- bitrate and keyframes ----

#[test]
fn a_bitrate_sets_the_size_of_the_file_and_an_interval_sets_its_keyframes() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = busy(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    s.picture(media, s.v1, 0, 48);
    let size = |kbps: u32, name: &str| {
        let out = dir.path().join(name);
        let settings = RenderSettings {
            video_kbps: Some(kbps),
            keyframe_interval: Some(12),
            ..RenderSettings::new(VideoCodec::H264)
        };
        s.render(&settings, &out);
        (std::fs::metadata(&out).unwrap().len(), out)
    };
    let (small, _) = size(150, "small.mp4");
    let (large, out) = size(1500, "large.mp4");
    assert!(
        large > small * 3,
        "ten times the rate is a much larger file: {small} then {large}"
    );
    // Two seconds at 24 frames with a keyframe at least every twelve: four or more.
    let kinds = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=pict_type",
            "-of",
            "csv=p=0",
            out.to_str().unwrap(),
        ],
    );
    let keyframes = kinds.lines().filter(|l| l.trim().starts_with('I')).count();
    assert!(keyframes >= 4, "{keyframes} keyframes in 48 frames");
}

// ---- contact sheets and copies ----

#[test]
fn a_contact_sheet_is_a_grid_of_frames_and_a_copy_is_the_same_stream() {
    require_ffmpeg!();
    use studio_core::analysis::{contact_sheet_args, copy_args, Window};
    let dir = tempfile::tempdir().unwrap();
    let source = busy(dir.path());
    let window = Window {
        start_us: Some(500_000),
        duration_us: Some(1_000_000),
    };
    let sheet = dir.path().join("sheet.jpg");
    let args = contact_sheet_args(
        source.to_str().unwrap(),
        window,
        6,
        160,
        sheet.to_str().unwrap(),
    );
    run_args(&args);
    // Six frames, three across and two down, each 160 wide and 90 tall.
    let video = probe_json(&sheet);
    let stream = stream_of(&video, "video");
    assert_eq!(
        (stream["width"].as_u64(), stream["height"].as_u64()),
        (Some(480), Some(180))
    );

    let copy = dir.path().join("copy.mp4");
    run_args(&copy_args(
        source.to_str().unwrap(),
        window,
        copy.to_str().unwrap(),
    ));
    let copied = probe_json(&copy);
    let original = probe_json(&source);
    let (a, b) = (stream_of(&copied, "video"), stream_of(&original, "video"));
    // Not re-encoded: the same codec, profile and size, and about the second asked
    // for (from the keyframe before, so it may be longer but never much shorter).
    assert_eq!(a["codec_name"], b["codec_name"]);
    assert_eq!(a["profile"], b["profile"]);
    assert_eq!(
        (a["width"].clone(), a["height"].clone()),
        (b["width"].clone(), b["height"].clone())
    );
    let length = stream_seconds(&copy, "v:0");
    assert!((0.9..=2.0).contains(&length), "about a second: {length}");
}

// ---- curves, colour space and masks ----

#[test]
fn a_tone_curve_moves_the_part_of_the_range_it_is_told_to() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let grey = colour(dir.path(), "grey.mp4", "0x808080", 2);
    let mut s = scene();
    let media = s.import(&grey);
    let clip = s.picture(media, s.v1, 0, 24);
    let plain = luma_at(&s.render_h264(dir.path(), "plain.mp4"), 0.5);
    let curve = |shadows, midtones, highlights| Effect::Curves {
        shadows,
        midtones,
        highlights,
        red: Tone::default(),
        green: Tone::default(),
        blue: Tone::default(),
    };
    s.effect(clip, curve(0, 1000, 0));
    let lifted = luma_at(&s.render_h264(dir.path(), "lifted.mp4"), 0.5);
    assert!(
        lifted > plain + 25,
        "mid grey lifted: {plain} then {lifted}"
    );
    s.effect(clip, curve(0, -1000, 0));
    let lowered = luma_at(&s.render_h264(dir.path(), "lowered.mp4"), 0.5);
    assert!(
        lowered + 25 < plain,
        "mid grey lowered: {plain} then {lowered}"
    );
    // The highlights are not where mid grey is, so moving them barely moves it.
    s.effect(clip, curve(0, 0, 1000));
    let bright_only = luma_at(&s.render_h264(dir.path(), "bright.mp4"), 0.5);
    assert!(
        bright_only.abs_diff(plain) < lifted.abs_diff(plain),
        "highlights move mid grey less than midtones do: {bright_only} against {lifted}"
    );
}

#[test]
fn a_source_in_another_colour_space_is_converted_and_still_renders() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = busy(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.picture(media, s.v1, 0, 24);
    let plain = s.render_h264(dir.path(), "plain.mp4");
    let before = frame_bytes(&plain, 0.5, "format=rgb24", "rgb24");
    let mut spaces = vec![
        SourceSpace::Rec601Ntsc,
        SourceSpace::Rec601Pal,
        SourceSpace::Rec2020,
    ];
    // Tone mapping needs zscale, which not every build has.
    if run("ffmpeg", &["-hide_banner", "-filters"]).contains(" zscale ") {
        spaces.extend([SourceSpace::Rec2020Hlg, SourceSpace::Rec2020Pq]);
    }
    for from in spaces {
        s.effect(clip, Effect::ColorSpace { from });
        let out = s.render_h264(dir.path(), "converted.mp4");
        let after = frame_bytes(&out, 0.5, "format=rgb24", "rgb24");
        assert_eq!(
            after.len(),
            before.len(),
            "{from:?}: the same size of picture"
        );
        let moved = before
            .iter()
            .zip(&after)
            .filter(|(a, b)| a.abs_diff(**b) > 6)
            .count();
        assert!(
            moved > before.len() / 50,
            "{from:?}: the colours were converted ({moved} of {} values moved)",
            before.len()
        );
    }
}

fn masked(shape: MaskShape, feather: Milli, invert: bool) -> Effect {
    Effect::Mask {
        shape,
        points: Vec::new(),
        x: 500,
        y: 500,
        width: 500,
        height: 500,
        feather,
        invert,
    }
}

#[test]
fn a_mask_shows_the_clip_inside_its_shape_and_the_track_under_it_outside() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let green = colour(dir.path(), "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 24);
    let top = s.picture(over, v2, 0, 24);
    let is_green = |[r, g, _]: [u8; 3]| g > 150 && r < 90;
    let is_red = |[r, g, _]: [u8; 3]| r > 180 && g < 90;

    // Half the frame wide and tall, in the middle of a 320 by 180 picture: 80 to 240
    // across and 45 to 135 down.
    s.effect(top, masked(MaskShape::Rectangle, 0, false));
    let out = s.render_h264(dir.path(), "rect.mp4");
    assert!(
        is_green(rgb_at(&out, 0.5, 160, 90)),
        "the clip in the middle"
    );
    assert!(is_green(rgb_at(&out, 0.5, 90, 55)), "and into its corner");
    assert!(
        is_red(rgb_at(&out, 0.5, 20, 20)),
        "the track under it outside"
    );
    assert!(is_red(rgb_at(&out, 0.5, 300, 90)));

    // An ellipse of the same size does not reach the rectangle's corner.
    s.effect(top, masked(MaskShape::Ellipse, 0, false));
    let out = s.render_h264(dir.path(), "ellipse.mp4");
    assert!(is_green(rgb_at(&out, 0.5, 160, 90)));
    assert!(
        is_red(rgb_at(&out, 0.5, 90, 55)),
        "the corner is outside an ellipse"
    );

    // Inverted, it is the other way about.
    s.effect(top, masked(MaskShape::Rectangle, 0, true));
    let out = s.render_h264(dir.path(), "inverted.mp4");
    assert!(is_red(rgb_at(&out, 0.5, 160, 90)));
    assert!(is_green(rgb_at(&out, 0.5, 20, 20)));

    // Feathered all the way, half way out from the centre is half of each.
    s.effect(top, masked(MaskShape::Rectangle, 1000, false));
    let out = s.render_h264(dir.path(), "feathered.mp4");
    let [r, g, _] = rgb_at(&out, 0.5, 120, 90);
    assert!(r > 60 && g > 60, "a mix half way to the edge: {r} {g}");
    assert!(is_green(rgb_at(&out, 0.5, 160, 90)), "solid at the centre");
}

#[test]
fn a_mask_and_a_key_both_cut_the_same_picture() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let green = colour(dir.path(), "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 24);
    let top = s.picture(over, v2, 0, 24);
    s.effect(
        top,
        Effect::ChromaKey {
            color: Rgb { r: 0, g: 255, b: 0 },
            similarity: 300,
            blend: 100,
        },
    );
    s.effect(top, masked(MaskShape::Rectangle, 0, false));
    let out = s.render_h264(dir.path(), "both.mp4");
    // Inside the mask the key has already removed the green, and the mask does not
    // put it back.
    let [r, g, _] = rgb_at(&out, 0.5, 160, 90);
    assert!(r > 180 && g < 90, "keyed inside the mask: {r} {g}");
}

// ---- blend modes ----

/// A solid colour on V2 over red on V1, blended, and the colour in the middle.
fn blend_of(dir: &Path, top: &str, mode: BlendMode, opacity: Milli) -> [u8; 3] {
    let red = colour(dir, "red.mp4", "red", 1);
    let over = colour(dir, "over.mp4", top, 1);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&over));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 12);
    let clip = s.picture(over, v2, 0, 12);
    s.apply(EditCommand::SetClipsBlend {
        clip_ids: vec![clip],
        mode,
    });
    s.apply(EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: None,
        rotation: None,
        anchor: None,
        opacity: Some(opacity),
    });
    rgb_at(&s.render_h264(dir, "out.mp4"), 0.2, 160, 90)
}

#[test]
fn each_blend_mode_does_its_own_arithmetic_on_the_layer_under_it() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = |[r, g, b]: [u8; 3]| r > 190 && g < 60 && b < 60;
    let black = |[r, g, b]: [u8; 3]| r < 45 && g < 45 && b < 45;
    let white = |[r, g, b]: [u8; 3]| r > 200 && g > 200 && b > 200;
    let case = |top, mode| blend_of(dir.path(), top, mode, MILLI);

    // White multiplied changes nothing; black multiplied gives black.
    assert!(red(case("white", BlendMode::Multiply)));
    assert!(black(case("black", BlendMode::Multiply)));
    // Black screened changes nothing; white screened gives white.
    assert!(red(case("black", BlendMode::Screen)));
    assert!(white(case("white", BlendMode::Screen)));
    // Blue added to red is magenta.
    let [r, g, b] = case("blue", BlendMode::Add);
    assert!(r > 190 && b > 190 && g < 70, "red plus blue: {r} {g} {b}");
    // The darker of red and white is red; the lighter is white.
    assert!(red(case("white", BlendMode::Darken)));
    assert!(white(case("white", BlendMode::Lighten)));
    // A picture differenced with itself is black.
    assert!(black(case("red", BlendMode::Difference)));
    // And normal still simply covers.
    assert!(white(case("white", BlendMode::Normal)));
}

#[test]
fn opacity_says_how_much_of_the_blend_is_used() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // Black multiplied over red is black; at half opacity, half way back to red.
    let [r, g, _] = blend_of(dir.path(), "black", BlendMode::Multiply, 500);
    assert!(
        (90..=170).contains(&r) && g < 60,
        "half of the darkening: {r} {g}"
    );
}

#[test]
fn a_blended_clip_changes_only_what_it_covers_and_only_while_it_plays() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let red = colour(dir.path(), "red.mp4", "red", 2);
    let black = colour(dir.path(), "black.mp4", "black", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&black));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 48);
    // Half size in the middle, and only for the second half of the red.
    let clip = s.picture(over, v2, 24, 24);
    s.apply(EditCommand::SetClipsBlend {
        clip_ids: vec![clip],
        mode: BlendMode::Multiply,
    });
    s.apply(EditCommand::SetClipsTransform {
        clip_ids: vec![clip],
        position: None,
        scale: Some(Scale { x: 500, y: 500 }),
        rotation: None,
        anchor: None,
        opacity: None,
    });
    let out = s.render_h264(dir.path(), "out.mp4");
    let is_red = |[r, g, _]: [u8; 3]| r > 190 && g < 60;
    assert!(is_red(rgb_at(&out, 0.5, 160, 90)), "before the clip starts");
    let [r, _, _] = rgb_at(&out, 1.5, 160, 90);
    assert!(r < 45, "darkened where the clip is: {r}");
    assert!(is_red(rgb_at(&out, 1.5, 20, 20)), "untouched outside it");
}

// ---- subtitles ----

fn subtitle_file(dir: &Path) -> PathBuf {
    // A folder and a name with everything in them a filter graph gives a meaning to.
    let folder = dir.join("it's [sub], dir");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("lines: one; two.srt");
    std::fs::write(
        &path,
        "1\n00:00:00,000 --> 00:00:01,000\nFIRST\n\n2\n00:00:02,000 --> 00:00:03,000\nSECOND\n",
    )
    .unwrap();
    path
}

fn subtitled(burn: bool, range: Option<FrameRange>, dir: &Path, name: &str) -> PathBuf {
    let black = colour(dir, "black.mp4", "black", 4);
    let mut s = scene();
    let media = s.import(&black);
    s.picture(media, s.v1, 0, 96);
    let settings = RenderSettings {
        range,
        subtitles: Some(studio_core::export::render::Subtitles {
            path: subtitle_file(dir).to_str().unwrap().to_string(),
            burn,
        }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let out = dir.join(name);
    s.render(&settings, &out);
    out
}

/// How many pixels of the frame at `seconds` are lit, which on black is the lettering.
fn lit(path: &Path, seconds: f64) -> usize {
    frame_bytes(path, seconds, "format=gray", "gray")
        .iter()
        .filter(|&&p| p > 120)
        .count()
}

#[test]
fn burnt_in_subtitles_are_in_the_picture_when_their_lines_are_due() {
    require_ffmpeg!();
    if !run("ffmpeg", &["-hide_banner", "-filters"]).contains(" subtitles ") {
        eprintln!("skipping: this ffmpeg has no libass");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = subtitled(true, None, dir.path(), "burnt.mp4");
    assert!(lit(&out, 0.5) > 20, "the first line is showing");
    assert_eq!(lit(&out, 1.5), 0, "nothing between the two lines");
    assert!(lit(&out, 2.5) > 20, "the second line is showing");

    // A range from two seconds in opens on the second line, not on the first.
    let range = Some(FrameRange { start: 48, end: 96 });
    let out = subtitled(true, range, dir.path(), "ranged.mp4");
    assert!(lit(&out, 0.5) > 20, "the line due two seconds in");
    assert_eq!(lit(&out, 1.5), 0, "and nothing after it");
}

#[test]
fn soft_subtitles_are_a_stream_of_their_own_and_leave_the_picture_alone() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let out = subtitled(false, None, dir.path(), "soft.mp4");
    let json = probe_json(&out);
    assert_eq!(stream_of(&json, "subtitle")["codec_name"], "mov_text");
    assert_eq!(lit(&out, 0.5), 0, "nothing is drawn into the picture");
}

// ---- keyframes ----

/// A keyframe on `clip` at timeline `frame`, with only what is given set.
fn key(clip: ClipId, frame: Frame) -> EditCommand {
    EditCommand::SetClipKeyframe {
        clip_id: clip,
        frame,
        position: None,
        scale: None,
        rotation: None,
        anchor: None,
        opacity: None,
        ease: None,
        color: None,
    }
}

/// Green on V2 over red on V1, both 48 frames, and the green clip.
fn green_over_red(dir: &Path) -> (Scene, ClipId) {
    let red = colour(dir, "red.mp4", "red", 2);
    let green = colour(dir, "green.mp4", "0x00FF00", 2);
    let mut s = scene();
    let (under, over) = (s.import(&red), s.import(&green));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 48);
    let top = s.picture(over, v2, 0, 48);
    (s, top)
}

fn is_green([r, g, _]: [u8; 3]) -> bool {
    g > 150 && r < 100
}

fn is_red([r, g, _]: [u8; 3]) -> bool {
    r > 170 && g < 100
}

/// A quarter-size green picture that goes from 100 pixels left of centre to 100 right.
fn moving(dir: &Path) -> (Scene, ClipId) {
    let (mut s, top) = green_over_red(dir);
    let quarter = Some(Scale { x: 250, y: 250 });
    let at = |x: Milli| Some(Offset { x, y: 0 });
    s.apply(match key(top, 0) {
        EditCommand::SetClipKeyframe { clip_id, frame, .. } => EditCommand::SetClipKeyframe {
            clip_id,
            frame,
            position: at(-100_000),
            scale: quarter,
            rotation: None,
            anchor: None,
            opacity: None,
            ease: None,
            color: None,
        },
        other => other,
    });
    s.apply(match key(top, 47) {
        EditCommand::SetClipKeyframe { clip_id, frame, .. } => EditCommand::SetClipKeyframe {
            clip_id,
            frame,
            position: at(100_000),
            scale: None,
            rotation: None,
            anchor: None,
            opacity: None,
            ease: None,
            color: None,
        },
        other => other,
    });
    (s, top)
}

#[test]
fn a_keyframed_position_moves_the_picture_across_the_frame() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = moving(dir.path());
    let out = s.render_h264(dir.path(), "moving.mp4");
    // The picture is 80 wide. It starts centred on x=60, ends centred on x=260, and
    // is at the middle of the frame half way.
    let at = |seconds: f64, x: u32| rgb_at(&out, seconds, x, 90);
    assert!(is_green(at(0.02, 60)), "starts on the left");
    assert!(is_red(at(0.02, 260)), "and is not yet on the right");
    assert!(is_green(at(1.0, 160)), "half way, in the middle");
    assert!(is_red(at(1.0, 60)) && is_red(at(1.0, 260)));
    assert!(is_green(at(1.93, 260)), "ends on the right");
    assert!(is_red(at(1.93, 60)), "and has left the left");
    // Above and below it, the track under it, all the way through.
    assert!(is_red(rgb_at(&out, 1.0, 160, 20)));
}

#[test]
fn a_keyframed_opacity_takes_the_picture_away_over_the_clip() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut s, top) = green_over_red(dir.path());
    s.apply(key(top, 0));
    s.apply(match key(top, 47) {
        EditCommand::SetClipKeyframe { clip_id, frame, .. } => EditCommand::SetClipKeyframe {
            clip_id,
            frame,
            position: None,
            scale: None,
            rotation: None,
            anchor: None,
            opacity: Some(0),
            ease: None,
            color: None,
        },
        other => other,
    });
    let out = s.render_h264(dir.path(), "fading.mp4");
    assert!(is_green(rgb_at(&out, 0.02, 160, 90)), "whole at the start");
    let [r, g, _] = rgb_at(&out, 1.0, 160, 90);
    assert!(r > 70 && g > 70, "half of each half way: {r} {g}");
    assert!(is_red(rgb_at(&out, 1.93, 160, 90)), "gone by the end");
}

#[test]
fn a_keyframed_turn_and_size_change_together() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut s, top) = green_over_red(dir.path());
    // A bar half the frame wide and a tenth as tall, turned a quarter turn by the end.
    let bar = |frame, rotation| EditCommand::SetClipKeyframe {
        clip_id: top,
        frame,
        position: None,
        scale: Some(Scale { x: 500, y: 100 }),
        rotation: Some(rotation),
        anchor: None,
        opacity: None,
        ease: None,
        color: None,
    };
    s.apply(bar(0, 0));
    s.apply(bar(47, 90_000));
    let out = s.render_h264(dir.path(), "turning.mp4");
    // Lying flat it reaches 80 either side of the middle and 9 above and below.
    assert!(
        is_green(rgb_at(&out, 0.02, 220, 90)),
        "flat: out to the side"
    );
    assert!(is_red(rgb_at(&out, 0.02, 160, 40)), "flat: not above");
    // Upright it reaches 80 above and below, and 9 either side.
    assert!(is_green(rgb_at(&out, 1.93, 160, 40)), "upright: above");
    assert!(
        is_red(rgb_at(&out, 1.93, 220, 90)),
        "upright: not to the side"
    );
}

#[test]
fn a_cut_a_range_and_a_still_all_find_a_move_where_the_whole_render_had_it() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut s, top) = moving(dir.path());
    let whole = s.render_h264(dir.path(), "whole.mp4");
    let sample = |path: &Path, seconds: f64| {
        (0..320)
            .step_by(8)
            .filter(|x| is_green(rgb_at(path, seconds, *x, 90)))
            .collect::<Vec<u32>>()
    };
    // Where the picture is at frame 36, a second and a half in, in the whole render.
    let expected = sample(&whole, 1.5);
    assert!(!expected.is_empty());

    // A range that starts a second in finds it half a second later.
    let ranged = dir.path().join("ranged.mp4");
    let settings = RenderSettings {
        range: Some(FrameRange { start: 24, end: 48 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    s.render(&settings, &ranged);
    assert_eq!(
        sample(&ranged, 0.5),
        expected,
        "a range keeps the move's clock"
    );

    // A still of that frame is that frame.
    let still = dir.path().join("still.png");
    let args = still_plan(s.project(), s.project().first_sequence(), 36, &still).unwrap();
    run_args(&args);
    let row = frame_bytes(&still, 0.0, "format=rgb24,crop=320:1:0:90", "rgb24");
    let greens: Vec<u32> = (0..320)
        .step_by(8)
        .filter(|x| {
            let i = *x as usize * 3;
            is_green([row[i], row[i + 1], row[i + 2]])
        })
        .collect();
    assert_eq!(greens, expected, "a still is where the render was");

    // Cut through the middle of the move, the two halves still make the same picture.
    s.apply(EditCommand::SplitClips {
        clip_ids: vec![top],
        at: 20,
    });
    let cut = s.render_h264(dir.path(), "cut.mp4");
    assert_eq!(
        sample(&cut, 1.5),
        expected,
        "a cut does not disturb the move"
    );
    assert_eq!(sample(&cut, 0.5), sample(&whole, 0.5));
}

#[test]
fn overlay_turns_on_the_layer_underneath_as_it_does_in_every_other_editor() {
    require_ffmpeg!();
    // Overlay multiplies where what is underneath is dark and screens where it is
    // light. White over dark grey is therefore a brighter grey (twice the grey), not
    // white, which is what turning on the clip instead would give.
    let dir = tempfile::tempdir().unwrap();
    let grey = colour(dir.path(), "grey.mp4", "0x202020", 1);
    let white = colour(dir.path(), "white.mp4", "white", 1);
    let mut s = scene();
    let (under, over) = (s.import(&grey), s.import(&white));
    let v2 = s.add_video_track();
    s.picture(under, s.v1, 0, 12);
    let clip = s.picture(over, v2, 0, 12);
    s.apply(EditCommand::SetClipsBlend {
        clip_ids: vec![clip],
        mode: BlendMode::Overlay,
    });
    let [r, g, b] = rgb_at(&s.render_h264(dir.path(), "out.mp4"), 0.2, 160, 90);
    assert!(
        (45..=90).contains(&r) && (45..=90).contains(&g) && (45..=90).contains(&b),
        "twice the dark grey, nowhere near white: {r} {g} {b}"
    );
}

#[test]
fn a_clip_with_as_many_keyframes_as_it_may_have_still_renders() {
    require_ffmpeg!();
    // Every keyframe is a level of nesting in the expressions the render writes, and
    // FFmpeg has to be able to read them at the most a clip can hold.
    let dir = tempfile::tempdir().unwrap();
    let (mut s, top) = green_over_red(dir.path());
    for index in 0..32 {
        s.apply(EditCommand::SetClipKeyframe {
            clip_id: top,
            frame: index,
            position: Some(Offset {
                x: if index % 2 == 0 { -40_000 } else { 40_000 },
                y: 0,
            }),
            scale: Some(Scale { x: 250, y: 250 }),
            rotation: Some(index as Milli * 1000),
            anchor: None,
            opacity: Some(MILLI - index as Milli * 10),
            ease: None,
            color: None,
        });
    }
    let out = s.render_h264(dir.path(), "many.mp4");
    assert!(
        is_green(rgb_at(&out, 1.5, 160, 90)),
        "still drawn at the end"
    );
}

// ---- easing and proxies ----

#[test]
fn a_smooth_keyframe_starts_and_ends_gently_and_meets_a_linear_one_in_the_middle() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    // The same move twice, once at a steady rate and once eased.
    let centre_of = |ease: Ease, name: &str| {
        let (mut s, top) = green_over_red(dir.path());
        let at = |frame, x: Milli, ease| EditCommand::SetClipKeyframe {
            clip_id: top,
            frame,
            position: Some(Offset { x, y: 0 }),
            scale: Some(Scale { x: 250, y: 250 }),
            rotation: None,
            anchor: None,
            opacity: None,
            ease: Some(ease),
            color: None,
        };
        s.apply(at(0, -100_000, ease));
        s.apply(at(47, 100_000, Ease::Linear));
        let out = s.render_h264(dir.path(), name);
        // The middle of the picture along the row through it, at a frame.
        move |frame: f64| {
            let row = frame_bytes(&out, frame / 24.0, "format=rgb24,crop=320:1:0:90", "rgb24");
            let green: Vec<usize> = (0..320)
                .filter(|x| is_green([row[x * 3], row[x * 3 + 1], row[x * 3 + 2]]))
                .collect();
            (green[0] + green[green.len() - 1]) as f64 / 2.0
        }
    };
    let linear = centre_of(Ease::Linear, "linear.mp4");
    let smooth = centre_of(Ease::Smooth, "smooth.mp4");
    // A quarter of the way in, the eased one has not got as far; three quarters in,
    // it has got further; half way, they are in the same place.
    assert!(smooth(12.0) + 8.0 < linear(12.0), "slow away");
    assert!(smooth(36.0) > linear(36.0) + 8.0, "and slow in");
    assert!(
        (smooth(24.0) - linear(24.0)).abs() < 6.0,
        "together in the middle"
    );
    // And the eased one is where the document says it is: 3t² - 2t³ of the way.
    let t: f64 = 12.0 / 47.0;
    let expected = 60.0 + 200.0 * (3.0 * t * t - 2.0 * t * t * t);
    assert!(
        (smooth(12.0) - expected).abs() < 4.0,
        "{} against {expected}",
        smooth(12.0)
    );
}

#[test]
fn a_proxy_is_smaller_and_lasts_exactly_as_long_as_what_it_stands_for() {
    require_ffmpeg!();
    use studio_core::export::render::{proxy_plan, PROXY_HEIGHT};
    let dir = tempfile::tempdir().unwrap();
    let big = make(
        dir.path(),
        "big.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=1920x1080:r=24:d=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let media = probe(&big);
    let out = dir.path().join("big.proxy.mp4");
    let plan = proxy_plan(&media, Rational::new(24, 1), &out).unwrap();
    run_args(&plan.args);
    let json = probe_json(&out);
    let stream = stream_of(&json, "video");
    assert_eq!(stream["height"].as_u64(), Some(u64::from(PROXY_HEIGHT)));
    assert_eq!(stream["width"].as_u64(), Some(960));
    assert_eq!(stream["r_frame_rate"], "24/1");
    let (a, b) = (stream_seconds(&big, "v:0"), stream_seconds(&out, "v:0"));
    assert!((a - b).abs() < 0.05, "the same length: {a} and {b}");
    assert!(
        std::fs::metadata(&out).unwrap().len() < std::fs::metadata(&big).unwrap().len(),
        "and smaller"
    );

    // A file already smaller than a proxy is not made bigger.
    let small = busy(dir.path());
    let media = probe(&small);
    let out = dir.path().join("small.proxy.mp4");
    run_args(&proxy_plan(&media, Rational::new(24, 1), &out).unwrap().args);
    assert_eq!(
        stream_of(&probe_json(&out), "video")["height"].as_u64(),
        Some(360)
    );
}

// ---- per-channel curves and drawn masks ----

#[test]
fn a_channel_curve_moves_that_channel_and_leaves_the_others() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let grey = colour(dir.path(), "grey.mp4", "0x808080", 1);
    let mut s = scene();
    let media = s.import(&grey);
    let clip = s.picture(media, s.v1, 0, 12);
    let [r0, g0, b0] = rgb_at(&s.render_h264(dir.path(), "plain.mp4"), 0.2, 160, 90);
    s.effect(
        clip,
        Effect::Curves {
            shadows: 0,
            midtones: 0,
            highlights: 0,
            red: Tone {
                shadows: 0,
                midtones: 1000,
                highlights: 0,
            },
            green: Tone::default(),
            blue: Tone {
                shadows: 0,
                midtones: -1000,
                highlights: 0,
            },
        },
    );
    let [r, g, b] = rgb_at(&s.render_h264(dir.path(), "warm.mp4"), 0.2, 160, 90);
    assert!(r > r0 + 25, "red lifted: {r0} then {r}");
    assert!(b + 25 < b0, "blue lowered: {b0} then {b}");
    assert!(g.abs_diff(g0) < 14, "green left alone: {g0} then {g}");
}

#[test]
fn a_drawn_mask_keeps_what_is_inside_its_points() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut s, top) = green_over_red(dir.path());
    // A triangle: the top middle of the picture and its two bottom corners.
    let triangle = |invert| Effect::Mask {
        shape: MaskShape::Polygon,
        points: vec![
            Point { x: 500, y: 0 },
            Point { x: 1000, y: 1000 },
            Point { x: 0, y: 1000 },
        ],
        x: 500,
        y: 500,
        width: 500,
        height: 500,
        feather: 0,
        invert,
    };
    s.effect(top, triangle(false));
    let out = s.render_h264(dir.path(), "triangle.mp4");
    assert!(
        is_green(rgb_at(&out, 0.5, 160, 150)),
        "inside, near the base"
    );
    assert!(is_green(rgb_at(&out, 0.5, 160, 40)), "inside, near the top");
    assert!(is_red(rgb_at(&out, 0.5, 20, 20)), "outside, top left");
    assert!(is_red(rgb_at(&out, 0.5, 300, 20)), "outside, top right");

    s.effect(top, triangle(true));
    let out = s.render_h264(dir.path(), "inverted.mp4");
    assert!(is_red(rgb_at(&out, 0.5, 160, 150)));
    assert!(is_green(rgb_at(&out, 0.5, 20, 20)));
}

// ---- copying a cut out without encoding it ----

/// Four seconds whose every frame says which it is, with a keyframe every twelve.
fn keyed_source(dir: &Path) -> PathBuf {
    make(
        dir,
        "keyed.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=24:d=4",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-x264-params",
            "keyint=12:min-keyint=12:scenecut=0",
        ],
    )
}

fn keyframes_of(path: &Path) -> studio_core::export::copy::Timing {
    use studio_core::export::copy::{delay_args, keyframe_args, parse_delay, Timing};
    let path = path.to_str().unwrap();
    let out = Command::new("ffmpeg")
        .args(keyframe_args(path))
        .output()
        .unwrap();
    let first = Command::new("ffmpeg")
        .args(delay_args(path))
        .output()
        .unwrap();
    Timing {
        keyframes: studio_core::analysis::parse_scenes(&String::from_utf8_lossy(&out.stderr)),
        delay_us: parse_delay(&String::from_utf8_lossy(&first.stdout)).expect("a first packet"),
    }
}

#[test]
fn a_plain_cut_on_keyframes_is_copied_out_frame_for_frame() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = keyed_source(dir.path());
    let keys = keyframes_of(&source);
    assert_eq!(keys.keyframes.len(), 8, "a keyframe every twelve frames");
    // Encoded with frames that lean on later ones, which is the case that makes a
    // copy run on past where it was told to stop unless the delay is allowed for.
    assert!(keys.delay_us > 0, "decoded ahead of being shown");

    let mut s = scene();
    let media = s.import(&source);
    // Frames 24 to 48 of the file, then frames 72 to 96, end to end.
    for (start, from) in [(0, 24), (24, 72)] {
        s.apply(EditCommand::InsertMedia {
            sequence_id: s.sequence,
            media_id: media,
            start,
            source_start: from,
            duration: Some(24),
            video_track: TrackChoice::Track(s.v1),
            audio_track: TrackChoice::Skip,
        });
    }
    let out = dir.path().join("copied.mp4");
    let mut found = std::collections::HashMap::new();
    found.insert(media, keys);
    let copy =
        studio_core::export::copy::plan(s.project(), s.project().first_sequence(), &found, &out)
            .unwrap();
    std::fs::write(&copy.list_path, &copy.list).unwrap();
    run_args(&copy.plan.args);

    // The same codec as it went in, and forty-eight frames.
    let (copied, original) = (probe_json(&out), probe_json(&source));
    assert_eq!(
        stream_of(&copied, "video")["codec_name"],
        stream_of(&original, "video")["codec_name"]
    );
    let frames = |path: &Path| {
        run(
            "ffprobe",
            &[
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-count_frames",
                "-show_entries",
                "stream=nb_read_frames",
                "-of",
                "csv=p=0",
                path.to_str().unwrap(),
            ],
        )
        .trim()
        .parse::<u32>()
        .unwrap()
    };
    assert_eq!(frames(&out), 48);
    // And each is the very frame of the file it stands for: not near it, the same.
    // Every decoded frame is fingerprinted, in order, and the copy's are the file's
    // frames 24 to 47 and then 72 to 95, with nothing missing, added or out of place.
    let (of_copy, of_file) = (fingerprints(&out), fingerprints(&source));
    assert_eq!(of_file.len(), 96);
    let wanted: Vec<String> = of_file[24..48]
        .iter()
        .chain(&of_file[72..96])
        .cloned()
        .collect();
    assert!(
        of_copy == wanted,
        "the copy is exactly the frames the cut chose"
    );
}

/// The decoded frames of a file, each fingerprinted, in order.
fn fingerprints(path: &Path) -> Vec<String> {
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-i",
            path.to_str().unwrap(),
            "-f",
            "framemd5",
            "-",
        ],
    )
    .lines()
    .filter(|l| !l.starts_with('#'))
    .filter_map(|l| l.rsplit(',').next().map(|m| m.trim().to_string()))
    .collect()
}

#[test]
fn a_cut_between_keyframes_has_only_its_edges_encoded_and_the_rest_copied() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = keyed_source(dir.path());
    let timing = keyframes_of(&source);
    let mut s = scene();
    let media = s.import(&source);
    // Frames 30 to 66 of the file, with a keyframe every twelve: six frames before
    // the keyframe at 36, twenty-four that can be copied, six after the one at 60.
    // Then frames 78 to 96, which is six to encode and twelve to copy to the end.
    for (start, from, length) in [(0, 30, 36), (36, 78, 18)] {
        s.apply(EditCommand::InsertMedia {
            sequence_id: s.sequence,
            media_id: media,
            start,
            source_start: from,
            duration: Some(length),
            video_track: TrackChoice::Track(s.v1),
            audio_track: TrackChoice::Skip,
        });
    }
    let out = dir.path().join("smart.mp4");
    let mut found = std::collections::HashMap::new();
    found.insert(media, timing);
    let copy =
        studio_core::export::copy::plan(s.project(), s.project().first_sequence(), &found, &out)
            .unwrap();
    assert_eq!(copy.encoded_frames, 18, "six, six and six");
    for step in &copy.steps {
        run_args(step);
    }
    std::fs::write(&copy.list_path, &copy.list).unwrap();
    run_args(&copy.plan.args);

    let (made, file) = (fingerprints(&out), fingerprints(&source));
    assert_eq!(made.len(), 54, "every frame of the cut and no more");
    // The copied stretches are the file's own frames, bit for bit.
    assert!(made[6..30] == file[36..60], "36 to 59 copied");
    assert!(made[42..54] == file[84..96], "84 to 95 copied");
    // The encoded ones are not the same bits, and are the same pictures: each is
    // within a few levels of the frame of the file it stands for, at every pixel.
    let close = |made_at: u32, file_at: u32| {
        let a = frame_bytes(&out, f64::from(made_at) / 24.0, "format=gray", "gray");
        let b = frame_bytes(&source, f64::from(file_at) / 24.0, "format=gray", "gray");
        let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        assert!(
            worst < 24,
            "frame {made_at} against {file_at}: off by {worst}"
        );
    };
    for (made_at, file_at) in [(0, 30), (5, 35), (30, 60), (35, 65), (36, 78), (41, 83)] {
        assert!(
            made[made_at as usize] != file[file_at as usize],
            "encoded, not copied"
        );
        close(made_at, file_at);
    }
    // And the parts it was made from are named for whoever runs it to take away.
    assert_eq!(copy.plan.cleanup.len(), 1 + copy.steps.len());
}

#[test]
fn footage_that_is_not_h264_is_still_refused_between_keyframes() {
    require_ffmpeg!();
    if !has_encoder("libx265") {
        eprintln!("skipping: no libx265");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = make(
        dir.path(),
        "hevc.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=24:d=2",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-tag:v",
            "hvc1",
            "-x265-params",
            "keyint=12:min-keyint=12:scenecut=0:log-level=error",
        ],
    );
    let timing = keyframes_of(&source);
    let mut s = scene();
    let media = s.import(&source);
    s.apply(EditCommand::InsertMedia {
        sequence_id: s.sequence,
        media_id: media,
        start: 0,
        source_start: 6,
        duration: Some(24),
        video_track: TrackChoice::Track(s.v1),
        audio_track: TrackChoice::Skip,
    });
    let mut found = std::collections::HashMap::new();
    found.insert(media, timing);
    let why = studio_core::export::copy::plan(
        s.project(),
        s.project().first_sequence(),
        &found,
        &dir.path().join("out.mp4"),
    )
    .unwrap_err()
    .to_string();
    assert!(why.contains("between keyframes"), "{why}");
}

#[test]
fn a_cut_that_cannot_be_copied_is_refused_with_what_stands_in_the_way() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = keyed_source(dir.path());
    let keys = keyframes_of(&source);
    let place = |s: &mut Scene, media, start, from, length| {
        s.apply(EditCommand::InsertMedia {
            sequence_id: s.sequence,
            media_id: media,
            start,
            source_start: from,
            duration: Some(length),
            video_track: TrackChoice::Track(s.v1),
            audio_track: TrackChoice::Skip,
        })
        .created_clips[0]
    };
    let why = |s: &Scene, media| {
        let mut found = std::collections::HashMap::new();
        found.insert(media, keys.clone());
        studio_core::export::copy::plan(
            s.project(),
            s.project().first_sequence(),
            &found,
            &dir.path().join("out.mp4"),
        )
        .unwrap_err()
        .to_string()
    };

    // A gap.
    let mut s = scene();
    let media = s.import(&source);
    place(&mut s, media, 12, 24, 24);
    assert!(why(&s, media).contains("gap"));

    // A clip with something done to it.
    let mut s = scene();
    let media = s.import(&source);
    let clip = place(&mut s, media, 0, 24, 24);
    s.fade(clip, 6, 0);
    assert!(why(&s, media).contains("only a render applies"));
}

// ---- keyframed colour ----

#[test]
fn a_colour_on_two_keyframes_changes_over_the_clip_between_them() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let grey = colour(dir.path(), "grey.mp4", "0x808080", 2);
    let mut s = scene();
    let media = s.import(&grey);
    let clip = s.picture(media, s.v1, 0, 48);
    let at = |frame, brightness| EditCommand::SetClipKeyframe {
        clip_id: clip,
        frame,
        position: None,
        scale: None,
        rotation: None,
        anchor: None,
        opacity: None,
        ease: None,
        color: Some(Grade {
            brightness,
            ..Grade::NEUTRAL
        }),
    };
    s.apply(at(0, 0));
    s.apply(at(47, 400));
    let out = s.render_h264(dir.path(), "brightening.mp4");
    let (start, middle, end) = (
        luma_at(&out, 0.0),
        luma_at(&out, 1.0),
        luma_at(&out, 47.0 / 24.0),
    );
    assert!(near(start, 128, 12), "as recorded at the start: {start}");
    assert!(
        end > start + 60,
        "much brighter by the end: {start} then {end}"
    );
    assert!(
        middle > start + 20 && middle + 20 < end,
        "and part of the way in between: {start} {middle} {end}"
    );

    // A range, and a cut, find the colour where the whole render had it.
    let settings = RenderSettings {
        range: Some(FrameRange { start: 24, end: 48 }),
        ..RenderSettings::new(VideoCodec::H264)
    };
    let ranged = dir.path().join("ranged.mp4");
    s.render(&settings, &ranged);
    assert!(
        near(luma_at(&ranged, 0.0), middle, 6),
        "a range keeps the clock"
    );
    s.apply(EditCommand::SplitClips {
        clip_ids: vec![clip],
        at: 20,
    });
    let cut = s.render_h264(dir.path(), "cut.mp4");
    assert!(
        near(luma_at(&cut, 1.0), middle, 6),
        "a cut does not disturb it"
    );
}

// ---- a speed that changes across a clip ----

/// Four seconds whose brightness says how far through it a frame is: black at the
/// start, rising two levels a frame, with a tone so there is sound to retime.
fn rising(dir: &Path) -> PathBuf {
    make(
        dir,
        "rising.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x180:r=24:d=4,geq=lum='16+N*2':cb=128:cr=128",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=4",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "8",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ],
    )
}

#[test]
fn a_ramp_reads_the_same_media_in_the_same_time_but_not_at_an_even_rate() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = rising(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    // All ninety-six frames in ninety-six frames: its own speed on average.
    let clip = s.picture(media, s.v1, 0, 96);
    let steady = s.render_h264(dir.path(), "steady.mp4");
    s.apply(EditCommand::SetClipsRamp {
        clip_ids: vec![clip],
        ramp: 600,
    });
    let ramped = s.render_h264(dir.path(), "ramped.mp4");
    // Which frame of the media is showing is read from how bright it is, against the
    // steady render, where frame k of the timeline is frame k of the media.
    let project = s.project();
    let ramp = &project.first_sequence().tracks[0].clips[0];
    let bright = |path: &Path, frame: Frame| i32::from(luma_at(path, frame as f64 / 24.0));
    for frame in [24, 48, 72, 95] {
        let expected = ramp.source_frame_at(frame);
        let (got, wanted) = (bright(&ramped, frame), bright(&steady, expected));
        assert!(
            (got - wanted).abs() <= 6,
            "frame {frame} should show media frame {expected}: {got} against {wanted}"
        );
    }
    // Slow away, so behind a steady clip in the middle, and level with it at the end.
    assert!(bright(&ramped, 48) + 20 < bright(&steady, 48));
    assert!((bright(&ramped, 95) - bright(&steady, 95)).abs() <= 6);
    // And it is exactly as long, picture and sound.
    assert!((stream_seconds(&ramped, "v:0") - 4.0).abs() < 0.06);
}

#[test]
fn a_ramped_clips_sound_is_as_long_as_its_picture_and_still_there() {
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let source = rising(dir.path());
    let mut s = scene();
    let media = s.import(&source);
    let sound = s.sound(media, 0, 96);
    s.apply(EditCommand::SetClipsRamp {
        clip_ids: vec![sound],
        ramp: -700,
    });
    let out = s.render_h264(dir.path(), "sound.mp4");
    let length = stream_seconds(&out, "a:0");
    assert!(
        (length - 4.0).abs() < 0.1,
        "four seconds of sound: {length}"
    );
    // A tone all the way through: no stretch of it fell silent at a join.
    for from in [0.2, 1.5, 2.8, 3.6] {
        let level = mean_volume(&out, from, 0.3);
        assert!(level > -30.0, "sound at {from}s: {level} dB");
    }
}

#[test]
fn a_cut_through_a_ramp_leaves_each_frame_showing_what_it_showed() {
    let p = studio_core::testing::sample_edit();
    let id = p.first_sequence().tracks[0].clips[0].id;
    let (p, _) = apply(
        &p,
        &EditCommand::SetClipsRamp {
            clip_ids: vec![id],
            ramp: 500,
        },
    )
    .unwrap();
    let whole = p.first_sequence().tracks[0].clips[0].clone();
    assert_eq!(
        p.first_sequence().tracks[1].clips[0].ramp,
        500,
        "its sound ramps with it"
    );
    let (p, _) = apply(
        &p,
        &EditCommand::SplitClips {
            clip_ids: vec![id],
            at: 36,
        },
    )
    .unwrap();
    let clips = &p.first_sequence().tracks[0].clips;
    let (left, right) = (&clips[0], &clips[1]);
    assert!(left.ramp > 0 && right.ramp > 0, "each half still ramps");
    assert!(left.speed < right.speed, "and the later half is the faster");
    // Each frame of the timeline shows the frame of media it showed, to within the
    // one frame that rounding a speed to a whole thousandth can cost.
    for frame in whole.start..whole.end() {
        let was = whole.source_frame_at(frame - whole.start);
        let (clip, into) = if frame < 36 {
            (left, frame - left.start)
        } else {
            (right, frame - right.start)
        };
        assert!(
            (clip.source_frame_at(into) - was).abs() <= 1,
            "frame {frame}: {} against {was}",
            clip.source_frame_at(into)
        );
    }
    // And between them they read exactly the media the whole read, no more or less.
    assert_eq!(left.source.source_start(), whole.source.source_start());
    assert_eq!(right.source.source_start(), left.source_end());
    assert_eq!(right.source_end(), whole.source_end());
}

#[test]
fn serial_grade_order_bypass_and_still_match_the_exported_picture() {
    use studio_core::color::{ColorNode, ColorOperation, ColorWheel};
    require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let mut s = scene();
    let media = s.import(&colour(dir.path(), "grey.mp4", "gray", 1));
    let clip = s.picture(media, s.v1, 0, 24);
    let node = |name: &str, operation| ColorNode {
        id: ColorNodeId::new(),
        name: name.into(),
        enabled: true,
        operation,
    };
    let brighten = node(
        "Lift",
        ColorOperation::Correction {
            grade: Grade {
                brightness: 240,
                ..Grade::NEUTRAL
            },
        },
    );
    let invert = node(
        "Invert",
        ColorOperation::Lut {
            path: inverting_lut(dir.path()).display().to_string(),
        },
    );
    let warm = node(
        "Warm midtones",
        ColorOperation::Balance {
            shadows: ColorWheel::default(),
            midtones: ColorWheel {
                hue: 0,
                strength: 600,
            },
            highlights: ColorWheel::default(),
        },
    );
    let black = node(
        "Darken",
        ColorOperation::Curves {
            master: Tone {
                midtones: -500,
                ..Tone::default()
            },
            red: Tone::default(),
            blue: Tone::default(),
            green: Tone::default(),
        },
    );
    let mut sample = |nodes, name| {
        s.apply(EditCommand::SetClipColorNodes {
            clip_id: clip,
            nodes,
            expected: None,
        });
        let out = s.render_h264(dir.path(), name);
        let still = dir.path().join("compare.png");
        run_args(&still_plan(s.project(), s.project().first_sequence(), 12, &still).unwrap());
        let film = rgb_at(&out, 0.5, 160, 90);
        let paused = rgb_at(&still, 0.0, 160, 90);
        assert!(
            film.iter().zip(paused).all(|(&a, b)| near(a, b, 8)),
            "{film:?} vs {paused:?}"
        );
        film
    };
    let dark = sample(vec![brighten.clone(), invert.clone()], "dark.mp4");
    let light = sample(vec![invert.clone(), brighten.clone()], "light.mp4");
    assert!(
        i32::from(light[0]) - i32::from(dark[0]) > 60,
        "{light:?} vs {dark:?}"
    );
    let bypass = sample(
        vec![
            ColorNode {
                enabled: false,
                ..invert
            },
            brighten,
        ],
        "bypass.mp4",
    );
    assert!(bypass[0] > 150);
    let red = sample(vec![warm, black], "warm.mp4");
    assert!(i32::from(red[0]) - i32::from(red[2]) > 25, "{red:?}");
}

/// An 8-bit intermediate collapses this ramp to about 220 luma values even if the
/// master is subsequently tagged as 10-bit. Check the actual decoded samples.
#[test]
fn managed_prores_preserves_a_ten_bit_legal_ramp() {
    require_ffmpeg!();
    let dev_python =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.toolchain/color/bin/python");
    if std::env::var_os("STUDIO_COLOR_PYTHON").is_none() && !dev_python.is_file() {
        eprintln!("skipping managed render without the color runtime");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (width, height): (u16, u16) = (878, 32);
    let mut planes = Vec::new();
    for _ in 0..height {
        for x in 0..width {
            planes.extend_from_slice(&u16::min(940, 64 + x).to_le_bytes());
        }
    }
    for _ in 0..u32::from(width) * u32::from(height) {
        planes.extend_from_slice(&512u16.to_le_bytes());
    }
    let raw = dir.path().join("ramp.yuv");
    std::fs::write(&raw, planes).unwrap();
    let source = dir.path().join("ramp.mkv");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv422p10le",
            "-s",
            "878x32",
            "-r",
            "24",
            "-i",
            raw.to_str().unwrap(),
            "-c:v",
            "ffv1",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
            source.to_str().unwrap(),
        ],
    );
    let mut s = scene();
    s.apply(EditCommand::SetSequenceFormat {
        sequence_id: s.sequence,
        format: SequenceFormat {
            width: width.into(),
            height: height.into(),
            ..SequenceFormat::default()
        },
    });
    let media = s.import(&source);
    s.picture(media, s.v1, 0, 1);
    s.apply(EditCommand::SetSequenceColor {
        sequence_id: s.sequence,
        configuration: Some(color_management::TimelineColor::default()),
    });
    let output = dir.path().join("master.mov");
    let planned = plan(
        s.project(),
        s.project().first_sequence(),
        &RenderSettings::new(VideoCodec::ProRes422Hq),
        &output,
    )
    .unwrap();
    let result = planned
        .command(Path::new("ffmpeg"))
        .unwrap()
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let decoded = frame_bytes(&output, 0.0, "null", "yuv422p10le");
    for (x, pixel) in decoded[..usize::from(width) * 2]
        .chunks_exact(2)
        .enumerate()
    {
        assert_eq!(
            u16::from_le_bytes([pixel[0], pixel[1]]),
            u16::min(940, 64 + x as u16),
            "column {x}"
        );
    }
}

#[test]
fn a_managed_delivery_reads_each_grade_from_a_table_and_the_grade_shows() {
    // A grade is the same sum for every pixel of a clip, so it is worked out once as
    // a table and FFmpeg does the drawing. Nothing here goes through the frame
    // server, which is what made a managed render run at a frame a second.
    require_ffmpeg!();
    let dev_python =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.toolchain/color/bin/python");
    if std::env::var_os("STUDIO_COLOR_PYTHON").is_none() && !dev_python.is_file() {
        eprintln!("skipping managed render without the color runtime");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("grey.mp4");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x404040:s=160x90:r=24:d=1",
            "-pix_fmt",
            "yuv420p",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            source.to_str().unwrap(),
        ],
    );
    let mut s = scene();
    let media = s.import(&source);
    let clip = s.picture(media, s.v1, 0, 12);
    s.apply(EditCommand::SetSequenceColor {
        sequence_id: s.sequence,
        configuration: Some(color_management::TimelineColor::default()),
    });
    let render = |s: &Scene, name: &str| {
        let output = dir.path().join(name);
        let planned = plan(
            s.project(),
            s.project().first_sequence(),
            &RenderSettings::new(VideoCodec::H264),
            &output,
        )
        .unwrap();
        let frames = planned.managed.clone().expect("a managed sequence");
        assert!(!frames.piped, "an eight bit delivery is drawn by FFmpeg");
        let result = planned
            .command(Path::new("ffmpeg"))
            .unwrap()
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        (planned, luma_at(&output, 0.2))
    };

    // A clip with no node is already the picture: no table at all.
    let (plain, before) = render(&s, "plain.mp4");
    assert!(plain.managed.unwrap().bakes.is_empty());
    assert!(!plain.args.iter().any(|a| a.contains("lut3d")));

    let line = || {
        vec![
            color::CurvePoint { x: 0, y: 0 },
            color::CurvePoint { x: 1000, y: 1000 },
        ]
    };
    s.apply(EditCommand::SetClipColorNodes {
        clip_id: clip,
        nodes: vec![color::ColorNode {
            id: ColorNodeId::new(),
            name: "Lift".into(),
            enabled: true,
            operation: color::ColorOperation::Serial {
                // One stop up.
                exposure: 1000,
                temperature: 6500,
                tint: 0,
                pivot: 435,
                grade: Grade::NEUTRAL,
                wheels: [color::ColorWheel::default(); 4],
                curves: Box::new([line(), line(), line(), line()]),
                tone: color::ToneRanges::default(),
                hue_curves: Box::default(),
                range_wheels: [color::RangeWheel::default(); 3],
            },
        }],
        expected: None,
    });
    // The same table is what a player wears while it plays: one clip under the frame
    // has one, and a frame with nothing under it has none.
    let project = s.project();
    let sequence = project.first_sequence();
    let live = studio_core::export::managed::table_at(project, sequence, 3)
        .unwrap()
        .expect("one graded clip is the picture");
    assert!(live.is_file());
    assert_eq!(
        studio_core::export::managed::table_at(project, sequence, sequence.duration() + 5).unwrap(),
        None
    );
    let (graded, after) = render(&s, "graded.mp4");

    // A colour space transform does what it says and nothing is done that a node does
    // not do: read as gamma 2.4 and written as Rec.709-A, which a Mac shows with 1.961,
    // a level v becomes v^(2.4 / 1.961).
    let only_the_corrector = s
        .project()
        .first_sequence()
        .clips()
        .find(|(_, c)| c.id == clip)
        .unwrap()
        .1
        .color_nodes
        .clone();
    let mut with_transform = only_the_corrector.clone();
    with_transform.push(color::ColorNode {
        id: ColorNodeId::new(),
        name: "CST".into(),
        enabled: true,
        operation: color::ColorOperation::Conversion {
            input_space: color_management::ColorSpace::Rec709,
            input_gamma: color_management::Gamma::Gamma24,
            output_space: color_management::ColorSpace::Rec709,
            output_gamma: color_management::Gamma::Rec709A,
            tone_mapping: color_management::ToneMapping::None,
        },
    });
    s.apply(EditCommand::SetClipColorNodes {
        clip_id: clip,
        nodes: with_transform,
        expected: None,
    });
    let (_, mac) = render(&s, "for-mac.mp4");
    // `luma_at` reads the frame back as full-range grey, 0 to 255.
    let level = |code: u8| f64::from(code) / 255.0;
    let expected = level(after).powf(2.4 / 1.961);
    assert!(
        (level(mac) - expected).abs() < 0.02,
        "{after} becomes {mac}; expected about {:.0}",
        expected * 255.0
    );
    s.apply(EditCommand::SetClipColorNodes {
        clip_id: clip,
        nodes: only_the_corrector,
        expected: None,
    });
    assert_eq!(graded.managed.as_ref().unwrap().bakes[0].path, live);

    // Lumetri's controls reach the file through the same table: the midtones wheel's
    // level, OpenColorIO's tone range, lifts the grey, and putting it back puts it back.
    let graded_nodes = s
        .project()
        .first_sequence()
        .clips()
        .find(|(_, c)| c.id == clip)
        .unwrap()
        .1
        .color_nodes
        .clone();
    let mut lifted = graded_nodes.clone();
    if let color::ColorOperation::Serial { range_wheels, .. } = &mut lifted[0].operation {
        range_wheels[1].level = 500;
    }
    s.apply(EditCommand::SetClipColorNodes {
        clip_id: clip,
        nodes: lifted,
        expected: None,
    });
    let (_, midtones) = render(&s, "midtones.mp4");
    assert!(
        midtones > after.saturating_add(10),
        "a midtones level of +50 lifts {after} to {midtones}"
    );
    s.apply(EditCommand::SetClipColorNodes {
        clip_id: clip,
        nodes: graded_nodes,
        expected: None,
    });

    // A grade being dragged is the same table, as numbers from a worker that is kept
    // running: nothing jumps when the slider is let go, and after the first, one is
    // quick enough to follow a hand.
    let nodes = s
        .project()
        .first_sequence()
        .clips()
        .find(|(_, c)| c.id == clip)
        .unwrap()
        .1
        .color_nodes
        .clone();
    let started = std::time::Instant::now();
    let (size, values) = studio_core::export::managed::draft_cube(
        s.project(),
        s.project().first_sequence(),
        clip,
        nodes.clone(),
    )
    .unwrap()
    .expect("a graded clip has a table");
    let first = started.elapsed();
    let written: Vec<f32> = std::fs::read_to_string(&live)
        .unwrap()
        .lines()
        .skip(1)
        .flat_map(|line| {
            line.split_whitespace()
                .map(|v| v.parse::<f32>().unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(values.len(), (size * size * size * 3) as usize);
    let worst = values
        .iter()
        .zip(&written)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(worst < 1e-5, "the draft and the table differ by {worst}");
    // The clip's own colour effect is carried in the same table, worked out in scene
    // light as a master's is, and not filtered a second time on the encoded picture.
    s.effect(
        clip,
        Effect::Color {
            brightness: 200,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        },
    );
    let (effected, brighter) = render(&s, "effected.mp4");
    assert!(
        !effected.args.iter().any(|a| a.contains("eq=")),
        "the colour effect is in the table, not an eq filter"
    );
    assert_eq!(effected.managed.as_ref().unwrap().bakes[0].effects.len(), 1);
    assert!(
        brighter > after + 5,
        "the effect still shows: {after} then {brighter}"
    );

    let again = std::time::Instant::now();
    for _ in 0..5 {
        studio_core::export::managed::draft_cube(
            s.project(),
            s.project().first_sequence(),
            clip,
            nodes.clone(),
        )
        .unwrap();
    }
    let each = again.elapsed() / 5;
    eprintln!("draft table: first {first:?}, then {each:?} each");
    // A worker that has died is replaced on the next draft, which answers as before.
    let draft = || {
        studio_core::export::managed::draft_cube(
            s.project(),
            s.project().first_sequence(),
            clip,
            nodes.clone(),
        )
    };
    let (_, before_crash) = draft().unwrap().expect("a graded clip has a table");
    studio_core::export::managed::crash_draft_worker();
    let (_, after_crash) = draft()
        .expect("a dead worker is started again")
        .expect("a graded clip has a table");
    assert!(
        after_crash == before_crash,
        "the same grade, the same table"
    );

    // Loose, so a slow machine does not fail it: what it catches is a worker started
    // afresh for every table, which costs the first table's time each time.
    assert!(
        each < first,
        "a kept worker should answer faster than one being started, took {each:?} after {first:?}"
    );
    let frames = graded.managed.unwrap();
    assert_eq!(frames.bakes.len(), 1);
    assert!(frames.bakes[0].path.is_file(), "the table was made");
    assert!(graded.args.iter().any(|a| a.contains("lut3d")));
    // With an alpha plane: a picture with holes in it keeps them through its grade.
    assert!(graded
        .args
        .iter()
        .any(|a| a.contains("format=gbrap16le,lut3d")));
    assert!(
        after > before + 15,
        "a stop of exposure should show: {before} then {after}"
    );
}
