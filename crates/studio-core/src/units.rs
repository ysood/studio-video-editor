//! The document's fixed point scalar, and nothing else.
//!
//! A leaf on purpose. `model`, `effect` and `color` all measure in thousandths, and
//! while the type lived in `model` the other two had to reach back up for it: a cycle
//! between the three modules that made none of them readable on its own. The quantity
//! is older than any of the types that use it, so it belongs below all of them.

/// A transform quantity in thousandths of its unit.
///
/// The document keeps no floats (`docs/schema.md`), so a transform is exact, comparable
/// and diffable: undo and dirty tracking compare whole documents, which float drift from
/// a dragged slider would make unreliable. It becomes a float only where it leaves the
/// document, the same treatment `Frame` gets. Thousandths throughout, so one divisor
/// reads every field.
pub type Milli = i32;

/// Thousandths in one unit: one pixel, one degree, or a factor of one.
pub const MILLI: Milli = 1000;

/// A thousandths value as the unit it counts. Only for tool boundaries.
pub fn units(value: Milli) -> f64 {
    f64::from(value) / f64::from(MILLI)
}
