//! Saying so when an edit did not do quite what was asked.
//!
//! Several commands bring a value inside its range rather than refuse it, because a
//! slider dragged to its end should land on the limit and not fail. That is right for a
//! hand on a slider, which can see where it landed. A caller that sent a number cannot,
//! and one that asked for 99 dB and got 24 goes on believing it has 99.
//!
//! So after an edit this compares what was asked for with what the document now holds,
//! and says where they differ, in a sentence. It is said in the answer rather than made
//! a refusal: the edit happened, and is usually what was meant.

use studio_core::edit::EditCommand;
use studio_core::effect::Effect;
use studio_core::ids::ClipId;
use studio_core::model::{units, Clip, Project};
use studio_core::select;

fn name(project: &Project, id: ClipId) -> String {
    project
        .sequence_of_clip(id)
        .and_then(|sequence| select::clip_address(sequence, id))
        .unwrap_or_else(|| id.to_string())
}

fn clip(project: &Project, id: ClipId) -> Option<&Clip> {
    project.find_clip(id).map(|(_, clip)| clip)
}

/// What a caller should know about how `command` landed, if anything.
pub fn notes(before: &Project, after: &Project, command: &EditCommand) -> Vec<String> {
    let mut out = Vec::new();
    match command {
        EditCommand::SetClipsSpeed { clip_ids, speed } => {
            for id in clip_ids {
                let (Some(was), Some(now)) = (clip(before, *id), clip(after, *id)) else {
                    continue;
                };
                if now.speed != *speed {
                    out.push(format!(
                        "{}: speed was limited to {}, the nearest allowed",
                        name(after, *id),
                        now.speed
                    ));
                }
                // Slower means longer, and a clip that would have grown into the one
                // after it stops there instead and shows less of its media.
                if now.source_duration() < was.source_duration() {
                    out.push(format!(
                        "{}: there was no room to grow past the next clip, so it now ends at \
                         frame {} and shows less of its media than before",
                        name(after, *id),
                        now.end()
                    ));
                }
            }
        }
        EditCommand::SetClipsGain { clip_ids, gain } => {
            for id in clip_ids {
                if let Some(now) = clip(after, *id).filter(|c| c.gain != *gain) {
                    out.push(format!(
                        "{}: gain was limited to {} ({} dB), the nearest allowed",
                        name(after, *id),
                        now.gain,
                        units(now.gain)
                    ));
                }
            }
        }
        EditCommand::SetClipsFade {
            clip_ids,
            fade_in,
            fade_out,
        } => {
            for id in clip_ids {
                let Some(now) = clip(after, *id) else {
                    continue;
                };
                let shortened = fade_in.is_some_and(|f| now.fade_in < f)
                    || fade_out.is_some_and(|f| now.fade_out < f);
                if shortened {
                    out.push(format!(
                        "{}: the fades were shortened to fit a clip {} frames long (in {}, out {})",
                        name(after, *id),
                        now.duration,
                        now.fade_in,
                        now.fade_out
                    ));
                }
            }
        }
        EditCommand::SetClipsEffect { clip_ids, effect } => {
            let kind = effect.kind();
            for id in clip_ids {
                let Some(now) = clip(after, *id) else {
                    continue;
                };
                match now.effect(kind) {
                    None => out.push(format!(
                        "{}: those settings change nothing, so no {} effect is kept on the clip",
                        name(after, *id),
                        kind.name()
                    )),
                    Some(stored) if stored != effect => out.push(format!(
                        "{}: some {} settings were limited to their range; it is now {}",
                        name(after, *id),
                        kind.name(),
                        described(stored)
                    )),
                    Some(_) => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn described(effect: &Effect) -> String {
    serde_json::to_string(effect).unwrap_or_default()
}
