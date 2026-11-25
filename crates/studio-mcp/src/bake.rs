//! Baking 3D layers for a server with no window (ADR-0011).
//!
//! Only a webview can draw a scene, so the server starts the app as a worker
//! (`studio-app --bake <project>`) and waits for it. This module is the two halves of
//! that which have nothing to do with the protocol: finding the app, and running it
//! under a limit while a caller can still cancel.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The app's executable, and where it sits inside a bundle.
const EXECUTABLE: &str = "studio-app";
const IN_BUNDLE: &str = "Contents/MacOS/studio-app";
/// Where `target/debug` has the bundle `npm run tauri build -- --debug --bundles app`
/// makes, relative to the server's own folder.
const DEV_BUNDLE: &str = "bundle/macos/Studio.app";
const INSTALLED: &str = "/Applications/Studio.app/Contents/MacOS/studio-app";

/// Past the app's own limit, so that when it stops itself it is the one that says so.
pub const STARTUP_GRACE: Duration = Duration::from_secs(30);

/// How many of the app's last lines are kept to say why it failed.
const KEPT_LINES: usize = 6;

/// The app's executable, looked for in this order: `STUDIO_APP` (the executable or a
/// `Studio.app`), then the folder this server is in (the bundle in it, then a bare
/// executable), then `/Applications`.
///
/// The bundle comes before a bare `studio-app` beside the server on purpose. A plain
/// `cargo build` leaves an executable there that is built against the dev server and
/// has no frontend inside it, so it starts and draws nothing; the bundle has the
/// frontend embedded.
///
/// `is_file` is the filesystem, passed in so the order can be tested without one. A
/// `STUDIO_APP` that names nothing is an error and is not stepped over: it was written
/// by somebody who meant that one.
pub fn locate(
    named: Option<OsString>,
    beside: Option<&Path>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    if let Some(named) = named.filter(|n| !n.is_empty()) {
        let named = PathBuf::from(named);
        let exe = if named.extension().is_some_and(|e| e == "app") {
            named.join(IN_BUNDLE)
        } else {
            named.clone()
        };
        return if is_file(&exe) {
            Ok(exe)
        } else {
            Err(format!(
                "STUDIO_APP is {}, which is not the studio-app executable or a Studio.app",
                named.display()
            ))
        };
    }
    let near = beside
        .into_iter()
        .flat_map(|dir| [dir.join(DEV_BUNDLE).join(IN_BUNDLE), dir.join(EXECUTABLE)]);
    near.chain([PathBuf::from(INSTALLED)])
        .find(|candidate| is_file(candidate))
        .ok_or_else(|| "Studio is needed to bake 3D layers and was not found".to_string())
}

/// Run `app` on `project` until it ends, `limit` passes or `wanted` says to stop.
///
/// `line` is given each line the app prints, which is where it reports progress. The
/// app is killed whole (its process group) when stopped, so the FFmpeg it started goes
/// with it. The error is what the app last said.
pub fn run(
    app: &Path,
    project: &Path,
    limit: Duration,
    wanted: impl Fn() -> bool,
    mut line: impl FnMut(&str),
) -> Result<(), String> {
    let mut command = Command::new(app);
    // An argument vector, and the environment as it is: the app reads
    // STUDIO_SCENE_CACHE, STUDIO_FFMPEG and STUDIO_FFPROBE the way this server does.
    command
        .arg("--bake")
        .arg(project)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    studio_core::export::managed::isolated(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("{} could not be started: {e}", app.display()))?;
    let stderr = child.stderr.take().expect("stderr was piped");
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for said in BufReader::new(stderr).lines().map_while(Result::ok) {
            if send.send(said).is_err() {
                break;
            }
        }
    });

    let started = Instant::now();
    let mut tail: VecDeque<String> = VecDeque::new();
    let mut hear = |said: String, line: &mut dyn FnMut(&str)| {
        line(&said);
        if tail.len() == KEPT_LINES {
            tail.pop_front();
        }
        tail.push_back(said);
    };
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(said) => hear(said, &mut line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // The app closed its end: it is ending, and the status is next.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(50))
            }
        }
        let status = child.try_wait().map_err(|e| e.to_string())?;
        if let Some(status) = status {
            // Whatever it said last is still in the channel.
            while let Ok(said) = lines.try_recv() {
                hear(said, &mut line);
            }
            return if status.success() {
                Ok(())
            } else {
                Err(why(&tail))
            };
        }
        let stop = if started.elapsed() >= limit {
            Some(format!(
                "the app did not finish baking within {} seconds",
                limit.as_secs()
            ))
        } else if !wanted() {
            Some("cancelled by the client".to_string())
        } else {
            None
        };
        if let Some(stop) = stop {
            studio_core::export::managed::stop(&mut child);
            let _ = child.wait();
            return Err(stop);
        }
    }
}

/// The last thing the app said that was not progress, which is where it says why.
fn why(tail: &VecDeque<String>) -> String {
    tail.iter()
        .rev()
        .find(|l| !l.starts_with("bake: "))
        .map_or_else(
            || "the app stopped without saying why".to_string(),
            |l| l.trim_start_matches("studio-app: ").to_string(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A filesystem of exactly these files.
    fn files<'a>(list: &'a [&'a str]) -> impl Fn(&Path) -> bool + 'a {
        move |p| list.iter().any(|f| Path::new(f) == p)
    }

    const BUNDLE: &str = "/t/debug/bundle/macos/Studio.app/Contents/MacOS/studio-app";
    const BARE: &str = "/t/debug/studio-app";

    fn find(env: Option<&str>, fs: &[&str]) -> Result<PathBuf, String> {
        locate(
            env.map(OsString::from),
            Some(Path::new("/t/debug")),
            &files(fs),
        )
    }

    #[test]
    fn the_environment_wins_and_takes_an_executable_or_a_bundle() {
        let all = [BUNDLE, BARE, INSTALLED, "/mine/studio-app"];
        assert_eq!(
            find(Some("/mine/studio-app"), &all).unwrap(),
            Path::new("/mine/studio-app")
        );
        let bundled = ["/mine/Studio.app/Contents/MacOS/studio-app", BUNDLE];
        assert_eq!(
            find(Some("/mine/Studio.app"), &bundled).unwrap(),
            Path::new("/mine/Studio.app/Contents/MacOS/studio-app")
        );
    }

    #[test]
    fn a_wrong_environment_is_an_error_and_not_a_fallback() {
        let error = find(Some("/nowhere/Studio.app"), &[BUNDLE, INSTALLED]).unwrap_err();
        assert!(error.contains("STUDIO_APP") && error.contains("/nowhere/Studio.app"));
        // An empty value is no value.
        assert_eq!(find(Some(""), &[BARE]).unwrap(), Path::new(BARE));
    }

    #[test]
    fn the_bundle_beside_the_server_beats_a_bare_executable_and_the_install() {
        assert_eq!(
            find(None, &[BARE, BUNDLE, INSTALLED]).unwrap(),
            Path::new(BUNDLE)
        );
        assert_eq!(find(None, &[INSTALLED, BARE]).unwrap(), Path::new(BARE));
        assert_eq!(find(None, &[INSTALLED]).unwrap(), Path::new(INSTALLED));
    }

    #[test]
    fn nothing_found_says_what_is_needed() {
        let error = find(None, &[]).unwrap_err();
        assert!(error.contains("Studio is needed"));
    }

    #[test]
    fn a_server_with_no_folder_still_finds_the_install() {
        let found = locate(None, None, &files(&[INSTALLED])).unwrap();
        assert_eq!(found, Path::new(INSTALLED));
    }

    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join("app");
        std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    #[cfg(unix)]
    #[test]
    fn a_worker_that_succeeds_has_its_progress_forwarded() {
        let dir = tempfile::tempdir().unwrap();
        let app = script(
            dir.path(),
            "echo 'bake: Logo 0%' >&2; echo 'bake: Logo 100%' >&2",
        );
        let mut said = Vec::new();
        run(
            &app,
            Path::new("/p.studio"),
            Duration::from_secs(10),
            || true,
            |l| {
                said.push(l.to_string());
            },
        )
        .unwrap();
        assert_eq!(said, ["bake: Logo 0%", "bake: Logo 100%"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_worker_that_fails_says_why_in_its_own_words() {
        let dir = tempfile::tempdir().unwrap();
        let app = script(
            dir.path(),
            "echo 'bake: Logo 25%' >&2; echo 'studio-app: the bake failed: no FFmpeg' >&2; exit 1",
        );
        let error = run(
            &app,
            Path::new("/p.studio"),
            Duration::from_secs(10),
            || true,
            |_| {},
        )
        .unwrap_err();
        assert_eq!(error, "the bake failed: no FFmpeg");
    }

    #[cfg(unix)]
    #[test]
    fn a_worker_that_hangs_is_stopped_at_the_limit_and_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let app = script(dir.path(), "sleep 30");
        let error = run(
            &app,
            Path::new("/p.studio"),
            Duration::from_millis(300),
            || true,
            |_| {},
        )
        .unwrap_err();
        assert!(error.contains("did not finish"), "{error}");
        let error = run(
            &app,
            Path::new("/p.studio"),
            Duration::from_secs(30),
            || false,
            |_| {},
        )
        .unwrap_err();
        assert_eq!(error, "cancelled by the client");
    }

    #[test]
    fn an_app_that_cannot_be_started_is_said_so() {
        let error = run(
            Path::new("/no/such/studio-app"),
            Path::new("/p.studio"),
            Duration::from_secs(1),
            || true,
            |_| {},
        )
        .unwrap_err();
        assert!(error.contains("could not be started"));
    }
}
