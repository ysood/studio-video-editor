//! Why a call did not happen, in terms its caller can act on.
//!
//! A refusal is an answer, not a failure. The document declining an edit is the normal
//! way a caller learns what it may do, so the shape here is built for recovery: what
//! went wrong, whether trying again could ever help, what to do instead, and where the
//! document actually is.
//!
//! That third field matters more than it looks. Without it a caller's only move after a
//! refusal is to try the same thing again, which for every refusal the document issues
//! is guaranteed to fail the same way, because applying a command is deterministic.

use crate::tool::{Surface, Tool};
use crate::Policy;
use serde::Serialize;
use serde_json::Value;
use studio_core::edit::EditError;
use studio_core::select::SelectError;
use thiserror::Error;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ToolErrorCode {
    /// No tool by that name.
    UnknownTool,
    /// The tool exists but is not offered here.
    NotAvailable,
    /// The arguments did not fit the schema.
    BadArguments,
    /// What the caller named could not be found, or named more than one thing.
    BadSelector,
    /// The document has moved since the caller last looked.
    StaleRevision,
    /// Whatever was named is not in the document.
    NotFound,
    TrackLocked,
    WrongTrackKind,
    MediaInUse,
    SceneInUse,
    InvalidArgument,
    /// The edit would have left the document invalid.
    Invalid,
    /// Something outside the document refused: a file, a tool, a running job.
    Host,
    /// Something else is using the one thing this needs. The only code worth retrying.
    Busy,
    /// The answer would have been larger than a caller can usefully read.
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Error, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
#[ts(export)]
pub struct ToolError {
    pub code: ToolErrorCode,
    pub message: String,
    /// What to do instead, naming the tool and the argument that would do it. Absent
    /// when there is nothing useful to say.
    pub remedy: Option<String>,
    /// Whether the same call could succeed later. False for everything the document
    /// refuses, because applying a command is deterministic: the same command against
    /// the same document is refused again. A caller that cannot tell these apart spends
    /// its turns retrying a decision that will not change.
    pub retryable: bool,
    /// Where the document actually is, so a caller holding a stale id knows the
    /// difference between "that never existed" and "the document moved, look again".
    #[ts(type = "number")]
    pub revision: u64,
    /// The underlying error, as it serializes itself.
    #[ts(type = "unknown")]
    pub details: Value,
}

impl ToolError {
    pub fn new(code: ToolErrorCode, message: impl Into<String>, revision: u64) -> Self {
        Self {
            code,
            message: message.into(),
            remedy: None,
            retryable: false,
            revision,
            details: Value::Null,
        }
    }

    pub fn with_remedy(mut self, remedy: impl Into<String>) -> Self {
        self.remedy = Some(remedy.into());
        self
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    /// An edit the document refused.
    ///
    /// The remedies name the tool that would get the caller unstuck, because "track is
    /// locked" tells it what happened and not what to do about it.
    pub fn from_edit(error: EditError, revision: u64) -> Self {
        let code = match &error {
            EditError::NotFound { .. } => ToolErrorCode::NotFound,
            EditError::TrackLocked { .. } => ToolErrorCode::TrackLocked,
            EditError::WrongTrackKind => ToolErrorCode::WrongTrackKind,
            EditError::MediaInUse { .. } => ToolErrorCode::MediaInUse,
            EditError::SceneInUse { .. } => ToolErrorCode::SceneInUse,
            EditError::InvalidArgument { .. } => ToolErrorCode::InvalidArgument,
            EditError::Invalid { .. } => ToolErrorCode::Invalid,
        };
        let remedy = match &error {
            EditError::NotFound { .. } => {
                Some("the id may be out of date; query.timeline lists what is there now")
            }
            EditError::TrackLocked { .. } => Some(
                "unlock it with track.set_state { locked: false }, or choose another track",
            ),
            EditError::WrongTrackKind => {
                Some("pictures go on video tracks and sound on audio ones; query.timeline gives each track's kind")
            }
            EditError::MediaInUse { .. } => {
                Some("remove the clips using it first; query.clips { media } lists them")
            }
            EditError::SceneInUse { .. } => {
                Some("delete the clips playing it first; query.timeline shows them by its name")
            }
            // The document's own reason is already specific, and anything added here
            // would be a worse guess than the one it gave.
            EditError::InvalidArgument { .. } => None,
            EditError::Invalid { .. } => None,
        };
        let details = serde_json::to_value(&error).unwrap_or(Value::Null);
        let mut out = Self::new(code, error.to_string(), revision).with_details(details);
        if let Some(remedy) = remedy {
            out = out.with_remedy(remedy);
        }
        out
    }

    /// Something the caller named could not be resolved.
    pub fn from_select(error: SelectError, revision: u64) -> Self {
        let details = serde_json::to_value(&error).unwrap_or(Value::Null);
        Self::new(ToolErrorCode::BadSelector, error.to_string(), revision).with_details(details)
    }

    pub fn unknown_tool(name: &str, revision: u64) -> Self {
        Self::new(
            ToolErrorCode::UnknownTool,
            format!("no tool called {name}"),
            revision,
        )
    }

    pub fn stale(expected: u64, revision: u64) -> Self {
        Self::new(
            ToolErrorCode::StaleRevision,
            format!("the document is at revision {revision}, not {expected}"),
            revision,
        )
        .with_remedy("read the document again and reissue against what is there now")
    }

    pub fn bad_arguments(why: impl Into<String>, revision: u64) -> Self {
        Self::new(ToolErrorCode::BadArguments, why, revision)
    }

    /// The tool exists and this caller may not call it.
    ///
    /// Two answers, because a caller sent after a switch that cannot be thrown is
    /// worse off than one told plainly that there is none. A tool switched off can be
    /// switched on, and where that is done depends on who is asking: a client driving
    /// the open window is held to the person's own settings, and its own command line
    /// has nothing to do with it. A tool that is not offered on this surface at all
    /// cannot be switched on anywhere, and saying otherwise sends somebody to a
    /// settings page to look for a switch that is not there.
    pub fn not_available(tool: &Tool, policy: &Policy, revision: u64) -> Self {
        let offered_here = tool.available_on(policy.surface);
        let what = if offered_here {
            "is not switched on here"
        } else {
            "is not offered here"
        };
        let remedy = match (offered_here, policy.surface) {
            (true, Surface::InApp) => {
                "use one of the tools you were offered. A person switches this one on under Workspace > Assistant Tools in the app".to_string()
            }
            (true, Surface::External) => {
                "use one of the tools you were offered. A person switches this one on with --enable when the server is started".to_string()
            }
            // Nothing switches it on, so the remedy is the other way of getting it
            // done rather than a switch. Undo is the whole of this case today: there
            // is no shared history to walk in a process holding its own file.
            (false, _) => format!(
                "use one of the tools you were offered; no switch adds {}, so ask the person to do it in the app",
                tool.name
            ),
        };
        Self::new(
            ToolErrorCode::NotAvailable,
            format!("{} {what}", tool.name),
            revision,
        )
        .with_remedy(remedy)
    }

    pub fn host(why: impl Into<String>, revision: u64) -> Self {
        Self::new(ToolErrorCode::Host, why, revision)
    }

    pub fn busy(why: impl Into<String>, revision: u64) -> Self {
        Self::new(ToolErrorCode::Busy, why, revision).retryable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> Tool {
        crate::find(name).expect("a tool by that name")
    }

    #[test]
    fn a_switch_that_can_be_thrown_is_pointed_at_where_it_lives() {
        // Switched off by the person, in the app: theirs to switch back on, and a
        // client attached to the window is held to the same setting however it was
        // started, so its own command line is not the answer.
        let mut policy = Policy::new(Surface::InApp);
        policy.except = vec!["export".into()];
        let refused = ToolError::not_available(&tool("export.render"), &policy, 3);
        let remedy = refused.remedy.unwrap();
        assert!(remedy.contains("Assistant Tools"), "{remedy}");
        assert!(
            !remedy.contains("--enable"),
            "a flag the window would ignore: {remedy}"
        );

        // The same tool off in a server holding its own file: started with a flag, so
        // that is what turns it on.
        let mut policy = Policy::new(Surface::External);
        policy.except = vec!["export".into()];
        let refused = ToolError::not_available(&tool("export.render"), &policy, 3);
        let remedy = refused.remedy.unwrap();
        assert!(remedy.contains("--enable"), "{remedy}");
        assert!(!remedy.contains("Assistant Tools"), "{remedy}");
    }

    #[test]
    fn a_tool_no_switch_can_reach_does_not_send_anybody_looking_for_one() {
        // Undo is not offered to a caller holding its own file, and no setting and no
        // flag changes that: there is no shared history there to walk. Being told to
        // try --enable would send its person to a flag that does nothing.
        let policy = Policy::new(Surface::External);
        let refused = ToolError::not_available(&tool("history.undo"), &policy, 0);
        assert!(
            refused.message.contains("not offered"),
            "not the same thing as switched off: {}",
            refused.message
        );
        let remedy = refused.remedy.unwrap();
        assert!(!remedy.contains("--enable"), "{remedy}");
        assert!(!remedy.contains("Assistant Tools"), "{remedy}");
        assert!(remedy.contains("no switch"), "{remedy}");
    }
}
