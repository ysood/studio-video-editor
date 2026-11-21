//! Sequences: adding one, taking one away, and what format it is in.

use super::guards::checked_name;
use super::{invalid, not_found, EditError};
use crate::color_management::TimelineColor;
use crate::ids::SequenceId;
use crate::model::{Project, Sequence, SequenceFormat};

/// A new empty sequence, which becomes the last in the bin. Answers with its id.
pub(super) fn add(
    p: &mut Project,
    name: &str,
    format: SequenceFormat,
) -> Result<SequenceId, EditError> {
    let sequence = Sequence::new(checked_name(name)?, format);
    let id = sequence.id;
    p.sequences.push(sequence);
    Ok(id)
}

/// Remove one sequence and everything on its timeline. The media it used stays in the
/// bin. Refused for the last one: a project always has a sequence.
pub(super) fn remove(p: &mut Project, sequence_id: SequenceId) -> Result<(), EditError> {
    if p.sequence(sequence_id).is_none() {
        return Err(not_found("sequence", sequence_id));
    }
    if p.sequences.len() == 1 {
        return Err(invalid("a project keeps at least one sequence"));
    }
    p.sequences.retain(|s| s.id != sequence_id);
    Ok(())
}

pub(super) fn rename(
    p: &mut Project,
    sequence_id: SequenceId,
    name: &str,
) -> Result<(), EditError> {
    let name = checked_name(name)?;
    let sequence = p
        .sequence_mut(sequence_id)
        .ok_or_else(|| not_found("sequence", sequence_id))?;
    sequence.name = name;
    Ok(())
}

/// The frame rate can change only while the sequence is empty, because every frame
/// count stored in it is relative to the rate.
pub(super) fn set_format(
    p: &mut Project,
    sequence_id: SequenceId,
    format: SequenceFormat,
) -> Result<(), EditError> {
    let sequence = p
        .sequence_mut(sequence_id)
        .ok_or_else(|| not_found("sequence", sequence_id))?;
    // Only this sequence's own clips matter: another sequence's frame counts are
    // measured against its own rate and are unaffected.
    if format.frame_rate != sequence.format.frame_rate && sequence.clips().next().is_some() {
        return Err(invalid(
            "frame rate can change only while the sequence is empty",
        ));
    }
    sequence.format = format;
    Ok(())
}

/// The colour space the sequence is graded in, which turns on colour nodes for its
/// clips. Nothing is converted for it: nodes work on the numbers that reach them.
pub(super) fn set_color(
    p: &mut Project,
    sequence_id: SequenceId,
    configuration: Option<TimelineColor>,
) -> Result<(), EditError> {
    p.sequence_mut(sequence_id)
        .ok_or_else(|| not_found("sequence", sequence_id))?
        .timeline_color = configuration;
    Ok(())
}
