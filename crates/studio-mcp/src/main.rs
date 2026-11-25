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
//! One rule says where a call is actually done, and it is about the file rather than
//! about modes: whoever holds the project serves it. Usually that is this process. When
//! the app has the same project open it holds the claim, and the claim says where the
//! app answers, so the call goes there and happens in the window, live, on the undo
//! stack the person is using. Close the window and the next call is served here again.
//!
//! Which is why the claim is taken for the length of a call and not for the length of
//! the process. Holding it throughout would mean a project could not be opened in the
//! app without stopping the client first, and letting it go between calls is what makes
//! opening the window the only thing a person has to do.
//!
//! Everything about the protocol is in `studio_agent::mcp`. This file is the four
//! things only a process can do: read lines, reach the disk and FFmpeg, save, and find
//! out who has the project.
//!
//! Standard output carries the protocol and nothing else, one JSON message to a line.
//! Anything said for a person goes to standard error.

mod bake;
mod host;
mod link;

use host::FileHost;
use link::Link;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::SystemTime;
use studio_agent::serve::{emit, read_messages, Inflight, Item};
use studio_agent::{mcp, Policy, Surface};
use studio_core::history::Editor;
use studio_core::model::{Project, SequenceFormat};
use studio_core::persist::{self, PersistError};

/// What was asked for on the command line.
struct Options {
    /// The project file to hold. Empty when `attach` is set.
    project: PathBuf,
    /// No file was named: serve whatever the running app has open.
    attach: bool,
    /// Make the project if the file is not there, with this name.
    new: Option<String>,
    /// Folders exports may be written in, beside the project's own.
    export_dirs: Vec<PathBuf>,
    policy: Policy,
    /// Whether an answer is also sent as text beside its structure.
    envelope: mcp::Envelope,
}

const USAGE: &str = "usage: studio-mcp [--project <file.studio> [--new <name>]] \
                     [--export-dir <folder>]... \
                     [--enable <tool-or-area>]... [--disable <tool-or-area>]... \
                     [--structured-only]";

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut project = None;
    let mut new = None;
    let mut export_dirs = Vec::new();
    let mut envelope = mcp::Envelope::default();
    // A caller holding a project file of its own: every tool it can be offered is on,
    // because there is no settings page in front of it, and never undo, whatever is
    // enabled. `--disable` takes one, or a whole area, back off again.
    let mut policy = Policy::everything(Surface::External);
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
    // With no project named this is a way through to the app: whatever it has open is
    // what a client works on, and it follows the person from one project to the next.
    let attach = project.is_none();
    if attach && new.is_some() {
        return Err("--new makes a project file, so it needs --project to say where".into());
    }
    let project = project.unwrap_or_default();
    if !attach && !project.is_absolute() {
        return Err("the project path has to be absolute".into());
    }
    Ok(Options {
        project,
        attach,
        new,
        export_dirs,
        policy,
        envelope,
    })
}

/// Who has the project at this moment.
enum Holder {
    /// Nobody else. The claim is ours for as long as this lock lives, which is the
    /// length of one call.
    Ours(persist::ProjectLock),
    /// A window has it, and answers the catalogue on this socket.
    Window(PathBuf),
    /// Another program has it and does not serve the catalogue.
    Other { holder: String, pid: u32 },
}

/// Ask for the project, and find out from the refusal who has it if we cannot have it.
fn claim(path: &Path) -> Result<Holder, String> {
    match persist::ProjectLock::acquire(path, "studio-mcp") {
        Ok(lock) => Ok(Holder::Ours(lock)),
        Err(PersistError::Locked {
            socket: Some(socket),
            ..
        }) => Ok(Holder::Window(PathBuf::from(socket))),
        Err(PersistError::Locked { holder, pid, .. }) => Ok(Holder::Other { holder, pid }),
        Err(error) => Err(error.to_string()),
    }
}

/// What the project file looked like when we last read or wrote it.
///
/// Enough to notice somebody else having written it while we did not hold the claim,
/// which is the one thing letting the claim go between calls costs us.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let data = std::fs::metadata(path).ok()?;
    Some((data.modified().ok()?, data.len()))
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

/// Everything one conversation needs: our own copy of the document, the way to the
/// window when it has the project instead, and what both of them reach through.
struct Server<'a> {
    options: &'a Options,
    host: FileHost,
    editor: Editor,
    stamp: Option<Stamp>,
    window: Option<Link>,
}

impl Server<'_> {
    /// Answer one message.
    fn answer(&mut self, message: &Value, id: Option<&Value>) -> Option<Value> {
        // The handshake says what this server is and how to use it, which is the same
        // either way and is asked before anybody has opened anything.
        if message.get("method").and_then(Value::as_str) == Some("initialize") {
            return self.locally(message, id);
        }
        let path = self.options.project.as_path();
        match claim(path) {
            Ok(Holder::Ours(lock)) => {
                let reply = self.on_our_own(message, id);
                // Let go before answering, so the moment a client is told its call is
                // done is the moment the project can be opened in the app.
                drop(lock);
                reply
            }
            Ok(Holder::Window(socket)) => self.through_the_window(&socket, message, id),
            Ok(Holder::Other { holder, pid }) => Some(refusal(
                id,
                format!(
                    "{} is open in {holder} (process {pid}), which does not serve the \
                     catalogue; close it there first",
                    path.display()
                ),
            )),
            Err(why) => Some(refusal(id, why)),
        }
    }

    /// Serve the call ourselves, from our own copy of the document.
    fn on_our_own(&mut self, message: &Value, id: Option<&Value>) -> Option<Value> {
        let path = self.options.project.as_path();
        // The window may have had the project since our last call and written it. Our
        // copy is then behind, and the file is the truth.
        let found = stamp(path);
        if found != self.stamp && path.exists() {
            match persist::load(path) {
                Ok(project) => {
                    self.editor = Editor::opened(project);
                    self.stamp = found;
                }
                Err(error) => {
                    return Some(refusal(
                        id,
                        format!("{} changed and cannot be read: {error}", path.display()),
                    ))
                }
            }
        }
        let mut reply = self.locally(message, id);
        if let Some(error) = self.save_if_changed() {
            eprintln!("studio-mcp: could not save: {error}");
            // The edit happened in memory and is not on disk. Said as a failure of the
            // call, so a caller does not go on as if its work were kept.
            if let Some(result) = reply.as_mut().and_then(|r| r.get_mut("result")) {
                mcp::unsaved(result, &error);
            }
        }
        reply
    }

    /// Run the protocol against our own document.
    fn locally(&mut self, message: &Value, id: Option<&Value>) -> Option<Value> {
        self.host.look_at(self.editor.project());
        // A caller that wants to hear how a long call is going says so with a token,
        // and every notice about it carries that token back.
        let progress = message.pointer("/params/_meta/progressToken");
        self.host.working_on(id, progress);
        let reply = mcp::handle_with(
            &mut self.editor,
            &self.host,
            &self.options.policy,
            self.options.envelope,
            message,
        );
        self.host.working_on(None, None);
        reply
    }

    /// Saved after every call that changed something, so the file is never more than
    /// one call behind and a client that goes away loses nothing.
    fn save_if_changed(&mut self) -> Option<String> {
        if !self.editor.is_dirty() {
            return None;
        }
        let path = self.options.project.as_path();
        match persist::save(self.editor.project(), path) {
            Ok(()) => {
                self.editor.mark_saved();
                self.stamp = stamp(path);
                None
            }
            Err(error) => Some(error.to_string()),
        }
    }

    /// Hand the call to the window that has the project.
    fn through_the_window(
        &mut self,
        socket: &Path,
        message: &Value,
        id: Option<&Value>,
    ) -> Option<Value> {
        let project = self.options.project.clone();
        let structured_only = self.options.envelope == mcp::Envelope::StructuredOnly;
        if !self.window.as_ref().is_some_and(|link| link.serves(socket)) {
            self.window = Some(Link::to(socket, Some(&project), structured_only));
        }
        let link = self.window.as_mut()?;
        match link.ask(message) {
            Ok(answer) => answer,
            Err(why) => {
                self.window = None;
                // The window may have closed the project between the claim we read and
                // the connection we made, in which case the claim is free now and this
                // call is ours after all. One more go, and only one: if the project is
                // still not ours the client hears why.
                match claim(&project) {
                    Ok(Holder::Ours(lock)) => {
                        let reply = self.on_our_own(message, id);
                        drop(lock);
                        reply
                    }
                    _ => Some(refusal(id, why)),
                }
            }
        }
    }
}

/// Say no to one request, in the protocol's own shape.
///
/// For the things that go wrong before a tool is reached, which are about the project
/// rather than about the call: nobody can be told which clip moved when the question
/// is who has the file.
fn refusal(id: Option<&Value>, why: impl Into<String>) -> Value {
    let id = id.cloned().unwrap_or(Value::Null);
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32603, "message": why.into() },
    })
}

/// Answer messages until standard input closes.
fn serve(editor: Editor, options: &Options) -> std::io::Result<()> {
    let path = options.project.as_path();
    // Beside the project is always allowed: it is where the person put their work.
    let mut roots = options.export_dirs.clone();
    roots.extend(path.parent().map(Path::to_path_buf));
    let inflight = Arc::new(Inflight::default());
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let host = FileHost::new(roots, Arc::clone(&inflight), Arc::clone(&out));
    let mut server = Server {
        options,
        host,
        editor,
        stamp: stamp(path),
        window: None,
    };
    let (sender, receiver) = mpsc::channel();
    {
        let (inflight, out) = (Arc::clone(&inflight), Arc::clone(&out));
        // The lock is taken in the reading thread, where it is held for as long as
        // the conversation lasts: it is what reads lines, and it cannot be sent.
        thread::spawn(move || {
            let stdin = std::io::stdin();
            read_messages(stdin.lock(), &sender, &inflight, &out);
        });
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
                let reply = server.answer(&message, id.as_ref());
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

/// Where the app listens: beside its own settings, as `attach::socket_path` has it.
/// `STUDIO_SOCKET` names another, for a test or an app under another identifier.
fn app_socket() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("STUDIO_SOCKET") {
        return Some(PathBuf::from(named));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from)
    };
    Some(config.join("com.ysood.studio").join("studio.sock"))
}

/// Answer messages by passing them to the app, until standard input closes.
///
/// There is no document here. The handshake and the list of tools are answered from
/// the catalogue when the app cannot be reached, so a client can connect before the
/// app is open; a call then is refused with what to do about it.
fn serve_attached(options: &Options) -> std::io::Result<()> {
    let socket = app_socket();
    let structured_only = options.envelope == mcp::Envelope::StructuredOnly;
    let inflight = Arc::new(Inflight::default());
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let host = FileHost::new(
        options.export_dirs.clone(),
        Arc::clone(&inflight),
        Arc::clone(&out),
    );
    let mut nothing = Editor::opened(Project::new("Studio", SequenceFormat::default()));
    let mut window: Option<Link> = None;
    let (sender, receiver) = mpsc::channel();
    {
        let (inflight, out) = (Arc::clone(&inflight), Arc::clone(&out));
        thread::spawn(move || {
            let stdin = std::io::stdin();
            read_messages(stdin.lock(), &sender, &inflight, &out);
        });
    }
    for item in receiver {
        let reply = match item {
            Item::Message(message) => {
                let id = message.get("id").filter(|id| !id.is_null()).cloned();
                if id.as_ref().is_some_and(|id| inflight.cancelled(id)) {
                    inflight.finish(id.as_ref());
                    continue;
                }
                let method = message.get("method").and_then(Value::as_str);
                let asked = match (&socket, method) {
                    (_, Some("initialize")) | (None, _) => Err("no app to reach".to_string()),
                    (Some(socket), _) => window
                        .get_or_insert_with(|| Link::to(socket, None, structured_only))
                        .ask(&message),
                };
                let reply = match asked {
                    Ok(answer) => answer,
                    Err(why) => {
                        window = None;
                        if method == Some("tools/call") {
                            Some(refusal(
                                id.as_ref(),
                                format!(
                                    "Studio is not serving a project ({why}). Open a project in \
                                     Studio, or start this server with --project <file>"
                                ),
                            ))
                        } else {
                            mcp::handle_with(
                                &mut nothing,
                                &host,
                                &options.policy,
                                options.envelope,
                                &message,
                            )
                        }
                    }
                };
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
    if options.attach {
        return match serve_attached(&options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("studio-mcp: {error}");
                ExitCode::FAILURE
            }
        };
    }
    // Taken for a call at a time rather than for the life of the server, so that
    // opening the project in the app is all a person has to do to have their client
    // follow them into the window. Taken once here all the same, before anything is
    // read, so that a project another program is holding is refused at the start
    // instead of on the first call.
    match claim(&options.project) {
        Ok(Holder::Other { holder, pid }) => {
            eprintln!(
                "studio-mcp: {} is open in {holder} (process {pid}), which does not \
                 serve the catalogue; close it there first",
                options.project.display()
            );
            return ExitCode::FAILURE;
        }
        Err(why) => {
            eprintln!("studio-mcp: {why}");
            return ExitCode::FAILURE;
        }
        // Held only until the end of this statement either way: a window serving it is
        // reached when the first call arrives, and our own claim is taken per call.
        Ok(Holder::Ours(_) | Holder::Window(_)) => {}
    }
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
