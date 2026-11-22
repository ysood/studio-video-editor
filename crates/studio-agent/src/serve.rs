//! The parts of being a server that do not depend on what carries the messages.
//!
//! `mcp::handle_with` answers one message and knows nothing about where it came from.
//! Around it every server needs the same three things, and they are the parts easy to
//! get subtly wrong: read one JSON message per line without a line that is not JSON
//! ending the conversation, answer `ping` and note `notifications/cancelled` while a
//! long call is still running, and write answers one at a time so two threads never
//! interleave a line.
//!
//! Studio has two servers, one reading a pipe and one reading a socket, so this lives
//! here rather than in either of them. What stays with each is the part only it can do:
//! owning the document, reaching the disk, and deciding what to do when a call changes
//! something.
//!
//! The shape is a reading thread and a working thread. The reading thread never blocks
//! on work, which is what lets a cancellation arrive while the call it cancels is still
//! going, and the queue between them keeps everything else in the order it was sent.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{mpsc, Arc, Mutex};

/// The requests that have been read and not yet answered, and whether each has been
/// cancelled. Shared between the thread that reads and the one that works.
#[derive(Default)]
pub struct Inflight(Mutex<HashMap<String, bool>>);

impl Inflight {
    // JSON ids are numbers or strings; their text form tells `1` from `"1"`.
    fn key(id: &Value) -> String {
        id.to_string()
    }

    fn table(&self) -> std::sync::MutexGuard<'_, HashMap<String, bool>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A request was read.
    pub fn begin(&self, id: &Value) {
        self.table().insert(Self::key(id), false);
    }

    /// Mark a request cancelled. One that is not here (never sent, or already
    /// answered) is ignored, so a late cancel cannot hit a later request that reuses
    /// the id.
    pub fn cancel(&self, id: &Value) {
        if let Some(cancelled) = self.table().get_mut(&Self::key(id)) {
            *cancelled = true;
        }
    }

    /// Whether the client has asked for this request to be abandoned.
    pub fn cancelled(&self, id: &Value) -> bool {
        self.table().get(&Self::key(id)).copied().unwrap_or(false)
    }

    /// The request is over. Says whether it was cancelled, in which case it is not
    /// to be answered.
    pub fn finish(&self, id: Option<&Value>) -> bool {
        id.and_then(|id| self.table().remove(&Self::key(id)))
            .unwrap_or(false)
    }
}

/// What the reading thread does with one parsed message.
#[derive(Debug, PartialEq)]
pub enum Route {
    /// `notifications/cancelled` for this request id.
    Cancel(Value),
    /// A `ping` with this id, answered at once.
    Ping(Value),
    /// Everything else, for the working thread, in the order it arrived.
    Forward(Value),
}

/// Decide who handles a message. Only the two things that must be heard while a tool
/// is running are taken out of line: everything else keeps its order.
pub fn route(message: Value) -> Route {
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

/// What the reading thread hands the working one.
pub enum Item {
    /// A message to answer.
    Message(Value),
    /// A line that was not JSON; answered in its place in the order.
    Unparseable,
}

/// One line at a time to the client, so two threads never interleave one.
pub fn emit<W: Write>(out: &Mutex<W>, message: &Value) -> std::io::Result<()> {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(out, "{message}")?;
    out.flush()
}

/// Read messages until the input closes, answering `ping` and taking note of
/// cancellations as they arrive and passing the rest on.
///
/// Returns when the input ends or the working thread has gone away.
pub fn read_messages<R: BufRead, W: Write>(
    mut input: R,
    sender: &mpsc::Sender<Item>,
    inflight: &Arc<Inflight>,
    out: &Arc<Mutex<W>>,
) {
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
                    if emit(out, &pong).is_err() {
                        break;
                    }
                    continue;
                }
                Route::Forward(message) => {
                    // Known before it is queued, so a cancel that arrives while it
                    // waits its turn is not lost.
                    // `initialize` may not be cancelled: a client that tried would get
                    // no answer to the one request everything else waits on.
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

    #[test]
    fn a_cancel_that_arrives_after_the_answer_does_not_touch_the_next_request() {
        let inflight = Inflight::default();
        inflight.begin(&json!(1));
        assert!(!inflight.cancelled(&json!(1)));
        // Answered, so no longer in the table.
        assert!(!inflight.finish(Some(&json!(1))));
        // The client's cancel arrives late and lands on nothing.
        inflight.cancel(&json!(1));
        // The id comes round again on a new request, which is not cancelled.
        inflight.begin(&json!(1));
        assert!(!inflight.cancelled(&json!(1)));
    }

    #[test]
    fn a_number_and_a_string_with_the_same_digits_are_different_requests() {
        let inflight = Inflight::default();
        inflight.begin(&json!(1));
        inflight.begin(&json!("1"));
        inflight.cancel(&json!("1"));
        assert!(inflight.cancelled(&json!("1")));
        assert!(!inflight.cancelled(&json!(1)));
    }
}
