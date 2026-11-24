//! Studio's core: the project document and everything that reads or changes it.
//!
//! The Tauri app, tests and future automation all go through this crate, so the
//! document has one definition and one set of rules.

pub mod analysis;
pub mod color;
pub mod color_management;
pub mod compositing;
pub mod edit;
pub mod effect;
pub mod export;
pub mod history;
pub mod ids;
pub mod model;
pub mod persist;
pub mod probe;
pub mod query;
pub mod scene;
pub mod scopes;
pub mod select;
pub mod time;
pub mod units;
pub mod validate;
pub mod white_balance;

// Public under the `testing` feature so the Tauri shell's tests can build the same
// fixtures instead of duplicating them.
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use edit::{apply, ClipEdge, EditCommand, EditError, EditReport, TrackChoice};
pub use effect::{Effect, EffectKind, Grade, MaskShape, Point, Rgb, SourceSpace, Tone};
pub use history::{Editor, HistoryState};
pub use ids::*;
pub use model::*;
pub use scene::{
    LightKind, NodeKeyframe, NodeKind, Scene, SceneNode, Transform3, Vec3, MAX_NODES,
    MAX_NODE_KEYFRAMES, MAX_SCRIPT_BYTES,
};
pub use time::{timecode, Frame, Micros, Rational};
pub use units::{units, Milli, MILLI};
pub use validate::ValidationError;
