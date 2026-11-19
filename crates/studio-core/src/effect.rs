//! What can be done to a clip's picture or sound beyond placing it.
//!
//! An effect is a small typed value on a clip. The renderer turns each into the FFmpeg
//! filter that does it; nothing here knows what a filter is.
//!
//! Three rules keep this simple enough to reason about.
//!
//! A clip has at most one effect of each kind. Two colour corrections on one clip are
//! one colour correction with different numbers, and allowing both would mean every
//! reader had to decide what the second one meant.
//!
//! The order they apply in is fixed, and is the order of [`EffectKind`]: clean the
//! picture up before grading it, grade before softening, key last. An order somebody
//! could rearrange is a second thing to get wrong, and the cases where the other order
//! is wanted are the cases for a proper node graph, which this is not.
//!
//! Every number is thousandths of its unit, for the reason the transform's are: the
//! document holds no floats, so two documents that look the same are equal.

use crate::model::{Milli, MILLI};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A colour, as a keyer needs one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Which effect, without its numbers. Also the order effects are applied in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EffectKind {
    Deinterlace,
    Denoise,
    Stabilize,
    Color,
    Lut,
    Blur,
    Sharpen,
    ChromaKey,
    Pan,
    Loudness,
}

impl EffectKind {
    /// Whether this is done to sound rather than to a picture. A clip takes only the
    /// effects of its own track's kind.
    pub fn is_audio(self) -> bool {
        matches!(self, EffectKind::Pan | EffectKind::Loudness)
    }

    /// The name serde writes, which is how a caller names the kind.
    pub fn name(self) -> &'static str {
        match self {
            EffectKind::Deinterlace => "deinterlace",
            EffectKind::Denoise => "denoise",
            EffectKind::Stabilize => "stabilize",
            EffectKind::Color => "color",
            EffectKind::Lut => "lut",
            EffectKind::Blur => "blur",
            EffectKind::Sharpen => "sharpen",
            EffectKind::ChromaKey => "chromaKey",
            EffectKind::Pan => "pan",
            EffectKind::Loudness => "loudness",
        }
    }
}

/// One effect and its settings.
///
/// Every number is a whole count of thousandths, never a fraction: 1000 is a factor of
/// one, one pixel, or one unit of whatever the field measures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[ts(export)]
pub enum Effect {
    /// Turns interlaced footage into whole frames.
    Deinterlace,
    /// Takes grain and sensor noise out of the picture.
    Denoise {
        /// 0 leaves the picture alone, 1000 is as strong as it goes.
        strength: Milli,
    },
    /// Steadies a handheld shot by counter-moving the picture.
    Stabilize,
    /// Brightness, contrast, saturation and gamma.
    Color {
        /// -1000 is black, 0 unchanged, 1000 white.
        brightness: Milli,
        /// 1000 is unchanged, 0 is flat grey, up to 3000.
        contrast: Milli,
        /// 1000 is unchanged, 0 is black and white, up to 3000.
        saturation: Milli,
        /// 1000 is unchanged, from 100 to 10000.
        gamma: Milli,
    },
    /// A colour lookup table, as a .cube file.
    Lut {
        /// Absolute path to a .cube or .3dl file.
        path: String,
    },
    /// Softens the picture.
    Blur {
        /// Spread in thousandths of a pixel, up to 100 pixels.
        radius: Milli,
    },
    /// Crispens edges.
    Sharpen {
        /// 0 leaves the picture alone, up to 5000.
        amount: Milli,
    },
    /// Makes one colour transparent, so the layers under the clip show through it.
    ChromaKey {
        /// The colour to remove.
        color: Rgb,
        /// How far from that colour still counts, 10 to 1000. Higher removes more.
        similarity: Milli,
        /// How soft the edge of what is removed is, 0 to 1000.
        blend: Milli,
    },
    /// Moves a sound between the left and right speakers.
    Pan {
        /// -1000 is all the way left, 0 centred, 1000 all the way right.
        balance: Milli,
    },
    /// Brings a sound to a standard loudness.
    Loudness {
        /// The target in thousandths of a LUFS, from -70000 to -5000. Streaming
        /// platforms ask for about -14000, broadcast for -23000.
        target_lufs: Milli,
    },
}

pub const MAX_BLUR: Milli = 100 * MILLI;
pub const MAX_SHARPEN: Milli = 5 * MILLI;
pub const MAX_GRADE: Milli = 3 * MILLI;
pub const MIN_GAMMA: Milli = MILLI / 10;
pub const MAX_GAMMA: Milli = 10 * MILLI;
pub const MIN_LUFS: Milli = -70 * MILLI;
pub const MAX_LUFS: Milli = -5 * MILLI;
pub const MAX_PATH_LEN: usize = 4096;

impl Effect {
    pub fn kind(&self) -> EffectKind {
        match self {
            Effect::Deinterlace => EffectKind::Deinterlace,
            Effect::Denoise { .. } => EffectKind::Denoise,
            Effect::Stabilize => EffectKind::Stabilize,
            Effect::Color { .. } => EffectKind::Color,
            Effect::Lut { .. } => EffectKind::Lut,
            Effect::Blur { .. } => EffectKind::Blur,
            Effect::Sharpen { .. } => EffectKind::Sharpen,
            Effect::ChromaKey { .. } => EffectKind::ChromaKey,
            Effect::Pan { .. } => EffectKind::Pan,
            Effect::Loudness { .. } => EffectKind::Loudness,
        }
    }

    /// The same effect with every number brought inside what a backend can do.
    ///
    /// Clamped rather than refused, as a transform is: a slider dragged to its end
    /// should land on the limit, not fail.
    pub fn clamped(self) -> Self {
        match self {
            Effect::Denoise { strength } => Effect::Denoise {
                strength: strength.clamp(0, MILLI),
            },
            Effect::Color {
                brightness,
                contrast,
                saturation,
                gamma,
            } => Effect::Color {
                brightness: brightness.clamp(-MILLI, MILLI),
                contrast: contrast.clamp(0, MAX_GRADE),
                saturation: saturation.clamp(0, MAX_GRADE),
                gamma: gamma.clamp(MIN_GAMMA, MAX_GAMMA),
            },
            Effect::Blur { radius } => Effect::Blur {
                radius: radius.clamp(0, MAX_BLUR),
            },
            Effect::Sharpen { amount } => Effect::Sharpen {
                amount: amount.clamp(0, MAX_SHARPEN),
            },
            Effect::ChromaKey {
                color,
                similarity,
                blend,
            } => Effect::ChromaKey {
                color,
                similarity: similarity.clamp(10, MILLI),
                blend: blend.clamp(0, MILLI),
            },
            Effect::Pan { balance } => Effect::Pan {
                balance: balance.clamp(-MILLI, MILLI),
            },
            Effect::Loudness { target_lufs } => Effect::Loudness {
                target_lufs: target_lufs.clamp(MIN_LUFS, MAX_LUFS),
            },
            other @ (Effect::Deinterlace | Effect::Stabilize | Effect::Lut { .. }) => other,
        }
    }

    /// Whether every number is inside what [`Effect::clamped`] would leave, and a path
    /// is one a renderer can be handed.
    pub fn is_valid(&self) -> bool {
        match self {
            Effect::Lut { path } => lut_path_ok(path),
            other => &other.clone().clamped() == other,
        }
    }

    /// Whether the effect changes nothing, and so need not be kept.
    pub fn is_neutral(&self) -> bool {
        match self {
            Effect::Denoise { strength } => *strength == 0,
            Effect::Color {
                brightness,
                contrast,
                saturation,
                gamma,
            } => *brightness == 0 && *contrast == MILLI && *saturation == MILLI && *gamma == MILLI,
            Effect::Blur { radius } => *radius == 0,
            Effect::Sharpen { amount } => *amount == 0,
            Effect::Pan { balance } => *balance == 0,
            _ => false,
        }
    }
}

/// A lookup table has to be named by an absolute path to a file of a kind FFmpeg's
/// `lut3d` reads. The path goes into a filter graph, where a few characters would end
/// the option early, so those are refused here rather than escaped and hoped about.
pub fn lut_path_ok(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.starts_with('/')
        && path.len() <= MAX_PATH_LEN
        && (lower.ends_with(".cube") || lower.ends_with(".3dl"))
        && !path.contains(['\'', ':', ',', ';', '[', ']', '\\', '\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_ordered_the_way_effects_apply() {
        // Clean up, then grade, then soften, then key: keying a picture that has not
        // been denoised keys its noise, and blurring after the key softens the matte.
        let mut kinds = vec![
            EffectKind::ChromaKey,
            EffectKind::Blur,
            EffectKind::Color,
            EffectKind::Denoise,
            EffectKind::Deinterlace,
        ];
        kinds.sort();
        assert_eq!(
            kinds,
            vec![
                EffectKind::Deinterlace,
                EffectKind::Denoise,
                EffectKind::Color,
                EffectKind::Blur,
                EffectKind::ChromaKey,
            ]
        );
    }

    #[test]
    fn clamping_lands_on_the_limit_and_leaves_what_is_inside_alone() {
        let wild = Effect::Color {
            brightness: 9000,
            contrast: -5,
            saturation: 99_000,
            gamma: 0,
        };
        assert_eq!(
            wild.clone().clamped(),
            Effect::Color {
                brightness: MILLI,
                contrast: 0,
                saturation: MAX_GRADE,
                gamma: MIN_GAMMA,
            }
        );
        let fine = Effect::Blur { radius: 2500 };
        assert_eq!(fine.clone().clamped(), fine);
        assert!(fine.is_valid());
        assert!(!wild.is_valid());
    }

    #[test]
    fn an_effect_that_changes_nothing_says_so() {
        assert!(Effect::Blur { radius: 0 }.is_neutral());
        assert!(Effect::Color {
            brightness: 0,
            contrast: MILLI,
            saturation: MILLI,
            gamma: MILLI
        }
        .is_neutral());
        assert!(!Effect::Deinterlace.is_neutral());
        assert!(!Effect::Blur { radius: 1 }.is_neutral());
    }

    #[test]
    fn a_lut_path_has_to_be_absolute_of_a_known_kind_and_safe_in_a_filter() {
        assert!(lut_path_ok("/luts/Film Look.cube"));
        assert!(lut_path_ok("/luts/a.3DL"));
        assert!(!lut_path_ok("luts/a.cube"), "relative");
        assert!(!lut_path_ok("/luts/a.png"), "not a lookup table");
        assert!(!lut_path_ok("/luts/a'b.cube"), "would end the quoting");
        assert!(!lut_path_ok("/luts/a:b.cube"), "would end the option");
        assert!(!lut_path_ok("/luts/a,b.cube"), "would end the filter");
    }

    #[test]
    fn a_kind_is_named_the_way_it_is_written() {
        for kind in [
            EffectKind::ChromaKey,
            EffectKind::Color,
            EffectKind::Loudness,
        ] {
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.name())
            );
        }
    }
}
