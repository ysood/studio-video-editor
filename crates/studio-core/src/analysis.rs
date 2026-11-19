//! FFmpeg analysis passes over one media file: argument builders and output parsers.
//!
//! Everything here is pure. A host runs `ffmpeg` with the returned argument vector
//! (never through a shell) and hands back stderr and stdout concatenated as one string.
//! That output is untrusted, so every parser tolerates missing, malformed, reordered or
//! truncated lines and never panics.
//!
//! When a [`Window`] start is given, FFmpeg seeks before decoding and every time it
//! prints is relative to that seek point. The parsers return those relative times
//! unchanged; the caller adds the window offset.

use crate::time::Micros;

/// A stretch of a file, in microseconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_us: Micros,
    pub end_us: Micros,
}

/// Which part of the file to analyse. None of either means from the start / to the end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub start_us: Option<Micros>,
    pub duration_us: Option<Micros>,
}

/// EBU R128 measurements of the analysed window.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
    pub range_lu: f64,
}

/// Which streams a pass reads. Skipping the other kind keeps FFmpeg from decoding it.
#[derive(Clone, Copy)]
enum Stream {
    Audio,
    Video,
}

fn seconds_arg(us: Micros) -> String {
    format!("{:.6}", us as f64 / 1_000_000.0)
}

/// Shared prefix and input. `-v info` is the quietest level that still prints the
/// filters' reports (they log at info), and `-nostats` removes the progress line.
fn base_args(
    path: &str,
    window: Window,
    stream: Stream,
    filter_flag: &str,
    filter: String,
) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "info", "-nostats"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // Options before `-i` apply to the input, so FFmpeg seeks and trims instead of
    // decoding everything and discarding it.
    if let Some(start) = window.start_us {
        args.push("-ss".into());
        args.push(seconds_arg(start.max(0)));
    }
    if let Some(duration) = window.duration_us {
        args.push("-t".into());
        args.push(seconds_arg(duration.max(1)));
    }
    args.push(match stream {
        Stream::Audio => "-vn".into(),
        Stream::Video => "-an".into(),
    });
    args.push("-i".into());
    // The `file:` prefix stops a path starting with `-` or containing `:` being read
    // as an option or a protocol.
    args.push(format!("file:{path}"));
    args.push(filter_flag.into());
    args.push(filter);
    args.extend(["-f", "null", "-"].iter().map(|s| s.to_string()));
    args
}

pub const MAX_SHEET_FRAMES: u32 = 36;

/// How a number of frames is laid out on a contact sheet: as near square as it goes,
/// wider than tall, since the frames themselves are.
pub fn sheet_grid(frames: u32) -> (u32, u32) {
    let frames = frames.clamp(1, MAX_SHEET_FRAMES);
    let columns = (f64::from(frames)).sqrt().ceil() as u32;
    (columns, frames.div_ceil(columns))
}

/// Arguments that write `frames` frames, evenly spaced through the window, to one
/// image laid out as a grid: a contact sheet, or with one frame a thumbnail.
///
/// Each frame is `tile_width` wide. The window has to have a length, since the spacing
/// is worked out from it.
pub fn contact_sheet_args(
    path: &str,
    window: Window,
    frames: u32,
    tile_width: u32,
    output: &str,
) -> Vec<String> {
    let frames = frames.clamp(1, MAX_SHEET_FRAMES);
    let width = tile_width.clamp(64, 1920);
    let (columns, rows) = sheet_grid(frames);
    let length = window.duration_us.unwrap_or(1).max(1) as f64 / 1_000_000.0;
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error", "-y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(start) = window.start_us {
        args.push("-ss".into());
        args.push(seconds_arg(start.max(0)));
    }
    if let Some(duration) = window.duration_us {
        args.push("-t".into());
        args.push(seconds_arg(duration.max(1)));
    }
    args.push("-an".into());
    args.push("-i".into());
    args.push(format!("file:{path}"));
    args.push("-vf".into());
    // One frame every length/frames seconds, the first at the start. Even height,
    // because JPEG and most players want one.
    let mut filter = format!("fps={:.6},scale={width}:-2", f64::from(frames) / length);
    if frames > 1 {
        filter.push_str(&format!(",tile={columns}x{rows}"));
    }
    args.push(filter);
    args.extend(
        ["-frames:v", "1", "-update", "1"]
            .iter()
            .map(|s| s.to_string()),
    );
    args.push(format!("file:{output}"));
    args
}

/// Arguments that write the window of a file to a new file without decoding it: the
/// same pictures and sound, bit for bit, in a fraction of the time a render takes.
///
/// A stream can only be cut where a keyframe is, so the copy starts at the keyframe at
/// or before the window's start and may be a little longer than asked. That is the
/// price of not re-encoding, and the caller is told so rather than left to find out.
pub fn copy_args(path: &str, window: Window, output: &str) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-v", "error", "-y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(start) = window.start_us {
        args.push("-ss".into());
        args.push(seconds_arg(start.max(0)));
    }
    if let Some(duration) = window.duration_us {
        args.push("-t".into());
        args.push(seconds_arg(duration.max(1)));
    }
    args.push("-i".into());
    args.push(format!("file:{path}"));
    // Picture and sound, whichever there are, and nothing else: a data or timecode
    // track is not something every container will take a copy of.
    args.extend(
        [
            "-map",
            "0:v?",
            "-map",
            "0:a?",
            "-c",
            "copy",
            "-avoid_negative_ts",
            "make_zero",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args.push(format!("file:{output}"));
    args
}

/// Clamp, mapping NaN to the lower bound so a bad input never becomes `NaN` text.
fn clamp(value: f64, lo: f64, hi: f64) -> f64 {
    if value.is_nan() {
        lo
    } else {
        value.clamp(lo, hi)
    }
}

pub fn silence_args(
    path: &str,
    window: Window,
    threshold_db: f64,
    min_seconds: f64,
) -> Vec<String> {
    let db = clamp(threshold_db, -90.0, 0.0);
    let d = clamp(min_seconds, 0.05, 3600.0);
    base_args(
        path,
        window,
        Stream::Audio,
        "-af",
        format!("silencedetect=noise={db:.3}dB:d={d:.3}"),
    )
}

/// Silent stretches, sorted by start. Times are relative to the analysed window's start.
///
/// `duration_us` closes a silence that runs to the end of the analysed range: FFmpeg
/// prints `silence_start` without a `silence_end` there. It is measured from the same
/// origin as the printed times, so pass the window's length, not the file's.
pub fn parse_silence(output: &str, duration_us: Option<Micros>) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut open: Option<Micros> = None;
    for line in output.lines() {
        if !line.contains("silencedetect") {
            continue;
        }
        if let Some(t) = value_after(line, "silence_start:") {
            // A start with one already open means the earlier end line was lost.
            // Seeking can print a tiny negative start, which is the window edge.
            open = Some(t.max(0));
        } else if let Some(t) = value_after(line, "silence_end:") {
            if let Some(start) = open.take() {
                push_span(&mut spans, start, t);
            }
        }
    }
    if let (Some(start), Some(end)) = (open, duration_us) {
        push_span(&mut spans, start, end);
    }
    spans.sort_by_key(|s| (s.start_us, s.end_us));
    spans
}

// Scene detection uses `select` with `showinfo` rather than `scdet`: the `scene`
// score is the documented 0..1 measure that matches the threshold callers pass, it
// exists in every FFmpeg build since 2.x (`scdet` arrived in 4.4 and scores on a
// different 0..100 scale), and showinfo's `pts_time` is stable across versions.
pub fn scene_args(path: &str, window: Window, threshold: f64) -> Vec<String> {
    let t = clamp(threshold, 0.01, 1.0);
    base_args(
        path,
        window,
        Stream::Video,
        "-vf",
        format!("select='gt(scene,{t:.3})',showinfo"),
    )
}

/// Times of detected cuts, ascending and deduplicated. Times are relative to the
/// analysed window's start.
pub fn parse_scenes(output: &str) -> Vec<Micros> {
    let mut times: Vec<Micros> = output
        .lines()
        .filter(|l| l.contains("showinfo"))
        .filter_map(|l| value_after(l, "pts_time:"))
        .filter(|t| *t >= 0)
        .collect();
    times.sort_unstable();
    times.dedup();
    times
}

pub fn black_args(path: &str, window: Window, min_seconds: f64) -> Vec<String> {
    let d = clamp(min_seconds, 0.05, 3600.0);
    base_args(
        path,
        window,
        Stream::Video,
        "-vf",
        format!("blackdetect=d={d:.3}"),
    )
}

/// Black stretches, sorted by start. Times are relative to the analysed window's start.
/// FFmpeg flushes a black run that reaches the end of the input, so no duration is needed.
pub fn parse_black(output: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for line in output.lines() {
        if !line.contains("blackdetect") {
            continue;
        }
        if let (Some(start), Some(end)) = (
            value_after(line, "black_start:"),
            value_after(line, "black_end:"),
        ) {
            push_span(&mut spans, start, end);
        }
    }
    spans.sort_by_key(|s| (s.start_us, s.end_us));
    spans
}

pub fn loudness_args(path: &str, window: Window) -> Vec<String> {
    base_args(
        path,
        window,
        Stream::Audio,
        "-af",
        "loudnorm=print_format=json".into(),
    )
}

/// Integrated loudness, true peak and loudness range of the analysed window. `None`
/// when no complete JSON object is found or the integrated value is not finite (a
/// silent file reports `-inf`).
pub fn parse_loudness(output: &str) -> Option<Loudness> {
    // The object follows a log prefix line and precedes a progress tail, so locate it
    // by its first key and walk out to the braces around it.
    let key = output.rfind("\"input_i\"")?;
    let open = output[..key].rfind('{')?;
    let close = key + output[key..].find('}')?;
    let value: serde_json::Value = serde_json::from_str(&output[open..=close]).ok()?;
    let read = |name: &str| -> Option<f64> {
        match value.get(name)? {
            serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
            serde_json::Value::Number(n) => n.as_f64(),
            _ => None,
        }
    };
    let integrated = read("input_i").filter(|v| v.is_finite())?;
    Some(Loudness {
        integrated_lufs: integrated,
        // A near-silent window can report an infinite peak or no range.
        true_peak_dbtp: read("input_tp").unwrap_or(f64::NEG_INFINITY),
        range_lu: read("input_lra").filter(|v| v.is_finite()).unwrap_or(0.0),
    })
}

fn push_span(spans: &mut Vec<Span>, start_us: Micros, end_us: Micros) {
    if end_us > start_us {
        spans.push(Span { start_us, end_us });
    }
}

/// The number right after `key` in `line`, as rounded microseconds.
fn value_after(line: &str, key: &str) -> Option<Micros> {
    let rest = line[line.find(key)? + key.len()..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(rest.len());
    let seconds: f64 = rest[..end].parse().ok()?;
    if !seconds.is_finite() || seconds.abs() > 1e9 {
        return None;
    }
    Some((seconds * 1_000_000.0).round() as Micros)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    const SILENCE_OUT: &str = "Input #0, wav, from 'file:s.wav':\n  Duration: 00:00:04.00, bitrate: 705 kb/s\n[silencedetect @ 0x128e1f750] silence_start: 1\n[silencedetect @ 0x128e1f750] silence_end: 3.00002 | silence_duration: 2.00002\nsize=N/A time=00:00:03.99 bitrate=N/A speed=2.41e+03x    \n";

    // With `-ss 0.5 -t 2.0` there is no end line: the silence runs to the window's end.
    const SILENCE_TO_END: &str = "[silencedetect @ 0x132004220] silence_start: 0.5\nsize=N/A time=00:00:01.99 bitrate=N/A speed=2.16e+03x    \nvideo:0kB audio:172kB subtitle:0kB other streams:0kB global headers:0kB muxing overhead: unknown\n";

    const SCENE_OUT: &str = "[Parsed_showinfo_1 @ 0x132f92af0] config in time_base: 1/12800, frame_rate: 25/1\n[Parsed_showinfo_1 @ 0x132f92af0] n:   0 pts:  12800 pts_time:1       duration:    512 duration_time:0.04    pos:     1121 fmt:yuv420p sar:1/1 s:64x64 i:P iskey:1 type:I checksum:F0790878 plane_checksum:[7B9E901E 509EC02D 0F9FB80F] mean:[41 240 110] stdev:[0.0 0.0 0.0]\n[Parsed_showinfo_1 @ 0x132f92af0] color_range:unknown color_space:unknown color_primaries:unknown color_trc:unknown\n";

    const BLACK_OUT: &str =
        "[blackdetect @ 0x12d604fe0] black_start:1 black_end:2.48 black_duration:1.48\n";

    const LOUD_OUT: &str = "video:0kB audio:1125kB subtitle:0kB\n[Parsed_loudnorm_0 @ 0x14d004100] \n{\n\t\"input_i\" : \"-41.05\",\n\t\"input_tp\" : \"-38.05\",\n\t\"input_lra\" : \"0.00\",\n\t\"input_thresh\" : \"-51.05\",\n\t\"output_i\" : \"-23.96\",\n\t\"output_tp\" : \"-20.96\",\n\t\"output_lra\" : \"0.00\",\n\t\"output_thresh\" : \"-33.96\",\n\t\"normalization_type\" : \"dynamic\",\n\t\"target_offset\" : \"-0.04\"\n}\n";

    const LOUD_INF: &str = "[Parsed_loudnorm_0 @ 0x14a619cf0] \n{\n\t\"input_i\" : \"-inf\",\n\t\"input_tp\" : \"-inf\",\n\t\"input_lra\" : \"0.00\",\n\t\"input_thresh\" : \"-70.00\",\n\t\"target_offset\" : \"inf\"\n}\n";

    fn sp(a: Micros, b: Micros) -> Span {
        Span {
            start_us: a,
            end_us: b,
        }
    }

    #[test]
    fn silence_real_output() {
        assert_eq!(
            parse_silence(SILENCE_OUT, Some(4_000_000)),
            vec![sp(1_000_000, 3_000_020)]
        );
    }

    #[test]
    fn silence_runs_to_end() {
        assert_eq!(
            parse_silence(SILENCE_TO_END, Some(2_000_000)),
            vec![sp(500_000, 2_000_000)]
        );
        assert!(parse_silence(SILENCE_TO_END, None).is_empty());
    }

    #[test]
    fn silence_end_printed_after_flush_still_pairs() {
        let out = format!(
            "{SILENCE_TO_END}[silencedetect @ 0x1] silence_end: 2 | silence_duration: 1.5\n"
        );
        assert_eq!(
            parse_silence(&out, Some(9_000_000)),
            vec![sp(500_000, 2_000_000)]
        );
    }

    #[test]
    fn silence_garbage_and_truncation() {
        let out = "junk\n[silencedetect @ 0x1] silence_start: abc\n[silencedetect @ 0x1] silence_start: 2\nnoise silence_end: 9\n[silencedetect @ 0x1] silence_end: 3 | x\n[silencedetect @ 0x1] silence_end: 4\n[silencedetect @ 0x1] silence_start: 5\n[silencedetect @ 0x1] silence_end: 5\n[silencedetect @ 0x1] silence_start: 6\n[silencedetect @ 0x1] silence_end: 7\n[silencedetect @ 0x1] silence_start: 8\n[silencedetect @ 0x1] silence_e";
        assert_eq!(
            parse_silence(out, None),
            vec![sp(2_000_000, 3_000_000), sp(6_000_000, 7_000_000)]
        );
        assert!(parse_silence("", Some(1)).is_empty());
    }

    #[test]
    fn silence_negative_start_is_clamped_and_sorted() {
        let out = "[silencedetect @ 0x1] silence_start: 5\n[silencedetect @ 0x1] silence_end: 6\n[silencedetect @ 0x1] silence_start: -0.000021\n[silencedetect @ 0x1] silence_end: 1\n";
        assert_eq!(
            parse_silence(out, None),
            vec![sp(0, 1_000_000), sp(5_000_000, 6_000_000)]
        );
    }

    #[test]
    fn scenes_real_and_messy() {
        assert_eq!(parse_scenes(SCENE_OUT), vec![1_000_000]);
        let out = "[Parsed_showinfo_1 @ 0x1] n: 3 pts_time:4.5 x\n[Parsed_showinfo_1 @ 0x1] n: 1 pts_time:2.04 x\n[Parsed_showinfo_1 @ 0x1] n: 3 pts_time:4.5 x\npts_time:9\n[Parsed_showinfo_1 @ 0x1] pts_time:nan\n[Parsed_showinfo_1 @ 0x1] pts_time:";
        assert_eq!(parse_scenes(out), vec![2_040_000, 4_500_000]);
        assert!(parse_scenes("").is_empty());
    }

    #[test]
    fn black_real_and_messy() {
        assert_eq!(parse_black(BLACK_OUT), vec![sp(1_000_000, 2_480_000)]);
        let out = "[blackdetect @ 0x1] black_start:3 black_end:4 black_duration:1\n[blackdetect @ 0x1] black_start:1 black_end:2\n[blackdetect @ 0x1] black_start:5 black_end:5\n[blackdetect @ 0x1] black_start:6\n[blackdetect @ 0x1] black_start:x black_end:7\nblack_start:8 black_end:9\n[blackdetect @ 0x1] black_sta";
        assert_eq!(
            parse_black(out),
            vec![sp(1_000_000, 2_000_000), sp(3_000_000, 4_000_000)]
        );
        assert!(parse_black("").is_empty());
    }

    #[test]
    fn loudness_parses_and_rejects() {
        let l = parse_loudness(LOUD_OUT).unwrap();
        assert_eq!(l.integrated_lufs, -41.05);
        assert_eq!(l.true_peak_dbtp, -38.05);
        assert_eq!(l.range_lu, 0.0);
        assert!(parse_loudness(LOUD_INF).is_none());
        assert!(parse_loudness("").is_none());
        assert!(parse_loudness(&LOUD_OUT[..LOUD_OUT.len() - 30]).is_none());
        assert!(parse_loudness("{ \"input_i\" : \"abc\" }").is_none());
        assert!(parse_loudness("\"input_i\" } {").is_none());
    }

    #[test]
    fn args_place_window_before_input() {
        let w = Window {
            start_us: Some(1_500_000),
            duration_us: Some(2_000_000),
        };
        let a = silence_args("a.wav", w, -50.0, 0.5);
        let pos = |s: &str| a.iter().position(|x| x == s).unwrap();
        assert_eq!(
            &a[..5],
            ["-hide_banner", "-nostdin", "-v", "info", "-nostats"]
        );
        assert_eq!(a[pos("-ss") + 1], "1.500000");
        assert_eq!(a[pos("-t") + 1], "2.000000");
        assert!(pos("-ss") < pos("-i") && pos("-t") < pos("-i"));
        assert_eq!(a[pos("-i") + 1], "file:a.wav");
        assert!(a.contains(&"-vn".to_string()) && !a.contains(&"-an".to_string()));
        assert_eq!(&a[a.len() - 3..], ["-f", "null", "-"]);
        let none = black_args("v.mp4", Window::default(), 0.5);
        assert!(!none.contains(&"-ss".to_string()) && !none.contains(&"-t".to_string()));
        assert!(none.contains(&"-an".to_string()));
    }

    #[test]
    fn args_prefix_protects_odd_paths() {
        let a = loudness_args("-evil:x.wav", Window::default());
        assert!(a.contains(&"file:-evil:x.wav".to_string()));
    }

    #[test]
    fn args_clamp_and_avoid_scientific_notation() {
        let has = |a: &[String], s: &str| a.contains(&s.to_string());
        let w = Window::default();
        let a = silence_args("a", w, -500.0, 1e-9);
        assert!(has(&a, "silencedetect=noise=-90.000dB:d=0.050"));
        let a = silence_args("a", w, 12.0, 1e12);
        assert!(has(&a, "silencedetect=noise=0.000dB:d=3600.000"));
        let a = silence_args("a", w, f64::NAN, f64::NAN);
        assert!(has(&a, "silencedetect=noise=-90.000dB:d=0.050"));
        assert!(has(
            &scene_args("a", w, 0.0),
            "select='gt(scene,0.010)',showinfo"
        ));
        assert!(has(
            &scene_args("a", w, 7.0),
            "select='gt(scene,1.000)',showinfo"
        ));
        assert!(has(&black_args("a", w, 1e-12), "blackdetect=d=0.050"));
        let tiny = Window {
            start_us: Some(1),
            duration_us: Some(1),
        };
        let a = loudness_args("a", tiny);
        assert_eq!(a.iter().filter(|s| *s == "0.000001").count(), 2);
    }

    // End to end against the real binary. Each test skips when ffmpeg is not runnable.

    fn have_ffmpeg() -> bool {
        Command::new("ffmpeg").arg("-version").output().is_ok()
    }

    fn ffmpeg(args: &[&str]) {
        let out = Command::new("ffmpeg")
            .args(["-y", "-hide_banner", "-nostdin", "-v", "error"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn analyse(args: Vec<String>) -> String {
        let out = Command::new("ffmpeg").args(&args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        )
    }

    fn near(a: Micros, b: Micros) -> bool {
        (a - b).abs() < 100_000
    }

    fn s(p: &Path) -> &str {
        p.to_str().unwrap()
    }

    #[test]
    fn e2e_silence() {
        if !have_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.wav");
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:d=1",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=mono:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:d=1",
            "-filter_complex",
            "[0][1][2]concat=n=3:v=0:a=1",
            s(&f),
        ]);
        let out = analyse(silence_args(s(&f), Window::default(), -50.0, 0.5));
        let spans = parse_silence(&out, Some(4_000_000));
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert!(
            near(spans[0].start_us, 1_000_000) && near(spans[0].end_us, 3_000_000),
            "{spans:?}"
        );
        // A window starting mid-silence reports times relative to the seek point.
        let w = Window {
            start_us: Some(2_000_000),
            duration_us: None,
        };
        let spans = parse_silence(
            &analyse(silence_args(s(&f), w, -50.0, 0.5)),
            Some(2_000_000),
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert!(
            near(spans[0].start_us, 0) && near(spans[0].end_us, 1_000_000),
            "{spans:?}"
        );
    }

    #[test]
    fn e2e_scene() {
        if !have_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("v.mp4");
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x64:r=25:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x64:r=25:d=1",
            "-filter_complex",
            "[0][1]concat=n=2:v=1:a=0",
            "-pix_fmt",
            "yuv420p",
            s(&f),
        ]);
        let cuts = parse_scenes(&analyse(scene_args(s(&f), Window::default(), 0.4)));
        assert_eq!(cuts.len(), 1, "{cuts:?}");
        assert!(near(cuts[0], 1_000_000), "{cuts:?}");
    }

    #[test]
    fn e2e_black() {
        if !have_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("b.mp4");
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x64:r=25:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:r=25:d=1.5",
            "-filter_complex",
            "[0][1]concat=n=2:v=1:a=0",
            "-pix_fmt",
            "yuv420p",
            s(&f),
        ]);
        let spans = parse_black(&analyse(black_args(s(&f), Window::default(), 0.5)));
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert!(
            near(spans[0].start_us, 1_000_000) && near(spans[0].end_us, 2_500_000),
            "{spans:?}"
        );
    }

    #[test]
    fn e2e_loudness() {
        if !have_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("l.wav");
        // `sine` peaks at about -18 dBFS, so -2 dB brings it to -20 dBFS. A mono sine
        // measures its peak minus 3.01 dB (RMS) minus 0.69 dB (K-weighting offset).
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "sine=f=1000:d=3",
            "-af",
            "volume=-2dB",
            s(&f),
        ]);
        let l = parse_loudness(&analyse(loudness_args(s(&f), Window::default()))).unwrap();
        assert!((l.integrated_lufs - -23.7).abs() < 2.0, "{l:?}");
        assert!(
            l.true_peak_dbtp < -18.0 && l.true_peak_dbtp > -22.0,
            "{l:?}"
        );
        // A silent file has no finite loudness.
        let q = dir.path().join("q.wav");
        ffmpeg(&["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono:d=2", s(&q)]);
        assert!(parse_loudness(&analyse(loudness_args(s(&q), Window::default()))).is_none());
    }
}
