//! The one long job: a render or a conform package.
//!
//! One at a time, because a render saturates the machine and two of them finish later
//! than one after the other would. Everything that starts, watches or stops the job is
//! here, so the window's export dialog and a tool call go through the same code and
//! cannot disagree about whether something is running.
//!
//! What the job is doing is kept as well as announced. The window hears events; a
//! caller that asks afterwards, as a tool does, reads the status left behind.

use crate::commands::{JobFinished, JobKind, JobProgress, EVENT_FINISHED, EVENT_PROGRESS};
use crate::error::{CommandError, CommandResult, ErrorCode};
use crate::state::{AppState, Job};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use studio_agent::JobStatus;
use studio_core::export::package::{self, PackagePlan};
use studio_core::export::render::{self, RenderPlan};
use studio_core::Project;
use tauri::{AppHandle, Emitter, Manager};

fn name(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Render => "render",
        JobKind::Package => "package",
    }
}

fn busy() -> CommandError {
    CommandError::new(ErrorCode::Busy, "another export is running")
}

fn set_status(app: &AppHandle, status: JobStatus) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.job_status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }
}

fn progress(app: &AppHandle, kind: JobKind, fraction: f64) {
    let fraction = fraction.clamp(0.0, 1.0);
    set_status(
        app,
        JobStatus::Running {
            kind: name(kind).into(),
            fraction,
        },
    );
    let _ = app.emit(EVENT_PROGRESS, JobProgress { kind, fraction });
}

/// What the job is doing, or how the last one ended.
pub fn status(state: &AppState) -> JobStatus {
    state
        .job_status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Run FFmpeg with a finished plan. Returns as soon as it has started.
pub fn start_render(
    app: &AppHandle,
    state: &AppState,
    plan: RenderPlan,
    output: PathBuf,
) -> CommandResult<()> {
    let ffmpeg = state.ffmpeg().ok_or_else(|| {
        CommandError::new(
            ErrorCode::Tool,
            "ffmpeg was not found. Install FFmpeg (brew install ffmpeg).",
        )
    })?;
    let mut job = state.job.lock().unwrap_or_else(|e| e.into_inner());
    if job.is_some() {
        return Err(busy());
    }
    // Written beside the destination and moved over it only once it is whole. A render
    // that fails or is cancelled then leaves nothing behind, and above all leaves alone
    // a file that was already at the destination: deleting the partial output used to
    // mean deleting whatever was there, including a good render being replaced.
    let partial = render::partial_path(&output);
    let cleanup = plan.cleanup.clone();
    let plan = plan.retargeted(&partial);

    let mut child = Command::new(ffmpeg)
        .args(&plan.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let shared = Arc::new(Mutex::new(Some(child)));
    let cancel_requested = Arc::new(AtomicBool::new(false));
    *job = Some(Job {
        child: shared.clone(),
        cancel_requested: cancel_requested.clone(),
    });
    drop(job);
    let app = app.clone();
    progress(&app, JobKind::Render, 0.0);

    // Drain stderr on its own thread so a chatty FFmpeg never blocks on a full pipe.
    let stderr_reader = thread::spawn(move || {
        let mut text = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if text.len() < 16 * 1024 {
                text.push_str(&line);
                text.push('\n');
            }
        }
        text
    });

    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(us) = render::parse_progress(&line) {
                progress(
                    &app,
                    JobKind::Render,
                    us as f64 / plan.duration_us.max(1) as f64,
                );
            }
        }
        let status = shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .map(|mut c| c.wait());
        let errors = stderr_reader.join().unwrap_or_default();
        // Whether it was cancelled is decided here, by how it ended. A request to stop
        // that arrives as the render finishes kills nothing, the process has already
        // exited cleanly, and the result is a finished render: taking the request's
        // word for it used to throw a completed file away.
        let asked = cancel_requested.load(Ordering::SeqCst);
        let (result, cancelled) = match status {
            Some(Ok(s)) if s.success() => (Ok(()), false),
            Some(Ok(_)) if asked => (Err("cancelled".to_string()), true),
            Some(Ok(_)) => (Err(last_line(&errors)), false),
            Some(Err(e)) => (Err(e.to_string()), false),
            None => (Err("cancelled".to_string()), true),
        };
        let result = result.and_then(|()| {
            std::fs::rename(&partial, &output)
                .map_err(|e| format!("the render finished but could not be moved into place: {e}"))
        });
        if result.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        // What was made only so this could run, gone however it ended.
        for file in &cleanup {
            let _ = std::fs::remove_file(file);
        }
        finish(
            &app,
            JobKind::Render,
            output.display().to_string(),
            result,
            cancelled,
        );
    });
    Ok(())
}

/// Copy a conform package. Returns as soon as it has started.
pub fn start_package(
    app: &AppHandle,
    state: &AppState,
    original: Project,
    plan: PackagePlan,
) -> CommandResult<()> {
    let mut job = state.job.lock().unwrap_or_else(|e| e.into_inner());
    if job.is_some() {
        return Err(busy());
    }
    let total = plan.total_bytes().max(1);
    *job = Some(Job {
        child: Arc::new(Mutex::new(None)),
        cancel_requested: Arc::new(AtomicBool::new(false)),
    });
    drop(job);
    let app = app.clone();
    progress(&app, JobKind::Package, 0.0);

    thread::spawn(move || {
        let progress_app = app.clone();
        let result = package::write(&original, &plan, |bytes| {
            progress(&progress_app, JobKind::Package, bytes as f64 / total as f64);
        });
        finish(
            &app,
            JobKind::Package,
            plan.root.display().to_string(),
            result.map_err(|e| e.to_string()),
            false,
        );
    });
    Ok(())
}

/// Stop the running render. False when there was nothing that could be stopped.
pub fn cancel(state: &AppState) -> bool {
    let job = state.job.lock().unwrap_or_else(|e| e.into_inner());
    let Some(job) = job.as_ref() else {
        return false;
    };
    // Killed where it is rather than taken: the thread waiting on it stays the one
    // that reaps it and says how it ended.
    let mut child = job.child.lock().unwrap_or_else(|e| e.into_inner());
    let Some(child) = child.as_mut() else {
        return false;
    };
    job.cancel_requested.store(true, Ordering::SeqCst);
    let _ = child.kill();
    true
}

fn finish(
    app: &AppHandle,
    kind: JobKind,
    output: String,
    result: Result<(), String>,
    cancelled: bool,
) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    let finished = JobFinished {
        kind,
        ok: result.is_ok(),
        cancelled,
        output,
        message: result.err(),
    };
    set_status(
        app,
        JobStatus::Finished {
            kind: name(kind).into(),
            ok: finished.ok,
            cancelled: finished.cancelled,
            output: finished.output.clone(),
            message: finished.message.clone(),
        },
    );
    let _ = app.emit(EVENT_FINISHED, finished);
}

fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("ffmpeg failed")
        .to_string()
}
