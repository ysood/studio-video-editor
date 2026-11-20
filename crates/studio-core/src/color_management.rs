//! A source interpretation travels with the original media and is shared by its cuts.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Identifies the complete rendering configuration. Changing transforms requires a new variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ManagedColor {
    /// OCIO Studio Config v4.0.0, ACES 2.0, Rec.709 SDR 100 nit output.
    Aces20Rec709V1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum InputProfile {
    FinishedRec709,
    SrgbGraphic,
    ArriLogC4,
    SonySLog3SGamut3,
    SonySLog3SGamut3Cine,
}

// FFmpeg can add identifiers between releases. Keep an unrecognised tag distinct from
// an absent one, so tagged HDR or unknown colourimetry never looks like detected SDR.
macro_rules! color_tag {
    ($name:ident { $($variant:ident => $ffmpeg:literal),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub enum $name { $($variant,)+ Other }

        impl $name {
            pub(crate) fn from_probe(value: Option<&str>) -> Option<Self> {
                match value? {
                    "unknown" | "unspecified" | "" => None,
                    $($ffmpeg => Some(Self::$variant),)+
                    _ => Some(Self::Other),
                }
            }
        }
    };
}

color_tag!(ColorPrimaries { Bt709 => "bt709", Bt2020 => "bt2020", P3D65 => "smpte432", Bt470Bg => "bt470bg", Smpte170M => "smpte170m" });
color_tag!(ColorTransfer { Bt709 => "bt709", Srgb => "iec61966-2-1", Pq => "smpte2084", Hlg => "arib-std-b67", Linear => "linear" });
color_tag!(ColorMatrix { Bt709 => "bt709", Bt2020Nc => "bt2020nc", Rgb => "gbr", Bt470Bg => "bt470bg", Smpte170M => "smpte170m" });
color_tag!(ColorRange { Full => "pc", Limited => "tv" });

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SourceColor {
    pub primaries: Option<ColorPrimaries>,
    pub transfer: Option<ColorTransfer>,
    pub matrix: Option<ColorMatrix>,
    pub range: Option<ColorRange>,
    pub input_override: Option<InputProfile>,
}

impl SourceColor {
    /// Standard tags can identify a display encoding. They cannot identify a camera log pair.
    pub fn detected(&self) -> Option<InputProfile> {
        match (self.primaries, self.transfer) {
            (Some(ColorPrimaries::Bt709), Some(ColorTransfer::Bt709)) => {
                Some(InputProfile::FinishedRec709)
            }
            (Some(ColorPrimaries::Bt709), Some(ColorTransfer::Srgb)) => {
                Some(InputProfile::SrgbGraphic)
            }
            _ => None,
        }
    }
}
