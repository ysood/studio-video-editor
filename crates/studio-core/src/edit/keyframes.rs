//! A clip's transform over time.
//!
//! Its own module because a keyframe is where two of the document's ideas meet: the
//! transform, which a clip otherwise has one of, and the grade, which is otherwise an
//! effect. The first colour a keyframe is given moves the grade off the effect list and
//! onto the keyframes, and the last keyframe removed moves it back, and both of those
//! are easy to get wrong somewhere that is also doing something else.

use super::clip::TransformPatch;
use super::guards::{ensure_clips_unlocked, ensure_kind, for_each_clip_mut};
use super::{invalid, EditError};
use crate::effect::{Effect, EffectKind, Grade};
use crate::ids::ClipId;
use crate::model::{Ease, Keyframe, Project, TrackKind, MAX_KEYFRAMES};
use crate::time::Frame;

/// Set a keyframe at `frame`, which must be a frame the clip is showing.
///
/// Anything the patch leaves out keeps the value the clip already has at that frame, so
/// dragging one handle does not flatten the rest of the transform.
pub(super) fn set(
    p: &mut Project,
    clip_id: ClipId,
    frame: Frame,
    patch: TransformPatch,
    ease: Option<Ease>,
    color: Option<Grade>,
) -> Result<(), EditError> {
    let ids = [clip_id];
    ensure_kind(p, &ids, TrackKind::Video)?;
    ensure_clips_unlocked(p, &ids)?;
    let (_, clip) = p.find_clip(clip_id).expect("checked above");
    if !(clip.start..clip.end()).contains(&frame) {
        return Err(invalid(
            "that frame is not inside the clip; a keyframe is set at a frame the clip is showing",
        ));
    }
    let at = frame - clip.start;
    let transform = patch.onto(clip.transform_at(at));
    let was = clip.keyframes.iter().find(|k| k.at == at).map(|k| k.ease);
    let exists = was.is_some();
    let ease = ease.or(was).unwrap_or_default();
    if !exists && clip.keyframes.len() >= MAX_KEYFRAMES {
        return Err(invalid("a clip has at most 32 keyframes"));
    }
    let color = color.map(Grade::clamped);
    for_each_clip_mut(p, &ids, |c| {
        // The first colour a keyframe is given turns the clip's colour from an effect
        // into something its keyframes say. Every keyframe starts from the colour the
        // clip had, so that only the one being set moves.
        let keyed = c.keyframes.first().is_some_and(|k| k.color.is_some());
        if color.is_some() && !keyed {
            let had = match c.effect(EffectKind::Color) {
                Some(Effect::Color {
                    brightness,
                    contrast,
                    saturation,
                    gamma,
                }) => Grade {
                    brightness: *brightness,
                    contrast: *contrast,
                    saturation: *saturation,
                    gamma: *gamma,
                },
                _ => Grade::NEUTRAL,
            };
            for key in &mut c.keyframes {
                key.color = Some(had);
            }
            c.effects.retain(|e| e.kind() != EffectKind::Color);
            c.keyframes.retain(|k| k.at != at);
            c.keyframes.push(Keyframe {
                at,
                transform,
                ease,
                color,
            });
        } else {
            // Otherwise what the clip already has there, coloured or not.
            let here = color.or_else(|| c.color_at(at));
            c.keyframes.retain(|k| k.at != at);
            c.keyframes.push(Keyframe {
                at,
                transform,
                ease,
                color: here,
            });
        }
        c.keyframes.sort_by_key(|k| k.at);
    });
    Ok(())
}

/// Remove the keyframe at `frame`, or with no frame all of them.
///
/// Where the clip starts is where it stays when the last one goes, and the colour it
/// started with is its colour again, as an effect.
pub(super) fn remove(
    p: &mut Project,
    clip_id: ClipId,
    frame: Option<Frame>,
) -> Result<(), EditError> {
    let ids = [clip_id];
    ensure_kind(p, &ids, TrackKind::Video)?;
    ensure_clips_unlocked(p, &ids)?;
    let (_, clip) = p.find_clip(clip_id).expect("checked above");
    // Checked, because a caller can name any frame at all, and one far enough off
    // would otherwise overflow before it was found to match nothing.
    let at = match frame {
        None => None,
        Some(frame) => Some(
            frame
                .checked_sub(clip.start)
                .filter(|at| clip.keyframes.iter().any(|k| k.at == *at))
                .ok_or_else(|| invalid("the clip has no keyframe at that frame"))?,
        ),
    };
    for_each_clip_mut(p, &ids, |c| {
        c.transform = c.transform_at(0);
        let colour = c.color_at(0);
        c.keyframes.retain(|k| at.is_some_and(|at| k.at != at));
        if let (true, Some(grade)) = (c.keyframes.is_empty(), colour) {
            let effect = grade.as_effect();
            if !effect.is_neutral() {
                c.effects.push(effect);
                c.effects.sort_by_key(Effect::kind);
            }
        }
    });
    Ok(())
}
