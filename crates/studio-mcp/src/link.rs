//! The way through to a window that has the project open.
//!
//! When the app holds a project it says so in the claim it leaves beside the file,
//! and says where it answers the catalogue. This is the other end of that: a
//! connection to the socket the claim named, over which the conversation continues
//! unchanged. Nothing is translated here. The same message a client sent is the one
//! the window is asked, and its answer is passed back as it came, because both ends
//! are the same protocol from the same catalogue.
//!
//! What is here on top of the protocol is the greeting. A client reaches this socket
//! because a lock said to, and between reading the lock and connecting, the person may
//! have closed the project. So the first line says which project this is about, and a
//! window that has moved on says so rather than quietly editing something else.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// A connection to the window, opened when first needed and reopened if it drops.
pub struct Link {
    socket: PathBuf,
    project: Option<PathBuf>,
    structured_only: bool,
    #[cfg(unix)]
    live: Option<unix::Wire>,
}

impl Link {
    pub fn to(socket: &Path, project: Option<&Path>, structured_only: bool) -> Self {
        Self {
            socket: socket.to_path_buf(),
            project: project.map(Path::to_path_buf),
            structured_only,
            #[cfg(unix)]
            live: None,
        }
    }

    /// Whether this is the way to the window listening on `socket`.
    pub fn serves(&self, socket: &Path) -> bool {
        self.socket == socket
    }

    /// Put one message to the window. `None` for a notification, which gets no answer.
    ///
    /// An error here means the window could not be reached or would not serve this
    /// project, and the caller decides what to do about it: usually to look again at
    /// who holds the file, because a window that has gone has also let the lock go.
    #[cfg(unix)]
    pub fn ask(&mut self, message: &Value) -> Result<Option<Value>, String> {
        // One retry, and only on a connection that was already open: a socket kept
        // from an earlier call may have been closed at the other end since, which is
        // not a failure to report but a reason to dial again.
        let reconnecting = self.live.is_none();
        match self.attempt(message) {
            Err(error) if reconnecting => Err(error),
            Err(_) => {
                self.live = None;
                self.attempt(message)
            }
            answer => answer,
        }
    }

    #[cfg(not(unix))]
    pub fn ask(&mut self, _message: &Value) -> Result<Option<Value>, String> {
        Err(format!(
            "{} is open in a window, and reaching it needs a Unix socket, which this \
             platform does not have",
            self.project
                .as_deref()
                .map_or("the project".into(), |p| p.display().to_string())
        ))
    }

    #[cfg(unix)]
    fn attempt(&mut self, message: &Value) -> Result<Option<Value>, String> {
        let wire = match &mut self.live {
            Some(wire) => wire,
            None => {
                let wire =
                    unix::Wire::greet(&self.socket, self.project.as_deref(), self.structured_only)?;
                self.live.insert(wire)
            }
        };
        wire.say(message)
    }
}

#[cfg(unix)]
mod unix {
    use super::Value;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;

    pub struct Wire {
        write: UnixStream,
        read: BufReader<UnixStream>,
    }

    impl Wire {
        pub fn greet(
            socket: &Path,
            project: Option<&Path>,
            structured_only: bool,
        ) -> Result<Self, String> {
            let stream = UnixStream::connect(socket)
                .map_err(|e| format!("could not reach the window at {}: {e}", socket.display()))?;
            let read = BufReader::new(
                stream
                    .try_clone()
                    .map_err(|e| format!("could not read from the window: {e}"))?,
            );
            let mut wire = Self {
                write: stream,
                read,
            };
            // With no project named, the window serves whichever one it has open.
            let mut hello = serde_json::json!({ "structuredOnly": structured_only });
            if let Some(project) = project {
                hello["project"] = project.display().to_string().into();
            }
            let answer = wire
                .send(&hello)
                .and_then(|()| wire.line())?
                .ok_or_else(|| "the window said nothing".to_string())?;
            if let Some(why) = answer.get("error").and_then(Value::as_str) {
                return Err(why.to_string());
            }
            Ok(wire)
        }

        /// One message, and its answer if it asked for one.
        pub fn say(&mut self, message: &Value) -> Result<Option<Value>, String> {
            self.send(message)?;
            // No id is a notification: nothing comes back, and waiting would hang.
            if message.get("id").filter(|id| !id.is_null()).is_none() {
                return Ok(None);
            }
            self.line()
        }

        fn send(&mut self, message: &Value) -> Result<(), String> {
            writeln!(self.write, "{message}")
                .and_then(|()| self.write.flush())
                .map_err(|e| format!("the window stopped listening: {e}"))
        }

        fn line(&mut self) -> Result<Option<Value>, String> {
            let mut text = String::new();
            match self.read.read_line(&mut text) {
                Ok(0) => Err("the window closed the connection".into()),
                Ok(_) => serde_json::from_str(&text)
                    .map(Some)
                    .map_err(|e| format!("the window said something unexpected: {e}")),
                Err(error) => Err(format!("could not read from the window: {error}")),
            }
        }
    }
}
