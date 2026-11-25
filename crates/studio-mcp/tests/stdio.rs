//! The server as a client meets it: a process, lines in, lines out, and a file.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Server {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Server {
    fn start(project: &Path, extra: &[&str]) -> Self {
        Self::start_with_env(project, extra, &[])
    }

    fn start_with_env(project: &Path, extra: &[&str], env: &[(&str, &Path)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_studio-mcp"))
            .envs(env.iter().copied())
            .arg("--project")
            .arg(project)
            .args(["--new", "From a test"])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            next: 0,
        }
    }

    fn write(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
    }

    fn send(&mut self, line: &str) -> Value {
        self.write(line);
        self.read()
    }

    /// The next line the server writes, whatever it is.
    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string(),
        )
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.rpc(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )["result"]
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_client_can_connect_list_the_tools_and_read_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("cut.studio"), &[]);

    let hello = server.rpc("initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(hello["result"]["serverInfo"]["name"], "studio");
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");

    let tools = server.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"query.timeline"));
    assert!(
        !names.contains(&"history.undo"),
        "never offered to another process"
    );

    let overview = server.call("query.overview", json!({}));
    assert_eq!(overview["isError"], false);
    assert_eq!(overview["structuredContent"]["name"], "From a test");
}

#[test]
fn a_call_that_changes_the_project_is_on_disk_before_the_answer_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.studio");
    // Renaming is off by default, so it is switched on the way a person would.
    let mut server = Server::start(&path, &["--enable", "project.rename"]);
    let done = server.call("project.rename", json!({ "name": "Renamed" }));
    assert_eq!(done["isError"], false, "{done}");

    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["name"], "Renamed");
}

#[test]
fn a_tool_that_is_switched_off_is_neither_listed_nor_callable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.studio");
    let mut server = Server::start(&path, &["--disable", "timeline"]);
    let tools = server.rpc("tools/list", json!({}));
    assert!(tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| !t["name"].as_str().unwrap().starts_with("timeline.")));
    let refused = server.call("timeline.delete_clips", json!({ "clipIds": ["V1#1"] }));
    assert_eq!(refused["isError"], true);
    assert_eq!(refused["structuredContent"]["code"], "notAvailable");
}

#[test]
fn a_line_that_is_not_json_is_answered_and_the_server_carries_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("cut.studio"), &[]);
    let reply = server.send("this is not json");
    assert_eq!(reply["error"]["code"], -32700);
    let after = server.rpc("ping", json!({}));
    assert_eq!(after["result"], json!({}));
}

#[test]
fn a_project_that_is_not_there_is_not_invented_without_being_asked() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_studio-mcp"))
        .arg("--project")
        .arg(dir.path().join("missing.studio"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(!dir.path().join("missing.studio").exists());
}

#[test]
fn an_export_outside_the_allowed_folders_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("cut.studio"), &["--enable", "export"]);
    let target = elsewhere.path().join("cut.otio");
    let refused = server.call(
        "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": target }),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused["structuredContent"]["message"]
        .as_str()
        .unwrap()
        .contains("not somewhere this may write"));
    assert!(!target.exists());

    // Beside the project is always allowed.
    let beside = dir.path().join("cut.otio");
    let written = server.call(
        "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": beside }),
    );
    assert_eq!(written["isError"], false, "{written}");
    assert!(beside.exists());
}

#[test]
fn a_folder_named_when_the_server_starts_may_be_written_to() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let mut server = Server::start(
        &dir.path().join("cut.studio"),
        &[
            "--enable",
            "export",
            "--export-dir",
            elsewhere.path().to_str().unwrap(),
        ],
    );
    let target = elsewhere.path().join("cut.otio");
    let written = server.call(
        "export.interchange",
        json!({ "sequence": "Sequence 1", "format": "otio", "path": target }),
    );
    assert_eq!(written["isError"], false, "{written}");
    assert!(target.exists());
}

#[test]
fn a_ping_is_answered_while_a_tool_is_still_running() {
    let (dir, mut server) = server_with_a_slow_ffmpeg();
    let _ = dir;
    server.write(&silence_call(100));
    // The child sleeps for half a minute, so this proves the ping was heard mid-call.
    let pong = server.send(r#"{"jsonrpc":"2.0","id":101,"method":"ping"}"#);
    assert_eq!(pong["id"], 101);
    assert_eq!(pong["result"], json!({}));
}

#[test]
fn a_cancelled_call_stops_its_child_and_is_not_answered() {
    let (_dir, mut server) = server_with_a_slow_ffmpeg();
    server.write(&silence_call(100));
    server.write(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":100}}"#,
    );
    // The pong is the next line: the cancelled call wrote nothing before it, and
    // the server was free again well inside the child's 30 seconds.
    let started = std::time::Instant::now();
    let pong = server.send(r#"{"jsonrpc":"2.0","id":101,"method":"ping"}"#);
    assert_eq!(pong["id"], 101);
    // A call that follows is served normally, which shows the work thread was freed.
    let after = server.rpc("tools/list", json!({}));
    assert!(after["result"]["tools"].is_array());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the sleeping child was not stopped"
    );
}

#[test]
fn a_long_call_that_asked_for_progress_hears_how_it_is_going() {
    // MCP lets a caller put a progressToken in a request's _meta and then be told, as
    // notifications carrying that token, that the request is still being worked on.
    let (_dir, mut server) = server_with_a_slow_ffmpeg();
    let call = json!({ "jsonrpc": "2.0", "id": 200, "method": "tools/call",
        "params": { "name": "media.find_silence", "arguments": { "clip": "A1#1" },
                    "_meta": { "progressToken": "p-200" } } });
    server.write(&call.to_string());
    let first = server.read();
    assert_eq!(first["method"], "notifications/progress", "{first}");
    assert_eq!(first["params"]["progressToken"], "p-200");
    assert_eq!(first["params"]["progress"], 1);
    let second = server.read();
    assert_eq!(second["params"]["progress"], 2, "the count rises each time");
    // Done with it: cancelled, and the server serves on.
    server.write(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":200}}"#,
    );
    let mut next = server.send(r#"{"jsonrpc":"2.0","id":201,"method":"ping"}"#);
    // A notice already on its way when the cancel landed may come first.
    while next["method"] == "notifications/progress" {
        next = server.read();
    }
    assert_eq!(next["id"], 201);
}

#[test]
fn a_call_that_did_not_ask_for_progress_is_sent_none() {
    let (_dir, mut server) = server_with_a_slow_ffmpeg();
    server.write(&silence_call(300));
    std::thread::sleep(std::time::Duration::from_millis(2200));
    server.write(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":300}}"#,
    );
    let pong = server.send(r#"{"jsonrpc":"2.0","id":301,"method":"ping"}"#);
    assert_eq!(
        pong["id"], 301,
        "no progress notice came before the pong: {pong}"
    );
}

#[test]
fn a_cancel_for_a_request_that_is_not_running_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(&dir.path().join("cut.studio"), &[]);
    server
        .write(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#);
    // Id 1 is used afterwards and answered: the early cancel did not stick to it.
    let reply = server.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
    assert!(reply["result"]["tools"].is_array());
}

fn silence_call(id: u64) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": "media.find_silence", "arguments": { "clip": "A1#1" } } })
    .to_string()
}

/// A server whose FFmpeg is a script that sleeps, over a project with sound on A1, so
/// an analysis call takes as long as the test lets it and no real media is needed.
fn server_with_a_slow_ffmpeg() -> (tempfile::TempDir, Server) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let footage = dir.path().join("shot.mov");
    std::fs::write(&footage, b"x").unwrap();
    let ffmpeg = dir.path().join("slow-ffmpeg");
    std::fs::write(&ffmpeg, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut project = studio_core::testing::sample_edit();
    project.media[0].path = footage.display().to_string();
    let path = dir.path().join("cut.studio");
    studio_core::persist::save(&project, &path).unwrap();
    let server = Server::start_with_env(&path, &[], &[("STUDIO_FFMPEG", &ffmpeg)]);
    (dir, server)
}

// ---------------------------------------------------------------------------
// Who has the project
// ---------------------------------------------------------------------------

#[test]
fn the_project_is_nobodys_between_calls_so_the_app_can_open_it() {
    // The claim is what used to make a client and the app mutually exclusive. Held for
    // a call at a time, opening the project in the app is all a person has to do, and
    // this is the property that makes that true.
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Cut.studio");
    let mut server = Server::start(&project, &[]);
    server.rpc("initialize", json!({}));
    let answer = server.call("query.overview", json!({}));
    assert_eq!(answer["isError"], json!(false));
    let lock = studio_core::persist::ProjectLock::acquire(&project, "Studio")
        .expect("the server should not be holding the project between calls");
    drop(lock);
}

/// Claim a project the way the app does, saying where the catalogue is served. The
/// returned file is the claim: dropping it lets go.
#[cfg(unix)]
fn claimed_by_a_window(project: &Path, socket: &Path) -> std::fs::File {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(studio_core::persist::ProjectLock::path_for(project))
        .unwrap();
    file.try_lock().expect("nobody holds it yet");
    let record = json!({
        "pid": 4242, "holder": "Studio", "socket": socket.display().to_string(),
    });
    write!(file, "{record}").unwrap();
    file.flush().unwrap();
    file
}

/// A project file to find, so the server has something to open.
fn a_project_on_disk(path: &Path) {
    let project = studio_core::model::Project::new("Open in a window", Default::default());
    studio_core::persist::save(&project, path).unwrap();
}

#[test]
#[cfg(unix)]
fn a_call_goes_to_the_window_that_has_the_project_open() {
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Cut.studio");
    let socket = dir.path().join("studio.sock");
    a_project_on_disk(&project);
    let listener = UnixListener::bind(&socket).unwrap();
    let _claim = claimed_by_a_window(&project, &socket);

    // A window, as far as the server can tell: it greets, then answers one message.
    let window = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let hello: Value = serde_json::from_str(&line).unwrap();
        writeln!(writer, "{}", json!({ "serving": hello["project"] })).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        let asked: Value = serde_json::from_str(&line).unwrap();
        let answer = json!({
            "jsonrpc": "2.0",
            "id": asked["id"],
            "result": {
                "structuredContent": { "revision": 99 },
                "content": [{ "type": "text", "text": "answered in the window" }],
                "isError": false,
            },
        });
        writeln!(writer, "{answer}").unwrap();
        (hello, asked)
    });

    let mut server = Server::start(&project, &[]);
    // The handshake says what the server is, which is the same wherever calls go.
    let hello = server.rpc("initialize", json!({}));
    assert_eq!(hello["result"]["serverInfo"]["name"], json!("studio"));
    let answer = server.call("query.overview", json!({}));
    // 99 is a revision no document here has ever been at: this came from the window.
    assert_eq!(answer["structuredContent"]["revision"], json!(99));

    let (greeting, asked) = window.join().unwrap();
    assert_eq!(
        greeting["project"].as_str().unwrap(),
        project.display().to_string(),
        "the window is told which project the client means"
    );
    assert_eq!(asked["method"], json!("tools/call"));
    assert_eq!(asked["params"]["name"], json!("query.overview"));
}

#[test]
#[cfg(unix)]
fn a_window_that_closed_the_project_first_hands_the_call_back() {
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Cut.studio");
    let socket = dir.path().join("studio.sock");
    a_project_on_disk(&project);
    let listener = UnixListener::bind(&socket).unwrap();
    let claim = claimed_by_a_window(&project, &socket);

    // The person closed the project between the claim the client read and the
    // connection it made. The window says so, and lets the file go.
    let window = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        // Let go first, so that by the time the client is refused the project is free
        // and the retry can only go one way.
        drop(claim);
        writeln!(
            writer,
            "{}",
            json!({ "error": "this window has no project open" })
        )
        .unwrap();
    });

    let mut server = Server::start(&project, &[]);
    server.rpc("initialize", json!({}));
    let answer = server.call("query.overview", json!({}));
    assert_eq!(
        answer["isError"],
        json!(false),
        "the call should have been served here instead: {answer}"
    );
    assert_eq!(
        answer["structuredContent"]["name"],
        json!("Open in a window"),
        "served from the file this server opened"
    );
    window.join().unwrap();
}

/// What the window learned about a script reaches an agent that has no window: it is a
/// file in the folder the bakes live in, named for the script that was run.
#[test]
fn a_report_the_app_wrote_is_what_query_scene_says_about_that_script() {
    use studio_agent::host::write_script_report;
    use studio_core::scene::script::{script_key, ScriptReport};

    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.studio");
    let mut server = Server::start_with_env(
        &path,
        &["--enable", "scene", "--enable", "query.scene"],
        &[("STUDIO_SCENE_CACHE", cache.path())],
    );
    let state = |server: &mut Server| {
        let read = server.call("query.scene", json!({ "scene": "Logo" }));
        assert_eq!(read["isError"], false, "{read}");
        read["structuredContent"].clone()
    };
    let set = |server: &mut Server, script: &str| {
        let done = server.call(
            "scene.set_script",
            json!({ "sceneId": "Logo", "script": script }),
        );
        assert_eq!(done["isError"], false, "{done}");
    };
    // The key as the app's shell would work it out, from the document on disk.
    let key = || {
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let scene = serde_json::from_value(saved["scenes"][0].clone()).unwrap();
        script_key(&scene)
    };

    server.call("scene.add", json!({ "name": "Logo" }));
    set(&mut server, "nope();");
    assert_eq!(state(&mut server)["scriptState"], "notRun");

    let failed = ScriptReport {
        error: Some("nope is not defined (line 1)".into()),
    };
    write_script_report(cache.path(), &key(), &failed).unwrap();
    let read = state(&mut server);
    assert_eq!(read["scriptState"], "error");
    assert_eq!(read["scriptError"], "nope is not defined (line 1)");

    set(&mut server, "other();");
    assert_eq!(state(&mut server)["scriptState"], "notRun");

    set(&mut server, "");
    assert_eq!(state(&mut server)["scriptState"], "ok");
}
