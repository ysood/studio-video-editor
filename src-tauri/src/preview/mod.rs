//! The picture on screen, as something the rest of the shell can drive.
//!
//! ADR-0003 chose an AVFoundation composition for the preview and said the viewer would
//! sit behind a trait so another backend could be added without touching the UI. It did
//! not: every command that moved the picture branched on the platform itself, twice, so
//! what a preview can be asked to do was spread across eleven pairs of `cfg` and the
//! answer for every other platform was written out eleven times.
//!
//! This is that trait. It takes the same shape as `studio_agent::Host`, for the same
//! reason: every method has a default that declines, so an engine implements what it
//! can do and says nothing about the rest, and a build with no engine at all is a build
//! where the picture does not move rather than one that does not compile.
//!
//! What crosses this line is plain data. `composition` turns a sequence into segments,
//! which is the document's business rather than an engine's, and the types an engine
//! answers with are here rather than inside one.

pub mod composition;

#[cfg(target_os = "macos")]
mod avf;

pub use composition::{segments, Canvas, Overlay, Pointer, PointerPhase, Segment};

/// A frame read back off the player, for the scopes.
///
/// Only an engine can produce one, so off macOS this is a type nothing returns.
#[cfg(target_os = "macos")]
pub use crate::viewer::PlayerFrame;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, WebviewWindow};

/// Request numbering, for the two things that are laid over the picture after work that
/// takes a moment: a rendered still, and a colour table.
///
/// Both are asked for while the playhead may still be moving, and by the time one is
/// ready the answer can be for a frame nobody is looking at any more. Numbering the
/// requests is the only way to tell, and it is kept here rather than in the engine
/// because the caller is the one that knows a new request has been made, while only the
/// engine knows when it finally reaches the surface.
pub struct Newest(AtomicU64);

impl Newest {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    /// Number a new request, which becomes the newest.
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Note a request numbered elsewhere, for a caller that was handed a token by the
    /// window, which numbers its own so that it can drop its own stale answers too.
    pub fn note(&self, token: u64) {
        self.0.fetch_max(token, Ordering::SeqCst);
    }

    /// Whether this request is still the newest, and so still worth showing.
    pub fn is(&self, token: u64) -> bool {
        self.0.load(Ordering::SeqCst) == token
    }
}

static STILLS: Newest = Newest::new();
static TABLES: Newest = Newest::new();

/// The stills laid over the picture while the playhead rests.
pub fn stills() -> &'static Newest {
    &STILLS
}

/// The colour tables the picture is shown through.
pub fn tables() -> &'static Newest {
    &TABLES
}

/// Where the picture goes in the window, in CSS pixels with a top left origin, straight
/// from `getBoundingClientRect`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What the preview should be showing.
///
/// Derived from the document, never a source of truth: it is rebuilt after any edit
/// that changes what plays. A review file stands in for the whole composition when one
/// has been rendered, because what is being looked at then is the render.
pub struct Shown {
    pub segments: Vec<Segment>,
    pub canvas: Canvas,
    pub at_us: i64,
    /// A rendered file to play instead of the composition.
    pub review: Option<PathBuf>,
}

/// A colour table for the picture to be shown through: a file, or values being dragged.
///
/// A draft is the one being made while a grade is dragged, which is why it arrives as
/// numbers rather than a path: writing a file per frame of a drag would be slower than
/// the drag.
#[derive(Debug, Clone, PartialEq)]
pub enum Table {
    File(Option<PathBuf>),
    Draft { size: usize, values: Vec<f32> },
}

/// What a preview engine can be asked to do.
///
/// Every method has a default that does nothing, or answers that it has nothing, so a
/// platform without an engine is a platform where the picture does not move. Each one
/// takes the window because that is what identifies the surface; nothing here keeps
/// state of its own that the caller has to thread through.
pub trait Preview {
    /// Position the surface over the viewer's matte (ADR-0003).
    fn set_rect(&self, _window: &WebviewWindow, _rect: Rect) {}

    /// Hide the surface while the web layer draws over the picture, because the surface
    /// would otherwise cover it (ADR-0003).
    fn set_hidden(&self, _window: &WebviewWindow, _hidden: bool) {}

    fn play(&self, _window: &WebviewWindow) {}
    fn pause(&self, _window: &WebviewWindow) {}

    /// Seek to an instant of the composition. Microseconds, because the surface should
    /// not have to know the sequence rate.
    fn seek(&self, _window: &WebviewWindow, _micros: i64) {}

    /// Rebuild the composition and show it.
    ///
    /// `app` is for the events the engine raises once it owns the clock: the player's
    /// time, and the mouse over the picture, neither of which the webview can see for
    /// itself (ADR-0006).
    fn show(&self, _window: &WebviewWindow, _app: &AppHandle, _shown: Shown) {}

    /// Draw the handles' box over the picture, or take it away.
    fn set_overlay(&self, _window: &WebviewWindow, _overlay: Option<Overlay>) {}

    /// Lay a still over the picture, or take it away. `token` numbers the request: an
    /// engine drops one that is no longer the newest by the time it reaches its surface.
    fn set_still(&self, _window: &WebviewWindow, _token: u64, _path: Option<String>) {}

    /// Show the picture through a colour table. `asked` numbers the request, as
    /// `set_still`'s token does.
    fn set_table(&self, _window: &WebviewWindow, _asked: u64, _table: Table) {}

    /// The frame the player is showing, read back small, for the scopes. None before
    /// the player has a frame, and on a platform whose engine cannot read one back.
    #[cfg(target_os = "macos")]
    fn frame(&self, _window: &WebviewWindow) -> Option<PlayerFrame> {
        None
    }

    /// The font families a title can be set in: what is installed on this machine.
    fn font_families(&self, _app: &AppHandle) -> Vec<String> {
        Vec::new()
    }
}

/// An engine that can do none of it, for a platform that has none yet.
///
/// Not a failure: the window, the timeline and every edit work without a preview. What
/// does not happen is the picture moving, which is what ADR-0003 says about Windows and
/// Linux until a second backend exists.
pub struct NoPreview;

/// Every method of the trait declines by default, so declining all of them is this.
impl Preview for NoPreview {}

/// The engine this build has.
///
/// `STUDIO_NO_PREVIEW` takes the surface out of the way, which is how the engine every
/// other platform uses gets compiled and run on the one platform that has another. A
/// seam nobody ever stands on is a seam that has quietly stopped fitting.
pub fn engine() -> &'static dyn Preview {
    #[cfg(target_os = "macos")]
    {
        if std::env::var_os("STUDIO_NO_PREVIEW").is_none() {
            return &avf::Avf;
        }
    }
    &NoPreview
}
