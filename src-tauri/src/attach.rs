//! Serving the tool catalogue on a socket, so a client in another process can drive
//! the project this window has open.
//!
//! One rule decides where a client's work goes, and it is about the file rather than
//! about modes: whoever holds a project serves it. The app takes a lock on the project
//! it opens, so a client that finds that lock held by Studio connects here instead of
//! opening the file itself, and what it asks for happens in the window, live, on the
//! same undo stack as the keystrokes. With the app closed, or on any other project,
//! the same client owns the file itself and nothing here is involved.
//!
//! A call that arrives here runs `agent::run`, the same path the assistant pane runs,
//! so it is checked the same way, shows up in the window the same way, and is offered
//! the tools the person switched on rather than a set chosen on a command line. What
//! this module adds is only the socket and two rules of its own: the project a client
//! asked for has to still be the open one, and a call that changed something is saved
//! before it is answered.
//!
//! Not a general way in. The socket is in the app's own config folder and readable by
//! nobody else, which is the same protection the project file itself has, and it
//! carries the protocol and nothing more.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use studio_agent::mcp::{self, Envelope, Runner};
use studio_agent::serve::{emit, read_messages, Inflight, Item};
use studio_agent::{Policy, Reply, ToolError, ToolErrorCode};
use tauri::{AppHandle, Manager};

use crate::agent::{self, Reach};
use crate::commands::{save_as, Source};
use crate::state::{Document, Jobs, ToolPolicy, Toolchain};

/// Where the socket lives: beside the app's own settings, which is a folder that
/// belongs to this user and already holds what the app remembers.
pub fn socket_path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("studio.sock"))
}

/// Start listening, if we can. A machine where this fails is one where clients open
/// project files themselves, which is what they did before this existed, so nothing
/// here is allowed to stop the app from starting.
pub fn start(app: &AppHandle) {
    let Some(path) = socket_path(app) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // A socket left behind by a crash is dead and in the way; one another instance is
    // listening on answers, and is not ours to take.
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            eprintln!(
                "studio: another instance is already serving {}",
                path.display()
            );
            return;
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("studio: could not serve on {}: {error}", path.display());
            return;
        }
    };
    // Only this user, like the project file. Set after binding, so there is no moment
    // when it is open to everyone.
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    let app = app.clone();
    thread::spawn(move || {
        // Blocked here for the life of the app, costing nothing until somebody calls.
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let app = app.clone();
            thread::spawn(move || {
                if let Err(error) = converse(&app, stream) {
                    eprintln!("studio: a client went away: {error}");
                }
            });
        }
    });
}

/// What a client says first: which project it believes it is talking about, and
/// whether it reads structure or needs the text copy as well.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    project: String,
    #[serde(default)]
    structured_only: bool,
}

/// The project this window has open, if it has one.
fn open_project(document: &Document) -> Option<PathBuf> {
    document.session().as_ref()?.path.clone()
}

/// Whether this window is the right place for work on `wanted`, and what to say when
/// it is not.
///
/// Asked twice: once when a client greets us, because it got here from a claim it read
/// a moment ago and the person may have closed the project since, and again before
/// every call, because they may close it while a client is connected. Both answers
/// name what is open instead, so a client can tell "not any more" from "never was".
fn serving(wanted: &Path, open: Option<&Path>) -> Result<(), String> {
    match open {
        Some(open) if open == wanted => Ok(()),
        Some(open) => Err(format!("this window has {} open", open.display())),
        None => Err("this window has no project open".into()),
    }
}

/// Hear a client out, then answer its messages until it goes away.
///
/// The handshake is the transport's business rather than the protocol's: a client
/// reaches this socket because it found the project locked, and saying which project
/// it means is how a client that raced the person switching documents is told so
/// instead of quietly editing the wrong one.
fn converse(app: &AppHandle, stream: UnixStream) -> std::io::Result<()> {
    let out = Arc::new(Mutex::new(stream.try_clone()?));
    // The same reader throughout: it may have read past the first line already, and a
    // second one over the same socket would lose whatever it had buffered.
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    if reader.read_line(&mut first)? == 0 {
        return Ok(());
    }
    let hello: Hello = match serde_json::from_str(&first) {
        Ok(hello) => hello,
        Err(error) => {
            return emit(
                &out,
                &json!({ "error": format!("that is not a greeting: {error}") }),
            )
        }
    };
    let wanted = PathBuf::from(&hello.project);
    let document = app.state::<Document>();
    if let Err(why) = serving(&wanted, open_project(&document).as_deref()) {
        return emit(&out, &json!({ "error": why }));
    }
    emit(&out, &json!({ "serving": hello.project }))?;

    let envelope = if hello.structured_only {
        Envelope::StructuredOnly
    } else {
        Envelope::Both
    };
    let inflight = Arc::new(Inflight::default());
    let (sender, receiver) = mpsc::channel();
    {
        let (inflight, out) = (Arc::clone(&inflight), Arc::clone(&out));
        thread::spawn(move || read_messages(reader, &sender, &inflight, &out));
    }

    let jobs = app.state::<Jobs>();
    let toolchain = app.state::<Toolchain>();
    let switches = app.state::<ToolPolicy>();
    let mut attached = Attached {
        app,
        switches: &switches,
        reach: Reach {
            document: &document,
            jobs: &jobs,
            toolchain: &toolchain,
        },
        serving: wanted,
        changed: false,
    };

    for item in receiver {
        let reply = match item {
            Item::Message(message) => {
                let id = message.get("id").filter(|id| !id.is_null()).cloned();
                // Cancelled while it waited its turn: never started.
                if id.as_ref().is_some_and(|id| inflight.cancelled(id)) {
                    inflight.finish(id.as_ref());
                    continue;
                }
                attached.changed = false;
                let mut reply = mcp::answer(&mut attached, envelope, &message);
                if attached.changed {
                    // Saved before the call is answered, so a client is never told a
                    // change was made and then finds the file without it. The window
                    // hears about the save too, which is what puts its own unsaved
                    // mark away.
                    if let Err(error) = save_as(None, app, &document, Source::Agent) {
                        if let Some(result) = reply.as_mut().and_then(|r| r.get_mut("result")) {
                            mcp::unsaved(result, &error.message);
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

/// A client driving the open window, as the protocol layer sees it.
struct Attached<'a> {
    app: &'a AppHandle,
    switches: &'a ToolPolicy,
    reach: Reach<'a>,
    /// The project this client greeted us about. Checked again on every call, because
    /// the person can close it or open another while a client is connected.
    serving: PathBuf,
    /// Whether the last call changed the document, and so has to be saved.
    changed: bool,
}

impl Attached<'_> {
    /// Refuse a call once the window has moved on to something else. Said as a
    /// refusal rather than by closing the socket, so a client hears why and can go
    /// back to opening the file itself.
    fn still_serving(&self) -> Result<(), ToolError> {
        let open = open_project(self.reach.document);
        serving(&self.serving, open.as_deref()).map_err(|why| {
            ToolError::new(
                ToolErrorCode::Host,
                format!("{why}, so {} is yours to open now", self.serving.display()),
                0,
            )
            .with_remedy("reconnect, or open the project file directly")
        })
    }
}

impl Runner for Attached<'_> {
    fn policy(&self) -> Policy {
        agent::policy(self.app, self.switches)
    }

    fn call(&mut self, name: &str, arguments: Value) -> Result<Reply, ToolError> {
        self.still_serving()?;
        // The revision travels inside the arguments over this carrier, as it does over
        // the other one, so there is none to pass beside them.
        let reply = agent::run(name, arguments, None, self.app, self.switches, self.reach)?;
        self.changed = reply.snapshot.is_some();
        Ok(Reply {
            result: reply.result,
            changed: self.changed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_serves_only_the_project_the_client_came_for() {
        let wanted = Path::new("/work/Cut.studio");
        assert!(serving(wanted, Some(wanted)).is_ok());

        // The one case this exists to stop: a client that read a claim, connected, and
        // would otherwise have edited whatever the person switched to in the meantime.
        let other = Path::new("/work/Other.studio");
        let why = serving(wanted, Some(other)).expect_err("a different project");
        assert!(
            why.contains("Other.studio"),
            "says what is open instead: {why}"
        );

        let why = serving(wanted, None).expect_err("no project at all");
        assert!(why.contains("no project"), "{why}");
    }
}
