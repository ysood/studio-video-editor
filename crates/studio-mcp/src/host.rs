//! What a process with no window can do beyond the document: read files, run FFmpeg
//! and ffprobe, and write what it is handed.
//!
//! The same work the desktop shell does behind its own `Host`, without an app to
//! report progress to. A render runs on a thread and its status is kept for whoever
//! asks, since there is nobody to send an event to.

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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
}

impl Default for JobState {
    fn default() -> Self {
        Self(Arc::new(Job {
            status: Mutex::new(JobStatus::Idle),
            child: Mutex::new(None),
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

#[derive(Default)]
pub struct FileHost {
    job: JobState,
    /// Media whose file was missing the last time the document was looked at.
    offline: RefCell<Vec<MediaId>>,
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

    fn write_text(&self, path: &Path, contents: &str) -> Result<(), ToolError> {
        std::fs::write(path, contents).map_err(|e| {
            ToolError::host(format!("could not write {}: {e}", path.display()), 0)
                .with_remedy("check the folder exists and can be written to")
        })
    }

    fn ffmpeg(&self, args: &[String]) -> Result<String, ToolError> {
        let output = Command::new(tool("ffmpeg"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| missing("ffmpeg", e))?;
        let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stdout));
        if !output.status.success() {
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
        let plan = plan.retargeted(&partial);
        let mut child = Command::new(tool("ffmpeg"))
            .args(&plan.args)
            .stdin(Stdio::null())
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
            let (mut ok, cancelled, mut message) = match finished {
                Some(Ok(status)) if status.success() => (true, false, None),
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
        let taken = self
            .job
            .0
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match taken {
            Some(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
                true
            }
            None => false,
        }
    }
}
