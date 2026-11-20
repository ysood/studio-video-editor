//! Studio's tool catalogue as a Model Context Protocol server, over stdio.
//!
//! A project file in, a conversation on stdin and stdout, and the file saved whenever a
//! call changes it. No window: this is the catalogue driven by a process that has none,
//! which is the case `studio-agent` was written so as to cost nothing.
//!
//! ```text
//! studio-mcp --project /path/to/cut.studio [--new "Name"] [--export-dir DIR]...
//!            [--enable NAME]... [--disable NAME]...
//! ```
//!
//! Everything about the protocol is in `studio_agent::mcp`. This file is the three
//! things only a process can do: read lines, reach the disk and FFmpeg, and save.
//!
//! Standard output carries the protocol and nothing else, one JSON message to a line.
//! Anything said for a person goes to standard error.

mod host;

use host::FileHost;
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use studio_agent::{mcp, Policy, Session, Surface};
use studio_core::history::Editor;
use studio_core::model::{Project, SequenceFormat};
use studio_core::persist;

/// What was asked for on the command line.
struct Options {
    project: PathBuf,
    /// Make the project if the file is not there, with this name.
    new: Option<String>,
    /// Folders exports may be written in, beside the project's own.
    export_dirs: Vec<PathBuf>,
    policy: Policy,
}

const USAGE: &str = "usage: studio-mcp --project <file.studio> [--new <name>] \
                     [--export-dir <folder>]... \
                     [--enable <tool-or-area>]... [--disable <tool-or-area>]...";

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut project = None;
    let mut new = None;
    let mut export_dirs = Vec::new();
    // A caller in another process: never offered undo, whatever is enabled.
    let mut policy = Policy::new(Surface::External);
    let mut args = args;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--project" => project = Some(PathBuf::from(value()?)),
            "--new" => new = Some(value()?),
            "--export-dir" => export_dirs.push(PathBuf::from(value()?)),
            "--enable" => policy.set(&value()?, true),
            "--disable" => policy.set(&value()?, false),
            other => return Err(format!("unknown option {other}")),
        }
    }
    let project = project.ok_or("no project given")?;
    if !project.is_absolute() {
        return Err("the project path has to be absolute".into());
    }
    Ok(Options {
        project,
        new,
        export_dirs,
        policy,
    })
}

fn open(options: &Options) -> Result<Editor, String> {
    if options.project.exists() {
        return persist::load(&options.project)
            .map(Editor::opened)
            .map_err(|e| e.to_string());
    }
    let name = options
        .new
        .as_deref()
        .ok_or("that project does not exist; pass --new <name> to make it")?;
    let project = Project::new(name, SequenceFormat::default());
    persist::save(&project, &options.project).map_err(|e| e.to_string())?;
    Ok(Editor::opened(project))
}

/// Answer messages until standard input closes.
fn serve(mut editor: Editor, options: &Options) -> std::io::Result<()> {
    let (path, policy) = (options.project.as_path(), &options.policy);
    // Beside the project is always allowed: it is where the person put their work.
    let mut roots = options.export_dirs.clone();
    roots.extend(path.parent().map(Path::to_path_buf));
    let host = FileHost::new(roots);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut input = stdin.lock();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        // Read as bytes, not as text: a line that is not valid UTF-8 is a message that
        // cannot be parsed, which gets an answer, and not a reason to stop serving.
        if input.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => {
                let before = Session::revision(&editor);
                host.look_at(editor.project());
                let reply = mcp::handle(&mut editor, &host, policy, &message);
                // Saved after every call that changed something, so the file is never
                // more than one call behind and a client that goes away loses nothing.
                let mut reply = reply;
                if Session::revision(&editor) != before {
                    match persist::save(editor.project(), path) {
                        Ok(()) => editor.mark_saved(),
                        Err(error) => {
                            eprintln!("studio-mcp: could not save: {error}");
                            // The edit happened in memory and is not on disk. Said as
                            // a failure of the call, so a caller does not go on as if
                            // its work were kept.
                            if let Some(result) = reply.as_mut().and_then(|r| r.get_mut("result")) {
                                mcp::unsaved(result, &error.to_string());
                            }
                        }
                    }
                }
                reply
            }
            Err(_) => Some(mcp::parse_failure()),
        };
        if let Some(reply) = reply {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let options = match options(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("studio-mcp: {why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let editor = match open(&options) {
        Ok(editor) => editor,
        Err(why) => {
            eprintln!("studio-mcp: {why}");
            return ExitCode::FAILURE;
        }
    };
    match serve(editor, &options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("studio-mcp: {error}");
            ExitCode::FAILURE
        }
    }
}
