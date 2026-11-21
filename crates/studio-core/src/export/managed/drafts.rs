//! The worker kept running for tables that are wanted at once and not kept: a grade
//! that is still being dragged.

use super::tables::{bake_for, Bake};
use super::worker;
use crate::export::render::RenderError;
use std::io;
use std::process::Stdio;

/// A worker kept running for tables that are wanted at once and not kept: a grade
/// being dragged. Started on the first request and again if it has gone away.
struct Drafts {
    child: std::process::Child,
    send: std::process::ChildStdin,
    answers: std::process::ChildStdout,
}

static DRAFTS: std::sync::Mutex<Option<Drafts>> = std::sync::Mutex::new(None);

impl Drafts {
    fn start() -> io::Result<Self> {
        let mut child = worker()
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let send = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let answers = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        Ok(Self {
            child,
            send,
            answers,
        })
    }

    fn ask(&mut self, bake: &Bake) -> io::Result<Vec<f32>> {
        use std::io::{Read, Write};
        let mut line = serde_json::to_vec(bake)?;
        line.push(b'\n');
        self.send.write_all(&line)?;
        self.send.flush()?;
        // A worker that does not answer in time is stopped, which ends the read below
        // with an error instead of holding every later draft behind this one.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        watchdog(self.child.id(), std::sync::Arc::clone(&done));
        let answered = (|| {
            let mut head = [0u8; 5];
            self.answers.read_exact(&mut head)?;
            let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
            // No answer is larger than a table, or than a sentence about why there is
            // none; a length past that is a stream that has gone wrong, not a request
            // for that much memory.
            let size = bake.size as usize;
            if length > (size * size * size * 3 * 4).max(1 << 16) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the draft worker's answer was not one",
                ));
            }
            let mut payload = vec![0u8; length];
            self.answers.read_exact(&mut payload)?;
            Ok((head, payload))
        })();
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let (head, payload) = answered?;
        if head[0] != b'+' {
            return Err(io::Error::other(
                String::from_utf8_lossy(&payload).into_owned(),
            ));
        }
        let size = bake.size as usize;
        if payload.len() != size * size * size * 3 * 4 {
            return Err(io::Error::other(
                "the worker answered with a table of the wrong size",
            ));
        }
        Ok(payload
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}

/// How long a draft table may take before its worker is taken to be stuck. A table
/// takes tens of milliseconds; the first, with the colour library loading, well under a
/// second.
const DRAFT_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Stop the worker `pid` if `done` is not set within the limit.
fn watchdog(pid: u32, done: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    std::thread::spawn(move || {
        std::thread::sleep(DRAFT_LIMIT);
        if done.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        #[cfg(not(unix))]
        let _ = pid;
    });
}

/// Start the kept worker if it is not running, without waiting for it, so the first
/// drag of a grade does not wait for Python to start and its library to load. Never
/// waits for a draft that is being made: if the worker is busy, it is running.
pub fn warm_drafts() {
    if let Ok(mut slot) = DRAFTS.try_lock() {
        if slot.is_none() {
            *slot = Drafts::start().ok();
        }
    }
}

/// Kill the kept worker without telling anyone, as a crash would, so a test can see
/// the next draft start a fresh one.
#[cfg(feature = "testing")]
pub fn crash_draft_worker() {
    if let Ok(mut slot) = DRAFTS.lock() {
        if let Some(drafts) = slot.as_mut() {
            let _ = drafts.child.kill();
            let _ = drafts.child.wait();
        }
    }
}

/// One table for a draft, from the kept worker, which is started or started again as
/// needed. A worker that fails a request it should have answered is put down, so the
/// next request starts from a clean one.
fn draft_values(bake: &Bake) -> io::Result<Vec<f32>> {
    let mut slot = DRAFTS
        .lock()
        .map_err(|_| io::Error::other("draft worker poisoned"))?;
    for attempt in 0..2 {
        if slot.is_none() {
            *slot = Some(Drafts::start()?);
        }
        let drafts = slot.as_mut().expect("just started");
        match drafts.ask(bake) {
            Ok(values) => return Ok(values),
            // A refusal of the grade itself is an answer, not a broken worker.
            Err(error)
                if error.kind() == io::ErrorKind::Other && drafts.child.try_wait()?.is_none() =>
            {
                return Err(error)
            }
            Err(error) => {
                if let Some(mut gone) = slot.take() {
                    let _ = gone.child.kill();
                    let _ = gone.child.wait();
                }
                if attempt == 1 {
                    return Err(error);
                }
            }
        }
    }
    unreachable!("the loop returns on its second pass")
}

/// The colour table a clip would read with these nodes, as numbers and at once, for a
/// grade that is still being dragged: nothing is written to disk and nothing to the
/// document. `(size, values)`, the values red fastest, three to a point. None when the
/// nodes leave nothing to do.
pub fn draft_cube(
    project: &crate::Project,
    sequence: &crate::Sequence,
    clip_id: crate::ClipId,
    nodes: Vec<crate::color::ColorNode>,
) -> Result<Option<(u32, Vec<f32>)>, RenderError> {
    let Some(timeline) = sequence.timeline_color else {
        return Ok(None);
    };
    crate::color::validate_chain(&nodes).map_err(|why| RenderError::InvalidSettings(why.into()))?;
    let Some(mut clip) = sequence
        .clips()
        .map(|(_, clip)| clip)
        .find(|clip| clip.id == clip_id)
        .cloned()
    else {
        return Ok(None);
    };
    let Some(media) = project.media(clip.source.media_id()) else {
        return Ok(None);
    };
    clip.color_nodes = nodes;
    let Some((bake, _)) = bake_for(media, &clip, timeline, super::tables::Encoding::Video)? else {
        return Ok(None);
    };
    let values = draft_values(&bake).map_err(|e| RenderError::InvalidSettings(e.to_string()))?;
    Ok(Some((bake.size, values)))
}
