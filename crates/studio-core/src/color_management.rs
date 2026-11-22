//! A source interpretation travels with the original media and is shared by its cuts.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A colour space in the sense a colour space transform uses the words: a set of
/// primaries, a gamut. Which curve the numbers are on is a `Gamma`, and the two are
/// never one choice. The list is short on purpose: what is shot (Sony), what is graded
/// in (DaVinci Wide Gamut) and what is delivered (Rec.709).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ColorSpace {
    /// Sony S-Gamut3.Cine.
    SGamut3Cine,
    /// Sony S-Gamut3.
    SGamut3,
    DaVinciWideGamut,
    Rec709,
}

/// The curve a picture's numbers are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Gamma {
    /// Sony S-Log3.
    SLog3,
    DaVinciIntermediate,
    /// Kodak's Cineon log, which film print LUTs expect.
    CineonFilmLog,
    /// Rec.709 video as macOS shows it, a gamma of 1.961: DaVinci Resolve's Rec.709-A.
    #[serde(rename = "rec709A")]
    #[ts(rename = "rec709A")]
    Rec709A,
    /// Rec.709 video for a reference display.
    Gamma24,
    /// Images and graphics.
    Srgb,
}

/// How a colour space transform fits a wide range of light into its output's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ToneMapping {
    /// The light is converted as it is; what the output cannot hold clips.
    #[default]
    None,
    /// Highlights roll off into the output's white along the curve DaVinci Resolve's
    /// default tone mapping was measured to follow. A match to a measurement, not
    /// Blackmagic's own code, which is not published.
    DaVinci,
}

/// The space a sequence is graded in. Nodes work on whatever numbers reach them; the
/// few tools that have to know what those numbers mean (exposure in stops, white
/// balance in kelvin) read it from here, as DaVinci Resolve's read its timeline colour
/// space. A sequence with one is graded with colour nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct TimelineColor {
    pub space: ColorSpace,
    pub gamma: Gamma,
}

impl Default for TimelineColor {
    fn default() -> Self {
        TimelineColor {
            space: ColorSpace::DaVinciWideGamut,
            gamma: Gamma::DaVinciIntermediate,
        }
    }
}

/// What a picture's numbers are: a colour space and the curve they are on. What a
/// colour space transform starts from, and what it leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Encoding {
    pub space: ColorSpace,
    pub gamma: Gamma,
}

impl From<TimelineColor> for Encoding {
    fn from(timeline: TimelineColor) -> Self {
        Encoding {
            space: timeline.space,
            gamma: timeline.gamma,
        }
    }
}

/// What everything is delivered as: Rec.709 as a Mac shows it, which is DaVinci
/// Resolve's Rec.709-A.
pub const DELIVERY: Encoding = Encoding {
    space: ColorSpace::Rec709,
    gamma: Gamma::Rec709A,
};

/// What a source was shot in, as the colour space and gamma a clip's first transform
/// starts from. A Sony log clip says so in its own file. Anything that says nothing (a
/// phone clip, a graphic) is taken as it will be delivered, so its transforms in and
/// out change nothing and it is graded where it already is.
///
/// Arri's Log C4 has no colour space here to name, so a clip marked as that is left
/// where it is rather than read as something it is not.
pub fn source_of(profile: Option<InputProfile>) -> Encoding {
    match profile {
        Some(InputProfile::SonySLog3SGamut3Cine) => Encoding {
            space: ColorSpace::SGamut3Cine,
            gamma: Gamma::SLog3,
        },
        Some(InputProfile::SonySLog3SGamut3) => Encoding {
            space: ColorSpace::SGamut3,
            gamma: Gamma::SLog3,
        },
        Some(InputProfile::FinishedRec709) => Encoding {
            space: ColorSpace::Rec709,
            gamma: Gamma::Gamma24,
        },
        Some(InputProfile::SrgbGraphic) => Encoding {
            space: ColorSpace::Rec709,
            gamma: Gamma::Srgb,
        },
        Some(InputProfile::ArriLogC4) | None => DELIVERY,
    }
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

/// What each file said, by path, size and modification time.
type CameraCache = std::collections::HashMap<
    (std::path::PathBuf, u64, std::time::SystemTime),
    Option<InputProfile>,
>;

/// What a camera says it recorded, from metadata it writes into its own files. Sony's
/// XAVC cameras write a NonRealTimeMeta XML document into each file with
/// `CaptureGammaEquation` and `CaptureColorPrimaries`, and leave the standard colour
/// tags empty, so this is the only place a Sony clip says it is S-Log3.
///
/// Cached by path, size and modification time: the file is read once, and a file
/// replaced in place is read again.
pub fn camera_profile(path: &std::path::Path) -> Option<InputProfile> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<CameraCache>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok()?);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = seen.get_or_insert_with(HashMap::new).get(&key) {
        return *found;
    }
    let found = read_camera_profile(path, meta.len());
    seen.get_or_insert_with(HashMap::new).insert(key, found);
    found
}

/// The XML sits near one end of the file: read a window at each end, never the whole.
fn read_camera_profile(path: &std::path::Path, size: u64) -> Option<InputProfile> {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 2 * 1024 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref().take(WINDOW).read_to_end(&mut bytes).ok()?;
    if size > WINDOW {
        file.seek(SeekFrom::Start(size.saturating_sub(WINDOW).max(WINDOW)))
            .ok()?;
        file.take(WINDOW).read_to_end(&mut bytes).ok()?;
    }
    sony_profile(&bytes)
}

/// The profile Sony's NonRealTimeMeta names, from the raw bytes around it. Only the
/// values Sony documents for S-Log3 are accepted; anything else is no answer.
pub(crate) fn sony_profile(bytes: &[u8]) -> Option<InputProfile> {
    let item = |name: &str| -> Option<String> {
        let needle = format!("name=\"{name}\" value=\"");
        let at = find(bytes, needle.as_bytes())? + needle.len();
        let rest = &bytes[at..bytes.len().min(at + 32)];
        let end = rest.iter().position(|&b| b == b'"')?;
        String::from_utf8(rest[..end].to_vec()).ok()
    };
    let gamma = item("CaptureGammaEquation")?;
    let primaries = item("CaptureColorPrimaries")?;
    match (gamma.as_str(), primaries.as_str()) {
        ("s-log3" | "s-log3-cine", "s-gamut3-cine") => Some(InputProfile::SonySLog3SGamut3Cine),
        ("s-log3" | "s-log3-cine", "s-gamut3") => Some(InputProfile::SonySLog3SGamut3),
        _ => None,
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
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
    /// What the camera wrote into the file, read once when the file was probed. A Sony
    /// clip names its log and gamut there and nowhere else, so this is read from the
    /// file's own bytes rather than from the standard tags, which Sony leaves empty.
    pub camera: Option<InputProfile>,
}

impl SourceColor {
    /// What the file is taken to have been shot in: what the editor was told, else what
    /// the camera wrote. It converts nothing by itself; it is where a clip's first
    /// colour space transform starts.
    pub fn profile(&self) -> Option<InputProfile> {
        self.input_override.or(self.camera)
    }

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

#[cfg(test)]
mod camera_tests {
    use super::*;

    #[test]
    fn sony_metadata_names_the_s_log3_pair_it_was_shot_in() {
        // As a ZV-E1 writes it into an XAVC HS file.
        let xml = br#"<Group name="CameraUnitMetadataSet">
            <Item name="CaptureGammaEquation" value="s-log3-cine"/>
            <Item name="CaptureColorPrimaries" value="s-gamut3-cine"/>
            <Item name="CodingEquations" value="rec709"/></Group>"#;
        assert_eq!(sony_profile(xml), Some(InputProfile::SonySLog3SGamut3Cine));
        let wide = br#"<Item name="CaptureGammaEquation" value="s-log3"/>
            <Item name="CaptureColorPrimaries" value="s-gamut3"/>"#;
        assert_eq!(sony_profile(wide), Some(InputProfile::SonySLog3SGamut3));
        // A picture profile that is not S-Log3 is no answer, not a guess.
        let cine = br#"<Item name="CaptureGammaEquation" value="s-cinetone"/>
            <Item name="CaptureColorPrimaries" value="s-gamut3-cine"/>"#;
        assert_eq!(sony_profile(cine), None);
        assert_eq!(sony_profile(b"no metadata here"), None);
    }
}
