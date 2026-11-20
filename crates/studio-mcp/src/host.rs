//! What a process with no window can do beyond the document: read files, run FFmpeg
//! and ffprobe, and write what it is handed.
//!
//! The same work the desktop shell does behind its own `Host`, without an app to
//! report progress to. A render runs on a thread and its status is kept for whoever
//! asks, since there is nobody to send an event to.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use studio_agent::host::ImportFailure;
use studio_agent::{Host, JobStatus, ToolError};
use studio_core::export::package::{self, PackagePlan};
use studio_core::export::render::{self, RenderPlan};
use studio_core::ids::MediaId;
use studio_core::model::{MediaAsset, Project};
use studio_core::probe;

/// The running job, shared with the thread that is doing it.
struct Job {
    status: Mutex<JobStatus>,
    child: Mutex<Option<Child>>,
    /// Set when the job was asked to stop. How it actually ended is for the thread
    /// waiting on it to say.
    cancel_requested: AtomicBool,
}

impl Default for JobState {
    fn default() -> Self {
        Self(Arc::new(Job {
            status: Mutex::new(JobStatus::Idle),
            child: Mutex::new(None),
            cancel_requested: AtomicBool::new(false),
        }))
    }
}

#[derive(Clone)]
struct JobState(Arc<Job>);

impl JobState {
    fn set(&self, status: JobStatus) {
        *self.0.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }

    fn get(&self) -> JobStatus {
        self.0
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn running(&self) -> bool {
        matches!(self.get(), JobStatus::Running { .. })
    }
}

/// The requests that have been read and not yet answered, and whether each has been
/// cancelled. Shared between the thread that reads and the one that works.
#[derive(Default)]
pub struct Inflight(Mutex<HashMap<String, bool>>);

impl Inflight {
    // JSON ids are numbers or strings; their text form tells `1` from `"1"`.
    fn key(id: &serde_json::Value) -> String {
        id.to_string()
    }

    fn table(&self) -> std::sync::MutexGuard<'_, HashMap<String, bool>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A request was read.
    pub fn begin(&self, id: &serde_json::Value) {
        self.table().insert(Self::key(id), false);
    }

    /// Mark a request cancelled. One that is not here (never sent, or already
    /// answered) is ignored, so a late cancel cannot hit a later request that reuses
    /// the id.
    pub fn cancel(&self, id: &serde_json::Value) {
        if let Some(cancelled) = self.table().get_mut(&Self::key(id)) {
            *cancelled = true;
        }
    }

    pub fn cancelled(&self, id: &serde_json::Value) -> bool {
        self.table().get(&Self::key(id)).copied().unwrap_or(false)
    }

    /// The request is over. Says whether it was cancelled, in which case it is not
    /// to be answered.
    pub fn finish(&self, id: Option<&serde_json::Value>) -> bool {
        id.and_then(|id| self.table().remove(&Self::key(id)))
            .unwrap_or(false)
    }
}

pub struct FileHost {
    job: JobState,
    inflight: Arc<Inflight>,
    /// The request being worked on, so a long child can be stopped when it is cancelled.
    current: RefCell<Option<serde_json::Value>>,
    /// The token the caller gave to hear how that request is getting on, if it gave one.
    progress: RefCell<Option<serde_json::Value>>,
    /// Where messages to the caller are written, one line at a time.
    out: Arc<std::sync::Mutex<std::io::Stdout>>,
    /// Media whose file was missing the last time the document was looked at.
    offline: RefCell<Vec<MediaId>>,
    /// The folders a caller may have files written in.
    roots: Vec<PathBuf>,
}

impl FileHost {
    /// A host that writes only inside `roots`: the project's own folder, and whatever
    /// else was named when the server was started.
    pub fn new(
        roots: Vec<PathBuf>,
        inflight: Arc<Inflight>,
        out: Arc<std::sync::Mutex<std::io::Stdout>>,
    ) -> Self {
        Self {
            job: JobState::default(),
            inflight,
            current: RefCell::new(None),
            progress: RefCell::new(None),
            out,
            offline: RefCell::new(Vec::new()),
            roots,
        }
    }
}

/// `STUDIO_FFMPEG` or `STUDIO_FFPROBE` when set, as the desktop app reads them, and
/// otherwise the name itself, for the system to find on the path.
fn tool(name: &str) -> PathBuf {
    std::env::var_os(format!("STUDIO_{}", name.to_uppercase()))
        .map_or_else(|| PathBuf::from(name), PathBuf::from)
}

fn missing(name: &str, error: std::io::Error) -> ToolError {
    ToolError::host(format!("{name} could not be run: {error}"), 0).with_remedy(format!(
        "install FFmpeg, or set STUDIO_{} to where it is",
        name.to_uppercase()
    ))
}

fn busy() -> ToolError {
    ToolError::busy("another export is running", 0)
}

impl FileHost {
    /// Say which request is about to be handled, or that none is.
    pub fn working_on(&self, id: Option<&serde_json::Value>, progress: Option<&serde_json::Value>) {
        *self.current.borrow_mut() = id.cloned();
        *self.progress.borrow_mut() = progress.cloned();
    }

    /// Tell a caller that asked to hear how its request is getting on that it is still
    /// going. Seconds so far is the measure: an analysis does not say how far along it
    /// is, and a count that keeps rising is what tells a waiting client it is alive.
    fn report(&self, seconds: u64) {
        let Some(token) = self.progress.borrow().clone() else {
            return;
        };
        let message = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/progress",
            "params": {
                "progressToken": token,
                "progress": seconds,
                "message": format!("FFmpeg has been working for {seconds} s"),
            },
        });
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    }

    fn cancelled(&self) -> bool {
        self.current
            .borrow()
            .as_ref()
            .is_some_and(|id| self.inflight.cancelled(id))
    }

    /// Run a short child, stopping it if the request that wanted it is cancelled.
    fn run(&self, command: &mut Command, prepared: bool) -> Result<(bool, String), ToolError> {
        let limit = studio_agent::host::SHORT_JOB_LIMIT;
        // Asked many times a second while the child runs: a progress notice goes out
        // once a second, the first after a second, so a quick call sends none.
        let started = std::time::Instant::now();
        let reported = std::cell::Cell::new(0u64);
        let still_wanted = || {
            let seconds = started.elapsed().as_secs();
            if seconds > reported.get() {
                reported.set(seconds);
                self.report(seconds);
            }
            !self.cancelled()
        };
        // A prepared plan may carry a frame-server request on stdin; anything else
        // reads nothing.
        if !prepared {
            command.stdin(Stdio::null());
        }
        let result = studio_agent::host::run_current(command, limit, still_wanted);
        result.map_err(|e| match e.kind() {
            _ if self.cancelled() => ToolError::host("cancelled by the client", 0),
            std::io::ErrorKind::TimedOut => {
                ToolError::host(format!("ffmpeg did not finish: {e}"), 0)
            }
            _ => missing("ffmpeg", e),
        })
    }

    /// Note which of the document's media is not on disk, before a call that may ask.
    pub fn look_at(&self, project: &Project) {
        *self.offline.borrow_mut() = project
            .media
            .iter()
            .filter(|m| !Path::new(&m.path).is_file())
            .map(|m| m.id)
            .collect();
    }

    fn probe_one(&self, path: &str) -> Result<MediaAsset, String> {
        let file = Path::new(path);
        if !file.is_absolute() {
            return Err("the path has to be absolute".into());
        }
        if !file.is_file() {
            return Err("not a file".into());
        }
        let output = Command::new(tool("ffprobe"))
            .args(probe::FFPROBE_ARGS)
            .arg(format!("file:{path}"))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("ffprobe could not be run: {e}"))?;
        if !output.status.success() {
            return Err("not a media file FFmpeg can read".into());
        }
        let fingerprint = probe::fingerprint(file).map_err(|e| e.to_string())?;
        probe::parse(&String::from_utf8_lossy(&output.stdout), file, fingerprint)
            .map_err(|e| e.to_string())
    }
}

impl Host for FileHost {
    fn probe(&self, paths: &[String]) -> Result<(Vec<MediaAsset>, Vec<ImportFailure>), ToolError> {
        let mut assets = Vec::new();
        let mut failed = Vec::new();
        for path in paths {
            match self.probe_one(path) {
                Ok(asset) => assets.push(asset),
                Err(reason) => failed.push(ImportFailure {
                    path: path.clone(),
                    reason,
                }),
            }
        }
        Ok((assets, failed))
    }

    fn offline(&self) -> Vec<MediaId> {
        self.offline.borrow().clone()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn writable(&self, path: &Path) -> Result<(), String> {
        if studio_agent::host::inside(path, &self.roots) {
            return Ok(());
        }
        let allowed: Vec<String> = self.roots.iter().map(|r| r.display().to_string()).collect();
        Err(format!(
            "this server writes only inside {}; start it with --export-dir to allow another folder",
            allowed.join(", ")
        ))
    }

    fn write_text(&self, path: &Path, contents: &str) -> Result<(), ToolError> {
        std::fs::write(path, contents).map_err(|e| {
            ToolError::host(format!("could not write {}: {e}", path.display()), 0)
                .with_remedy("check the folder exists and can be written to")
        })
    }

    fn render_still(&self, plan: &RenderPlan) -> Result<(), ToolError> {
        let ffmpeg = tool("ffmpeg");
        let mut command = plan
            .command(&ffmpeg)
            .map_err(|e| ToolError::host(e.to_string(), 0))?;
        // Prepared: the plan may already have a frame-server request on stdin.
        let (ok, text) = self.run(&mut command, true)?;
        if !ok {
            return Err(ToolError::host(format!("still render failed: {text}"), 0));
        }
        Ok(())
    }

    fn ffmpeg(&self, args: &[String]) -> Result<String, ToolError> {
        // Bounded and stoppable, because the work thread answers one message at a time:
        // an FFmpeg that never finished, or that nobody wants, would hold up the rest.
        let (ok, text) = self.run(Command::new(tool("ffmpeg")).args(args), false)?;
        if !ok {
            let tail: Vec<&str> = text.lines().rev().take(6).collect();
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            return Err(ToolError::host("ffmpeg could not do this", 0)
                .with_details(serde_json::json!({ "output": tail.join("\n") })));
        }
        Ok(text)
    }

    fn start_render(&self, plan: RenderPlan, output: &Path) -> Result<(), ToolError> {
        if self.job.running() {
            return Err(busy());
        }
        // Beside the destination, and moved over it only when whole, so a failed or
        // cancelled render never destroys a file that was already there.
        let partial = render::partial_path(output);
        let cleanup = plan.cleanup.clone();
        let plan = plan.retargeted(&partial);
        let mut child = plan
            .command(&tool("ffmpeg"))
            .map_err(|e| missing("color renderer", e))?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| missing("ffmpeg", e))?;
        let stdout = child.stdout.take().expect("stdout was piped");
        let stderr = child.stderr.take().expect("stderr was piped");
        // Drained on its own thread so a chatty FFmpeg never blocks on a full pipe,
        // and kept, because it is where FFmpeg says why it failed.
        let said = thread::spawn(move || {
            BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
                .filter(|line| !line.trim().is_empty())
                .last()
        });
        self.job.0.cancel_requested.store(false, Ordering::SeqCst);
        *self.job.0.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        let running = |fraction: f64| JobStatus::Running {
            kind: "render".into(),
            fraction,
        };
        self.job.set(running(0.0));

        let (job, output) = (self.job.clone(), output.to_path_buf());
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(us) = render::parse_progress(&line) {
                    let fraction = us as f64 / plan.duration_us.max(1) as f64;
                    job.set(running(fraction.clamp(0.0, 1.0)));
                }
            }
            // Gone from the slot means it was cancelled, and the cancel has already
            // waited for it.
            let finished = job
                .0
                .child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .map(|mut child| child.wait());
            let why = said.join().ok().flatten();
            // Decided by how it ended, not by whether a stop was asked for: one that
            // arrives as the render finishes kills nothing and the render is whole.
            let asked = job.0.cancel_requested.load(Ordering::SeqCst);
            let (mut ok, cancelled, mut message) = match finished {
                Some(Ok(status)) if status.success() => (true, false, None),
                Some(Ok(_)) if asked => (false, true, Some("cancelled".to_string())),
                Some(Ok(_)) => (
                    false,
                    false,
                    Some(why.unwrap_or_else(|| "ffmpeg failed".to_string())),
                ),
                Some(Err(error)) => (false, false, Some(error.to_string())),
                None => (false, true, Some("cancelled".to_string())),
            };
            if ok {
                if let Err(error) = std::fs::rename(&partial, &output) {
                    ok = false;
                    message = Some(format!(
                        "the render finished but could not be moved into place: {error}"
                    ));
                }
            }
            if !ok {
                let _ = std::fs::remove_file(&partial);
            }
            // What was made only so this could run, gone however it ended.
            for file in &cleanup {
                let _ = std::fs::remove_file(file);
            }
            job.set(JobStatus::Finished {
                kind: "render".into(),
                ok,
                cancelled,
                output: output.display().to_string(),
                message,
            });
        });
        Ok(())
    }

    fn start_package(&self, original: &Project, plan: PackagePlan) -> Result<(), ToolError> {
        if self.job.running() {
            return Err(busy());
        }
        let total = plan.total_bytes().max(1);
        let running = |fraction: f64| JobStatus::Running {
            kind: "package".into(),
            fraction,
        };
        self.job.set(running(0.0));
        let (job, original) = (self.job.clone(), original.clone());
        thread::spawn(move || {
            let result = package::write(&original, &plan, |bytes| {
                job.set(running(bytes as f64 / total as f64));
            });
            job.set(JobStatus::Finished {
                kind: "package".into(),
                ok: result.is_ok(),
                cancelled: false,
                output: plan.root.display().to_string(),
                message: result.err().map(|e| e.to_string()),
            });
        });
        Ok(())
    }

    fn job(&self) -> JobStatus {
        self.job.get()
    }

    fn cancel_job(&self) -> bool {
        // Killed where it is rather than taken, so the thread waiting on it stays the
        // one that reaps it and says how it ended.
        let mut child = self.job.0.child.lock().unwrap_or_else(|e| e.into_inner());
        match child.as_mut() {
            Some(child) => {
                self.job.0.cancel_requested.store(true, Ordering::SeqCst);
                studio_core::export::managed::stop(child);
                true
            }
            None => false,
        }
    }
}
