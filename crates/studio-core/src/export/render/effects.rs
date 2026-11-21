//! Where each effect sits in a clip's chain, and what it adds there.
//!
//! One effect, one place. The chain used to name the effects in three matches a hundred
//! lines apart, and which match an arm sat in was the only record of when that effect
//! ran. The order is a type here, and every effect declares its slot in it, so a new
//! one does not compile until somebody has decided when it happens, and reading one
//! effect no longer means finding every match that mentions it.

use super::video::{draw_text, mask, to_rec709, tone_curve};
use crate::effect::{Effect, Tone};
use crate::model::units;
use std::path::Path;

/// The slots of a clip's video chain, in the order they run.
///
/// Finer grained than it looks as though it needs to be, because two effects in one
/// slot run in whichever order the clip lists them. Anything whose order against
/// another effect is part of what it means gets a slot of its own: a key has to cut
/// into the alpha channel before a matte takes more away, and lettering has to go on
/// after the key or it would be keyed out with the background.
///
/// The slots are a coarser reading of the order `EffectKind` already documents. A clip
/// keeps its effects sorted by kind and `validate` rejects any other order, so the two
/// orders have to agree, and a test below holds them to it. What the slots add is the
/// steps that are not effects at all: the retime, the fit, and the pixel format that
/// has to gain an alpha channel before anything can cut into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    /// To Rec. 709, first of all: every filter after this one is written for it.
    Space,
    /// Interlacing, before anything looks at a frame.
    Fields,
    /// Repairs to the picture as it was shot, before it is fitted to the frame.
    Clean,
    /// Colour and detail, on the fitted picture.
    Grade,
    /// Cutting a hole in the alpha channel, which exists by now.
    Key,
    /// Taking more away from the same alpha channel.
    Matte,
    /// Lettering, which turns and fades as part of the picture it is on.
    Marks,
    /// Not in the picture at all: the sound chain reads these for itself.
    Sound,
}

/// What the chain knows and an effect needs.
pub(crate) struct Context<'a> {
    /// A clip whose grade is baked into a table has been graded already, in scene
    /// light, the way a master is. Done again here it would be done twice.
    pub baked: bool,
    /// The height the picture is drawn at, which is what lettering sizes against.
    pub height: f64,
    /// The title font, looked up only for a clip that has lettering.
    pub font: Option<&'a Path>,
}

/// Where one effect belongs and what it adds there.
///
/// The one place an effect's name appears in the video chain.
pub(crate) fn staged(effect: &Effect, ctx: &Context<'_>) -> (Stage, Vec<String>) {
    match effect {
        Effect::ColorSpace { from } => (Stage::Space, to_rec709(*from)),
        Effect::Deinterlace => (Stage::Fields, vec!["yadif".into()]),
        Effect::Denoise { strength } => {
            let spatial = units(*strength) * 8.0;
            let temporal = spatial * 1.5;
            (
                Stage::Clean,
                vec![format!(
                    "hqdn3d={spatial:.3}:{:.3}:{temporal:.3}:{:.3}",
                    spatial * 0.75,
                    temporal * 0.75
                )],
            )
        }
        Effect::Stabilize => (Stage::Clean, vec!["deshake".into()]),
        Effect::Color {
            brightness,
            contrast,
            saturation,
            gamma,
        } => (
            Stage::Grade,
            if ctx.baked {
                Vec::new()
            } else {
                vec![format!(
                    "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                    units(*brightness),
                    units(*contrast),
                    units(*saturation),
                    units(*gamma)
                )]
            },
        ),
        Effect::Curves {
            shadows,
            midtones,
            highlights,
            red,
            green,
            blue,
        } => (
            Stage::Grade,
            if ctx.baked {
                Vec::new()
            } else {
                vec![tone_curve(
                    Tone {
                        shadows: *shadows,
                        midtones: *midtones,
                        highlights: *highlights,
                    },
                    [*red, *green, *blue],
                )]
            },
        ),
        // The path was checked when the effect was set: absolute, and free of every
        // character that would end the option or the filter.
        Effect::Lut { path } => (Stage::Grade, vec![format!("lut3d=file='{path}'")]),
        Effect::Blur { radius } => (
            Stage::Grade,
            vec![format!("gblur=sigma={:.3}", units(*radius))],
        ),
        Effect::Sharpen { amount } => (
            Stage::Grade,
            vec![format!("unsharp=5:5:{:.3}:5:5:0", units(*amount))],
        ),
        Effect::ChromaKey {
            color,
            similarity,
            blend,
        } => (
            Stage::Key,
            vec![format!(
                "chromakey=0x{:02X}{:02X}{:02X}:{:.3}:{:.3}",
                color.r,
                color.g,
                color.b,
                units(*similarity),
                units(*blend)
            )],
        ),
        Effect::Mask { .. } => (Stage::Matte, vec![mask(effect)]),
        Effect::Text { .. } => (Stage::Marks, vec![draw_text(effect, ctx.height, ctx.font)]),
        Effect::Pan { .. } | Effect::Loudness { .. } => (Stage::Sound, Vec::new()),
    }
}

/// Everything one stage adds, in the order the clip lists its effects.
pub(crate) fn at(stage: Stage, effects: &[Effect], ctx: &Context<'_>) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| {
            let (slot, filters) = staged(effect, ctx);
            (slot == stage).then_some(filters)
        })
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::{MaskShape, Rgb};

    fn ctx() -> Context<'static> {
        Context {
            baked: false,
            height: 1080.0,
            font: None,
        }
    }

    /// The table this module exists to hold. If an arm moves, this says so.
    #[test]
    fn every_effect_has_its_slot() {
        let cases = [
            (
                Effect::ColorSpace {
                    from: crate::effect::SourceSpace::Rec2020,
                },
                Stage::Space,
            ),
            (Effect::Deinterlace, Stage::Fields),
            (Effect::Stabilize, Stage::Clean),
            (Effect::Denoise { strength: 500 }, Stage::Clean),
            (Effect::Blur { radius: 500 }, Stage::Grade),
            (Effect::Sharpen { amount: 500 }, Stage::Grade),
            (
                Effect::Lut {
                    path: "/luts/a.cube".into(),
                },
                Stage::Grade,
            ),
            (
                Effect::ChromaKey {
                    color: Rgb { r: 0, g: 255, b: 0 },
                    similarity: 300,
                    blend: 100,
                },
                Stage::Key,
            ),
            (
                Effect::Mask {
                    shape: MaskShape::Rectangle,
                    x: 0,
                    y: 0,
                    width: 500,
                    height: 500,
                    feather: 0,
                    invert: false,
                    points: Vec::new(),
                },
                Stage::Matte,
            ),
            (
                Effect::Loudness {
                    target_lufs: -14_000,
                },
                Stage::Sound,
            ),
        ];
        for (effect, want) in cases {
            let (got, _) = staged(&effect, &ctx());
            assert_eq!(got, want, "{effect:?}");
        }
    }

    /// The document stores a clip's effects sorted by kind, and that order is the order
    /// they apply in. A stage that disagreed with it would render an effect out of the
    /// order the panel shows it in, which is exactly the kind of drift a new effect
    /// inserted in the enum could cause.
    #[test]
    fn the_slots_follow_the_order_effects_are_stored_in() {
        let every = [
            Effect::ColorSpace {
                from: crate::effect::SourceSpace::Rec2020,
            },
            Effect::Deinterlace,
            Effect::Denoise { strength: 500 },
            Effect::Stabilize,
            Effect::Color {
                brightness: 0,
                contrast: 1000,
                saturation: 1000,
                gamma: 1000,
            },
            Effect::Curves {
                shadows: 0,
                midtones: 0,
                highlights: 0,
                red: Tone::default(),
                green: Tone::default(),
                blue: Tone::default(),
            },
            Effect::Lut {
                path: "/luts/a.cube".into(),
            },
            Effect::Blur { radius: 500 },
            Effect::Sharpen { amount: 500 },
            Effect::ChromaKey {
                color: Rgb { r: 0, g: 255, b: 0 },
                similarity: 300,
                blend: 100,
            },
            Effect::Mask {
                shape: MaskShape::Rectangle,
                x: 0,
                y: 0,
                width: 500,
                height: 500,
                feather: 0,
                invert: false,
                points: Vec::new(),
            },
            Effect::Text {
                text: "a".into(),
                size: 80,
                color: Rgb {
                    r: 255,
                    g: 255,
                    b: 255,
                },
                x: 500,
                y: 880,
                plate: 0,
                font: None,
            },
            Effect::Pan { balance: 0 },
            Effect::Loudness {
                target_lufs: -14_000,
            },
        ];
        // Every kind, once, in the order the document keeps them.
        let kinds: Vec<_> = every.iter().map(Effect::kind).collect();
        let mut sorted = kinds.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(
            kinds, sorted,
            "the list itself is out of order or short a kind"
        );

        let stages: Vec<_> = every.iter().map(|e| staged(e, &ctx()).0).collect();
        for pair in stages.windows(2) {
            assert!(pair[0] <= pair[1], "{pair:?} runs out of order");
        }
    }

    /// A grade that is already in a table is not done twice.
    #[test]
    fn a_baked_grade_adds_nothing_here() {
        let effect = Effect::Color {
            brightness: 100,
            contrast: 1000,
            saturation: 1000,
            gamma: 1000,
        };
        let (stage, filters) = staged(&effect, &ctx());
        assert_eq!(stage, Stage::Grade);
        assert_eq!(filters.len(), 1);
        let (_, filters) = staged(
            &effect,
            &Context {
                baked: true,
                ..ctx()
            },
        );
        assert!(filters.is_empty());
    }
}
