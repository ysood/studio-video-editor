//! What a tool is, before any question of how it is carried.
//!
//! The shapes here are the ones the Model Context Protocol asks for, because that is
//! the format callers will want and inventing a second one would mean translating
//! twice. They are not tied to it: nothing in this crate speaks a wire protocol, and an
//! adapter decides how a tool and its result are rendered.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// What a tool is about. The name of every tool begins with its area, so a caller
/// reading a list sees them grouped, and so a whole area can be turned on or off at
/// once without naming each tool in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Area {
    /// The project as a whole.
    Project,
    Sequence,
    Track,
    /// Putting clips on the timeline and moving them about.
    Timeline,
    /// Changing a clip that is already placed.
    Clip,
    /// The bin.
    Media,
    /// 3D layers: the scenes in the bin and what they are built from.
    Scene,
    /// Reading the document. Everything here is read only.
    Query,
    /// Undo and redo.
    History,
    /// Everything that writes a file for somebody else: a render, an interchange file,
    /// a conform package.
    Export,
    /// Several edits as one step.
    Edit,
}

impl Area {
    /// Every area, in the order a list of them reads best.
    pub const ALL: [Area; 11] = [
        Area::Query,
        Area::Timeline,
        Area::Clip,
        Area::Track,
        Area::Sequence,
        Area::Media,
        Area::Scene,
        Area::Project,
        Area::Edit,
        Area::History,
        Area::Export,
    ];
}

impl Area {
    pub fn as_str(self) -> &'static str {
        match self {
            Area::Project => "project",
            Area::Sequence => "sequence",
            Area::Track => "track",
            Area::Timeline => "timeline",
            Area::Clip => "clip",
            Area::Media => "media",
            Area::Scene => "scene",
            Area::Query => "query",
            Area::History => "history",
            Area::Export => "export",
            Area::Edit => "edit",
        }
    }
}

/// Where a tool may be offered.
///
/// Not every tool is safe everywhere, and what decides it is what the caller is
/// driving rather than which process it sits in. A caller driving the document a
/// window is showing, with the person watching and one shared history behind it, may
/// undo. A caller holding a project file of its own may not: there is no history to
/// walk, and an undo would be a rewind of nobody's edit.
///
/// Which is why a client attached to the open window counts as `InApp` though it is
/// another process entirely. It edits through the same session the pane
/// edits through, so "undo that" from the client and the keystroke in the window are
/// the same action on the same stack. The two came apart when the app learned to serve
/// the catalogue on a socket, and the condition, not the process, is what was meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Surface {
    /// Driving the document on screen, from a pane in the window or from a client
    /// attached to it.
    InApp,
    /// Holding a project file of its own, with no window and no history.
    External,
}

/// How a tool behaves, for a caller deciding whether to ask first.
///
/// These are the Model Context Protocol's hints, and its defaults are pessimistic: left
/// unsaid, a tool is taken to be destructive and to reach an open world. Almost nothing
/// here is either, so every tool says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Annotations {
    /// Changes nothing.
    pub read_only: bool,
    /// May remove or overwrite something, rather than only adding.
    ///
    /// Read as "content can be lost": a command that sets a field to a value you can
    /// read back first is not destructive, or every setter would be and the hint would
    /// stop carrying information.
    pub destructive: bool,
    /// Calling it twice with the same arguments leaves the document as one call did.
    pub idempotent: bool,
    /// Reaches something outside the document, such as the filesystem.
    pub open_world: bool,
}

impl Annotations {
    /// A question. Changes nothing, so the rest does not arise.
    pub const READ: Self = Self {
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    };

    /// Changes the document, adds rather than removes, and reaches nothing outside it.
    pub const ADDS: Self = Self {
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    };

    /// Changes the document in place: nothing is lost and doing it twice changes nothing
    /// the first did not.
    pub const SETS: Self = Self {
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    };

    /// Content can be lost.
    pub const REMOVES: Self = Self {
        read_only: false,
        destructive: true,
        idempotent: true,
        open_world: false,
    };

    pub const fn not_idempotent(mut self) -> Self {
        self.idempotent = false;
        self
    }

    pub const fn reaching_outside(mut self) -> Self {
        self.open_world = true;
        self
    }
}

/// One thing a caller can do, and everything it needs to decide whether to.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Tool {
    /// `area.verb_noun`, which is what makes a list of these readable in one glance.
    pub name: String,
    pub area: Area,
    /// A few words for a person reading a list.
    pub title: String,
    /// What it does, what it refuses and what it reaches. For the commands this is the
    /// doc comment above the variant, carried through by the schema.
    pub description: String,
    /// JSON Schema for the arguments.
    #[ts(type = "unknown")]
    pub input_schema: Value,
    pub annotations: Annotations,
    /// Where it may be offered.
    pub surfaces: Vec<Surface>,
    /// Whether it is offered unless someone says otherwise. Most tools are not: a long
    /// list is the usual way a caller gets worse rather than better, because every
    /// entry costs it attention on every turn.
    pub in_default_surface: bool,
}

impl Tool {
    /// Whether this tool may be offered to a caller of that kind at all, leaving the
    /// switches aside. What no switch can change.
    pub fn available_on(&self, surface: Surface) -> bool {
        self.surfaces.contains(&surface)
    }

    /// The name as a model provider will accept it.
    ///
    /// The catalogue names tools `area.verb`, which the Model Context Protocol allows
    /// and which is what makes a list of them read grouped. The function-calling APIs
    /// of the model providers are narrower: letters, digits, underscores and dashes,
    /// 64 at most. Only the dot is outside that, so only the dot changes. The way back
    /// is [`crate::find_by_wire`], a lookup rather than a substitution, because an
    /// underscore in the result could have come from either side of the dot.
    pub fn wire_name(&self) -> String {
        self.name.replace('.', "_")
    }
}
