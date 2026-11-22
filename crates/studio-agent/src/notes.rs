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
use studio_core::model::{units, Clip, Offset, Project, Scale, Transform};
use studio_core::select;
use studio_core::Milli;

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
        EditCommand::SetClipsRamp { clip_ids, ramp } => {
            for id in clip_ids {
                if let Some(now) = clip(after, *id).filter(|c| c.ramp != *ramp) {
                    out.push(format!(
                        "{}: the ramp was limited to {}, the nearest allowed",
                        name(after, *id),
                        now.ramp
                    ));
                }
            }
        }
        EditCommand::SetClipsTransition {
            clip_ids,
            frames,
            align,
            ..
        } => {
            for id in clip_ids {
                let Some(now) = clip(after, *id) else {
                    continue;
                };
                if *frames > 0 && now.fade_in < *frames {
                    out.push(format!(
                        "{}: the transition was shortened to {} frames to fit the clip",
                        name(after, *id),
                        now.fade_in
                    ));
                }
                // Asked for one place against the cut and given another is worth a
                // line: the cut is where the caller thinks it is only if they are told.
                let got = now.transition_in.map(|t| t.align(now.fade_in));
                if let (Some(asked), Some(got)) = (align, got) {
                    if *asked != got {
                        out.push(format!(
                            "{}: the transition sits at the {} of the cut, where there is media for it",
                            name(after, *id),
                            match got {
                                studio_core::TransitionAlign::Start => "start",
                                studio_core::TransitionAlign::Center => "centre",
                                studio_core::TransitionAlign::End => "end",
                            }
                        ));
                    }
                }
            }
        }
        EditCommand::SetClipsTransform {
            clip_ids,
            position,
            scale,
            rotation,
            anchor,
            opacity,
        } => {
            let asked = Asked {
                position: *position,
                scale: *scale,
                rotation: *rotation,
                anchor: *anchor,
                opacity: *opacity,
            };
            for id in clip_ids {
                if let Some(now) = clip(after, *id) {
                    out.extend(asked.differs(&now.transform, &name(after, *id)));
                }
            }
        }
        EditCommand::SetClipKeyframe {
            clip_id,
            frame,
            position,
            scale,
            rotation,
            anchor,
            opacity,
            ..
        } => {
            let asked = Asked {
                position: *position,
                scale: *scale,
                rotation: *rotation,
                anchor: *anchor,
                opacity: *opacity,
            };
            if let Some(now) = clip(after, *clip_id) {
                let at = *frame - now.start;
                if let Some(key) = now.keyframes.iter().find(|k| k.at == at) {
                    out.extend(asked.differs(&key.transform, &name(after, *clip_id)));
                }
            }
        }
        _ => {}
    }
    out
}

/// The parts of a transform a caller named, to be held against what was stored.
struct Asked {
    position: Option<Offset>,
    scale: Option<Scale>,
    rotation: Option<Milli>,
    anchor: Option<Offset>,
    opacity: Option<Milli>,
}

impl Asked {
    /// One sentence for each part that did not land as written.
    fn differs(&self, stored: &Transform, clip: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut say = |part: &str, now: String| {
            out.push(format!(
                "{clip}: {part} was brought inside its range; it is now {now}"
            ));
        };
        if self.position.is_some_and(|p| p != stored.position) {
            say(
                "position",
                format!("{}, {}", stored.position.x, stored.position.y),
            );
        }
        if self.scale.is_some_and(|s| s != stored.scale) {
            say("scale", format!("{}, {}", stored.scale.x, stored.scale.y));
        }
        if self.rotation.is_some_and(|r| r != stored.rotation) {
            say("rotation", stored.rotation.to_string());
        }
        if self.anchor.is_some_and(|a| a != stored.anchor) {
            say(
                "anchor",
                format!("{}, {}", stored.anchor.x, stored.anchor.y),
            );
        }
        if self.opacity.is_some_and(|o| o != stored.opacity) {
            say("opacity", stored.opacity.to_string());
        }
        out
    }
}

fn described(effect: &Effect) -> String {
    serde_json::to_string(effect).unwrap_or_default()
}
