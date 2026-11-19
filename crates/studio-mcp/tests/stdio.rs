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
        let mut child = Command::new(env!("CARGO_BIN_EXE_studio-mcp"))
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

    fn send(&mut self, line: &str) -> Value {
        writeln!(self.stdin, "{line}").unwrap();
        let mut reply = String::new();
        self.stdout.read_line(&mut reply).unwrap();
        serde_json::from_str(&reply).unwrap()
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
