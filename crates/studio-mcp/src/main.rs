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

use host::{FileHost, Inflight};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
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
    /// Whether an answer is also sent as text beside its structure.
    envelope: mcp::Envelope,
}

const USAGE: &str = "usage: studio-mcp --project <file.studio> [--new <name>] \
                     [--export-dir <folder>]... \
                     [--enable <tool-or-area>]... [--disable <tool-or-area>]... \
                     [--structured-only]";

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut project = None;
    let mut new = None;
    let mut export_dirs = Vec::new();
    let mut envelope = mcp::Envelope::default();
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
            // For a client that reads `structuredContent`: the same answer is not
            // also sent as escaped text beside it, which is most of the size of a
            // large one.
            "--structured-only" => envelope = mcp::Envelope::StructuredOnly,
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
        envelope,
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

/// What the reading thread does with one parsed message.
#[derive(Debug, PartialEq)]
enum Route {
    /// `notifications/cancelled` for this request id.
    Cancel(Value),
    /// A `ping` with this id, answered at once.
    Ping(Value),
    /// Everything else, for the main thread, in the order it arrived.
    Forward(Value),
}

/// Decide who handles a message. Only the two things that must be heard while a tool
/// is running are taken out of line: everything else keeps its order.
fn route(message: Value) -> Route {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").filter(|id| !id.is_null()).cloned();
    match (method, id) {
        (Some("notifications/cancelled"), None) => {
            match message.pointer("/params/requestId").cloned() {
                Some(request) => Route::Cancel(request),
                None => Route::Forward(message),
            }
        }
        (Some("ping"), Some(id)) if message.get("jsonrpc") == Some(&json!("2.0")) => {
            Route::Ping(id)
        }
        _ => Route::Forward(message),
    }
}

/// What the reading thread hands the main one.
enum Item {
    Message(Value),
    /// A line that was not JSON; answered in its place in the order.
    Unparseable,
}

/// One line at a time to standard output, so the two threads never interleave one.
fn emit(out: &Mutex<std::io::Stdout>, message: &Value) -> std::io::Result<()> {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(out, "{message}")?;
    out.flush()
}

/// Read standard input until it closes, answering `ping` and taking note of
/// cancellations as they arrive and passing the rest on.
fn read_input(
    sender: mpsc::Sender<Item>,
    inflight: Arc<Inflight>,
    out: Arc<Mutex<std::io::Stdout>>,
) {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        // Read as bytes, not as text: a line that is not valid UTF-8 is a message that
        // cannot be parsed, which gets an answer, and not a reason to stop serving.
        match input.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        let item = match serde_json::from_str::<Value>(&line) {
            Ok(message) => match route(message) {
                Route::Cancel(request) => {
                    inflight.cancel(&request);
                    continue;
                }
                Route::Ping(id) => {
                    let pong = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                    if emit(&out, &pong).is_err() {
                        break;
                    }
                    continue;
                }
                Route::Forward(message) => {
                    // Known before it is queued, so a cancel that arrives while it
                    // waits its turn is not lost.
                    // `initialize` may not be cancelled: a client that tried would get no
                    // answer to the one request everything else waits on.
                    let method = message.get("method").and_then(Value::as_str);
                    if let Some(id) = message.get("id").filter(|id| !id.is_null()) {
                        if method.is_some_and(|m| m != "initialize") {
                            inflight.begin(id);
                        }
                    }
                    Item::Message(message)
                }
            },
            Err(_) => Item::Unparseable,
        };
        if sender.send(item).is_err() {
            break;
        }
    }
}

/// Answer messages until standard input closes.
fn serve(mut editor: Editor, options: &Options) -> std::io::Result<()> {
    let (path, policy) = (options.project.as_path(), &options.policy);
    // Beside the project is always allowed: it is where the person put their work.
    let mut roots = options.export_dirs.clone();
    roots.extend(path.parent().map(Path::to_path_buf));
    let inflight = Arc::new(Inflight::default());
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let host = FileHost::new(roots, Arc::clone(&inflight), Arc::clone(&out));
    let (sender, receiver) = mpsc::channel();
    {
        let (inflight, out) = (Arc::clone(&inflight), Arc::clone(&out));
        thread::spawn(move || read_input(sender, inflight, out));
    }
    // Ends when the reader does, once everything it passed on has been answered.
    for item in receiver {
        let reply = match item {
            Item::Message(message) => {
                let id = message.get("id").filter(|id| !id.is_null()).cloned();
                // Cancelled while it waited: never started.
                if id.as_ref().is_some_and(|id| inflight.cancelled(id)) {
                    inflight.finish(id.as_ref());
                    continue;
                }
                let before = Session::revision(&editor);
                host.look_at(editor.project());
                // A caller that wants to hear how a long call is going says so with a
                // token, and every notice about it carries that token back.
                let progress = message.pointer("/params/_meta/progressToken");
                host.working_on(id.as_ref(), progress);
                let mut reply =
                    mcp::handle_with(&mut editor, &host, policy, options.envelope, &message);
                host.working_on(None, None);
                // Saved after every call that changed something, so the file is never
                // more than one call behind and a client that goes away loses nothing.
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
                // A cancelled request is not answered, as the specification asks.
                if inflight.finish(id.as_ref()) {
                    continue;
                }
                reply
            }
            Item::Unparseable => Some(mcp::parse_failure()),
        };
        if let Some(reply) = reply {
            emit(&out, &reply)?;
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
    // Held for as long as the server runs: the app opening the same file is refused
    // while this has it, and the other way round.
    let _lock = match persist::ProjectLock::acquire(&options.project, "studio-mcp") {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("studio-mcp: {error}");
            return ExitCode::FAILURE;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_ping_are_taken_out_of_line_and_the_rest_keeps_its_place() {
        let cancel =
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}});
        assert_eq!(route(cancel), Route::Cancel(json!(7)));
        let ping = json!({"jsonrpc":"2.0","id":"p","method":"ping"});
        assert_eq!(route(ping), Route::Ping(json!("p")));

        // A cancel with nothing to name, and a ping with no id (a notification), are
        // for the protocol layer, which knows to say nothing.
        let nameless = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{}});
        assert!(matches!(route(nameless), Route::Forward(_)));
        let silent = json!({"jsonrpc":"2.0","method":"ping"});
        assert!(matches!(route(silent), Route::Forward(_)));
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}});
        assert!(matches!(route(call), Route::Forward(_)));
        let bad = json!({"id":1,"method":"ping"});
        assert!(matches!(route(bad), Route::Forward(_)));
    }
}
