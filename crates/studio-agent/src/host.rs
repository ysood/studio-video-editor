//! The few things that cannot be done by reading the document.
//!
//! Almost every tool is a pure function of the project: it reads, resolves what the
//! caller named into ids, and returns a command. A handful are not, because they have
//! to read a file, run ffprobe or start a render, and that work belongs to whoever is
//! hosting rather than to a catalogue of document capability.
//!
//! The split is always the same. Deciding what to do stays here and stays pure: which
//! FFmpeg arguments a render needs, which files a package copies, what an interchange
//! file says. Doing it, which means touching a disk or spawning a process, is the
//! host's. So a host is handed a finished plan and never has to understand the
//! document, and everything worth testing can be tested without one.
//!
//! Every method refuses by default. A host implements what it can do and says nothing
//! about the rest, so a process with no ffmpeg is not obliged to pretend, and the
//! caller gets a refusal naming the tool rather than a failure further in.

use crate::error::{ToolError, ToolErrorCode};
use serde::Serialize;
use std::path::Path;
use studio_core::export::package::PackagePlan;
use studio_core::export::render::RenderPlan;
use studio_core::model::{MediaAsset, Project};

/// Why one file could not be brought in, so a caller is told which of several failed
/// rather than only that something did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFailure {
    pub path: String,
    pub reason: String,
}

/// What the one long-running job is doing.
///
/// There is one at a time by design: a render saturates the machine, and two of them
/// finish later than one after the other would.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum JobStatus {
    /// Nothing has run since the app started.
    Idle,
    Running {
        kind: String,
        /// How far along, from 0 to 1.
        fraction: f64,
    },
    /// The last job, kept until the next one starts so a caller that looks afterwards
    /// can still find out how it went.
    Finished {
        kind: String,
        ok: bool,
        cancelled: bool,
        output: String,
        message: Option<String>,
    },
}

/// What a host can do beyond the document.
pub trait Host {
    /// Inspect files and describe them, without adding anything to the document.
    ///
    /// Probing and adding are separate on purpose: adding is an ordinary command that
    /// goes through the same validation and undo as every other, so the only part a
    /// host owns is finding out what is actually on disk.
    fn probe(&self, _paths: &[String]) -> Result<(Vec<MediaAsset>, Vec<ImportFailure>), ToolError> {
        Err(unsupported("media.import"))
    }

    /// Which media is not where the document says it is. A host that cannot look says
    /// nothing is missing rather than guessing.
    fn offline(&self) -> Vec<studio_core::ids::MediaId> {
        Vec::new()
    }

    /// Whether something is already at this path. A host that cannot look says yes,
    /// which is the answer that stops a file being overwritten.
    fn exists(&self, _path: &Path) -> bool {
        true
    }

    /// Start a render and come straight back. Progress is asked for with [`Host::job`].
    fn start_render(&self, _plan: RenderPlan, _output: &Path) -> Result<(), ToolError> {
        Err(unsupported("export.render"))
    }

    /// Write one text file whole, such as an interchange document.
    fn write_text(&self, _path: &Path, _contents: &str) -> Result<(), ToolError> {
        Err(unsupported("export.interchange"))
    }

    /// Start copying a conform package and come straight back.
    ///
    /// `original` is the document the plan was made from: the package's manifest
    /// records where each file came from, and only the unpackaged document knows.
    fn start_package(&self, _original: &Project, _plan: PackagePlan) -> Result<(), ToolError> {
        Err(unsupported("export.package"))
    }

    fn job(&self) -> JobStatus {
        JobStatus::Idle
    }

    /// Stop the running job. False when there was none to stop.
    fn cancel_job(&self) -> bool {
        false
    }

    /// Run FFmpeg to completion with these arguments and hand back what it printed.
    ///
    /// For the short jobs: an analysis pass over one file, or writing one still. The
    /// arguments are a vector the catalogue built and the output is text the catalogue
    /// parses, so a host needs to know nothing about what is being done.
    fn ffmpeg(&self, _args: &[String]) -> Result<String, ToolError> {
        Err(unsupported(
            "running FFmpeg, which analysis and stills need,",
        ))
    }
}

/// A host that can do none of it, for a caller that only reads and edits.
pub struct NoHost;

impl Host for NoHost {}

pub fn unsupported(tool: &str) -> ToolError {
    ToolError::new(
        ToolErrorCode::NotAvailable,
        format!("{tool} is not available here"),
        0,
    )
    .with_remedy("this caller cannot reach outside the document")
}
