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
                let window = Studio {
                    app: &app,
                    switches: &app.state::<ToolPolicy>(),
                    reach: Reach {
                        document: &app.state::<Document>(),
                        jobs: &app.state::<Jobs>(),
                        toolchain: &app.state::<Toolchain>(),
                    },
                };
                if let Err(error) = converse(&window, stream) {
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
    /// Left out by a client that has no file of its own in mind and means whatever
    /// this window has open, now and for as long as it stays connected.
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    structured_only: bool,
}

/// What the conversation needs from the window it is driving.
///
/// One trait, so that everything above it (the socket, the greeting, the protocol and
/// the saving) can be tested without an app to run: the real implementation is the
/// only part that needs one, and it is four lines of handing work to `agent::run`.
trait Window {
    /// The project this window has open, if it has one.
    fn open_project(&self) -> Option<PathBuf>;

    /// Which tools the person has switched on. Asked each time, because they can
    /// change it while a client is connected.
    fn policy(&self) -> Policy;

    /// Run one tool, as a pane in the window would.
    fn call(&self, name: &str, arguments: Value) -> Result<Reply, ToolError>;

    /// Write the open project to its file.
    fn save(&self) -> Result<(), String>;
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
fn converse<W: Window>(window: &W, stream: UnixStream) -> std::io::Result<()> {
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
    let follows = hello.project.is_none();
    let wanted = match hello.project.as_deref().map(PathBuf::from) {
        Some(named) => named,
        None => match window.open_project() {
            Some(open) => open,
            None => return emit(&out, &json!({ "error": "this window has no project open" })),
        },
    };
    if let Err(why) = serving(&wanted, window.open_project().as_deref()) {
        return emit(&out, &json!({ "error": why }));
    }
    emit(&out, &json!({ "serving": wanted.display().to_string() }))?;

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

    let mut calls = Calls {
        window,
        serving: wanted,
        follows,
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
                calls.changed = false;
                let mut reply = mcp::answer(&mut calls, envelope, &message);
                if calls.changed {
                    // Saved before the call is answered, so a client is never told a
                    // change was made and then finds the file without it. The window
                    // hears about the save too, which is what puts its own unsaved
                    // mark away.
                    if let Err(why) = window.save() {
                        if let Some(result) = reply.as_mut().and_then(|r| r.get_mut("result")) {
                            mcp::unsaved(result, &why);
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
struct Calls<'a, W> {
    window: &'a W,
    /// The project this client greeted us about. Checked again on every call, because
    /// the person can close it or open another while a client is connected.
    serving: PathBuf,
    /// Whether this client came for whatever the window has open rather than for one
    /// file. It is then taken along when the person opens another project, and told
    /// so once, by a refusal, before anything is done to the new one.
    follows: bool,
    /// Whether the last call changed the document, and so has to be saved.
    changed: bool,
}

impl<W: Window> Runner for Calls<'_, W> {
    fn policy(&self) -> Policy {
        self.window.policy()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Result<Reply, ToolError> {
        // Refused rather than answered, and said as a refusal rather than by closing
        // the socket, so a client hears why and can go back to opening the file itself.
        let open = self.window.open_project();
        if let Err(why) = serving(&self.serving, open.as_deref()) {
            if let (true, Some(open)) = (self.follows, open) {
                // A different document from the one this client last read. It is told
                // before it touches it: what it knows of clips and revisions is about
                // the other project.
                let was = std::mem::replace(&mut self.serving, open);
                return Err(ToolError::new(
                    ToolErrorCode::Host,
                    format!(
                        "the window now has {} open, not {}",
                        self.serving.display(),
                        was.display()
                    ),
                    0,
                )
                .with_remedy("read the project again with query.overview before changing it"));
            }
            return Err(ToolError::new(
                ToolErrorCode::Host,
                format!("{why}, so {} is yours to open now", self.serving.display()),
                0,
            )
            .with_remedy("reconnect, or open the project file directly"));
        }
        let reply = self.window.call(name, arguments)?;
        self.changed = reply.changed;
        Ok(reply)
    }
}

/// The window itself.
struct Studio<'a> {
    app: &'a AppHandle,
    switches: &'a ToolPolicy,
    reach: Reach<'a>,
}

impl Window for Studio<'_> {
    fn open_project(&self) -> Option<PathBuf> {
        self.reach.document.session().as_ref()?.path.clone()
    }

    fn policy(&self) -> Policy {
        agent::policy(self.app, self.switches)
    }

    fn call(&self, name: &str, arguments: Value) -> Result<Reply, ToolError> {
        // The revision travels inside the arguments over this carrier, as it does over
        // the other one, so there is none to pass beside them.
        let reply = agent::run(name, arguments, None, self.app, self.switches, self.reach)?;
        Ok(Reply {
            result: reply.result,
            changed: reply.snapshot.is_some(),
        })
    }

    fn save(&self) -> Result<(), String> {
        save_as(None, self.app, self.reach.document, Source::Agent)
            .map(|_| ())
            .map_err(|error| error.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A window, without an app: it records what it was asked and answers plausibly.
    struct Fake {
        open: Mutex<Option<PathBuf>>,
        /// What happened, in order: a call by name, or a save.
        log: Mutex<Vec<String>>,
        /// Whether a call is to report having changed the document.
        changes: AtomicBool,
        /// Why saving fails, when it is to fail.
        save_fails: Option<String>,
        switched_on: Vec<String>,
        switched_off: Vec<String>,
    }

    impl Fake {
        fn with(open: Option<&str>) -> Self {
            Self {
                open: Mutex::new(open.map(PathBuf::from)),
                log: Mutex::new(Vec::new()),
                changes: AtomicBool::new(true),
                save_fails: None,
                switched_on: Vec::new(),
                switched_off: Vec::new(),
            }
        }
    }

    impl Window for Fake {
        fn open_project(&self) -> Option<PathBuf> {
            self.open.lock().unwrap().clone()
        }

        fn policy(&self) -> Policy {
            let mut policy = Policy::new(studio_agent::Surface::InApp);
            policy.also = self.switched_on.clone();
            policy.except = self.switched_off.clone();
            policy
        }

        fn call(&self, name: &str, _arguments: Value) -> Result<Reply, ToolError> {
            self.log.lock().unwrap().push(name.to_string());
            Ok(Reply {
                result: json!({ "revision": 7, "did": "whatever was asked" }),
                changed: self.changes.load(Ordering::SeqCst),
            })
        }

        fn save(&self) -> Result<(), String> {
            self.log.lock().unwrap().push("save".into());
            match &self.save_fails {
                Some(why) => Err(why.clone()),
                None => Ok(()),
            }
        }
    }

    /// A client on the other end of a real socket, talking to `converse`.
    struct Client {
        write: UnixStream,
        read: BufReader<UnixStream>,
    }

    impl Client {
        /// Start a conversation against `window`, and hand back the client's end and
        /// the thread serving it.
        fn to(window: &Arc<Fake>) -> (Self, thread::JoinHandle<()>) {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let window = Arc::clone(window);
            let serving = thread::spawn(move || {
                converse(&*window, theirs).unwrap();
            });
            let client = Client {
                read: BufReader::new(ours.try_clone().unwrap()),
                write: ours,
            };
            (client, serving)
        }

        fn say(&mut self, message: &Value) {
            writeln!(self.write, "{message}").unwrap();
        }

        fn heard(&mut self) -> Value {
            let mut line = String::new();
            self.read.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        }

        fn greet(&mut self, project: &str) -> Value {
            self.say(&json!({ "project": project }));
            self.heard()
        }

        fn call(&mut self, name: &str) -> Value {
            self.say(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": {} },
            }));
            self.heard()
        }

        /// Hang up, which is how a conversation ends.
        fn leave(self) {
            drop(self.write);
            drop(self.read);
        }
    }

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

    #[test]
    fn a_greeting_for_a_project_this_window_does_not_have_is_turned_away() {
        let window = Arc::new(Fake::with(Some("/work/Other.studio")));
        let (mut client, serving) = Client::to(&window);
        let answer = client.greet("/work/Cut.studio");
        assert!(
            answer["error"].as_str().unwrap().contains("Other.studio"),
            "{answer}"
        );
        client.leave();
        serving.join().unwrap();
        assert!(
            window.log.lock().unwrap().is_empty(),
            "nothing should have been run"
        );
    }

    #[test]
    fn a_call_runs_in_the_window_and_is_saved_before_it_is_answered() {
        let window = Arc::new(Fake::with(Some("/work/Cut.studio")));
        let (mut client, serving) = Client::to(&window);
        assert_eq!(
            client.greet("/work/Cut.studio")["serving"],
            "/work/Cut.studio"
        );

        let answer = client.call("clip.set_speed");
        assert_eq!(answer["result"]["isError"], json!(false));
        assert_eq!(answer["result"]["structuredContent"]["revision"], json!(7));

        client.leave();
        serving.join().unwrap();
        // Reading the answer means the save had already happened: the answer is
        // written after it, so a client is never told of a change it would not find.
        assert_eq!(*window.log.lock().unwrap(), vec!["clip.set_speed", "save"]);
    }

    #[test]
    fn a_call_that_changed_nothing_is_not_saved() {
        let mut fake = Fake::with(Some("/work/Cut.studio"));
        fake.changes = AtomicBool::new(false);
        let window = Arc::new(fake);
        let (mut client, serving) = Client::to(&window);
        client.greet("/work/Cut.studio");
        client.call("query.overview");
        client.leave();
        serving.join().unwrap();
        assert_eq!(*window.log.lock().unwrap(), vec!["query.overview"]);
    }

    #[test]
    fn a_change_that_could_not_be_saved_is_said_to_have_failed() {
        let mut fake = Fake::with(Some("/work/Cut.studio"));
        fake.save_fails = Some("the disk is full".into());
        let (mut client, serving) = Client::to(&Arc::new(fake));
        client.greet("/work/Cut.studio");
        let answer = client.call("clip.set_speed");
        // The edit happened in the window and is not on disk, which is a failure of
        // the call: a client that read success would go on as if its work were kept.
        assert_eq!(answer["result"]["isError"], json!(true));
        let said = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(said.contains("the disk is full"), "{said}");
        client.leave();
        serving.join().unwrap();
    }

    #[test]
    fn closing_the_project_refuses_the_next_call_instead_of_editing_another() {
        let window = Arc::new(Fake::with(Some("/work/Cut.studio")));
        let (mut client, serving) = Client::to(&window);
        client.greet("/work/Cut.studio");
        assert_eq!(
            client.call("clip.set_speed")["result"]["isError"],
            json!(false)
        );

        // The person closes it and opens something else, mid-conversation.
        *window.open.lock().unwrap() = Some(PathBuf::from("/work/Other.studio"));

        let answer = client.call("clip.set_speed");
        assert_eq!(
            answer["result"]["isError"],
            json!(true),
            "the second call should have been refused: {answer}"
        );
        let said = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            said.contains("Other.studio"),
            "says what is open now: {said}"
        );
        assert!(
            said.contains("Cut.studio"),
            "and what is the client's again"
        );

        client.leave();
        serving.join().unwrap();
        assert_eq!(
            *window.log.lock().unwrap(),
            vec!["clip.set_speed", "save"],
            "the refused call never reached the window"
        );
    }

    #[test]
    fn a_client_that_names_no_project_is_served_whatever_is_open() {
        let window = Arc::new(Fake::with(Some("/work/Cut.studio")));
        let (mut client, serving) = Client::to(&window);
        client.say(&json!({}));
        assert_eq!(client.heard(), json!({ "serving": "/work/Cut.studio" }));
        assert_eq!(
            client.call("clip.set_speed")["result"]["isError"],
            json!(false)
        );

        // The person opens another project. The client is taken along, and is told
        // once, by a refusal, before anything is done to the new one.
        *window.open.lock().unwrap() = Some(PathBuf::from("/work/Other.studio"));
        let answer = client.call("clip.set_speed");
        assert_eq!(answer["result"]["isError"], json!(true), "{answer}");
        let said = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(said.contains("now has /work/Other.studio"), "{said}");
        assert_eq!(
            client.call("clip.set_speed")["result"]["isError"],
            json!(false),
            "the call after it is made on the new project"
        );

        client.leave();
        serving.join().unwrap();
        assert_eq!(
            *window.log.lock().unwrap(),
            vec!["clip.set_speed", "save", "clip.set_speed", "save"],
            "the refused call never reached the window"
        );
    }

    #[test]
    fn a_client_that_names_no_project_is_turned_away_when_nothing_is_open() {
        let window = Arc::new(Fake::with(None));
        let (mut client, serving) = Client::to(&window);
        client.say(&json!({}));
        assert_eq!(
            client.heard(),
            json!({ "error": "this window has no project open" })
        );
        client.leave();
        serving.join().unwrap();
    }

    #[test]
    fn the_tools_offered_are_the_ones_the_person_switched_on() {
        let mut fake = Fake::with(Some("/work/Cut.studio"));
        fake.switched_off = vec!["export".into()];
        fake.switched_on = vec!["history.undo".into()];
        let (mut client, serving) = Client::to(&Arc::new(fake));
        client.greet("/work/Cut.studio");
        client.say(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let answer = client.heard();
        let names: Vec<&str> = answer["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"query.overview"));
        assert!(
            !names.iter().any(|name| name.starts_with("export.")),
            "a whole area switched off in the app is not offered here either: {names:?}"
        );
        // Undo can be offered at all, which is the point of attaching: a client
        // holding a file of its own is never shown it, because there is no history
        // there to walk. Here there is, and it is the person's own.
        assert!(
            names.contains(&"history.undo"),
            "an attached client shares the window's history: {names:?}"
        );
        client.leave();
        serving.join().unwrap();
    }
}
