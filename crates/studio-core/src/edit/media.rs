//! The bin: what is in it, and what each asset is.

use super::{invalid, not_found, EditError};
use crate::color_management::InputProfile;
use crate::ids::MediaId;
use crate::model::{MediaAsset, Project};

/// Add probed assets to the bin, answering with the id of each. An asset whose path is
/// already in the bin is skipped, and the id already there is the one reported, so a
/// caller that imports the same file twice is told where it is rather than refused.
pub(super) fn import(p: &mut Project, assets: &[MediaAsset]) -> Vec<MediaId> {
    let mut created = Vec::with_capacity(assets.len());
    for asset in assets {
        if let Some(existing) = p.media.iter().find(|m| m.path == asset.path) {
            created.push(existing.id);
            continue;
        }
        created.push(asset.id);
        p.media.push(asset.clone());
    }
    created
}

/// Name a smaller copy of a media file for the viewer to play in place of the original,
/// or with no path take it away. Changes nothing about what is exported.
pub(super) fn set_proxy(
    p: &mut Project,
    media_id: MediaId,
    path: Option<&str>,
) -> Result<(), EditError> {
    if let Some(path) = path {
        if !path.starts_with('/')
            || path.len() > crate::effect::MAX_PATH_LEN
            || path.chars().any(char::is_control)
        {
            return Err(invalid("a proxy is named by an absolute path"));
        }
    }
    let media = p
        .media
        .iter_mut()
        .find(|m| m.id == media_id)
        .ok_or_else(|| not_found("media", media_id))?;
    if path == Some(media.path.as_str()) {
        return Err(invalid("a file cannot be its own proxy"));
    }
    media.proxy = path.map(str::to_string);
    Ok(())
}

/// Record what an asset was shot in, when the file does not say or says it wrongly. It
/// converts nothing by itself: it is what a clip's first colour space transform is
/// filled in with when its nodes are set up.
pub(super) fn set_input_profile(
    p: &mut Project,
    media_id: MediaId,
    profile: Option<InputProfile>,
) -> Result<(), EditError> {
    let asset = p
        .media
        .iter_mut()
        .find(|asset| asset.id == media_id)
        .ok_or_else(|| not_found("media", media_id))?;
    let video = asset
        .video
        .as_mut()
        .ok_or_else(|| invalid("a source color profile requires a video or still image"))?;
    let mut color = video.color.unwrap_or_default();
    let was = crate::color_management::source_of(color.profile());
    color.input_override = profile;
    let now = crate::color_management::source_of(color.profile());
    video.color = (color != Default::default()).then_some(color);
    // A clip of this file that nobody has graded yet was laid in with transforms that
    // start where the file was then taken to have been shot. Being told otherwise is
    // usually a correction made just after import, so those two transforms follow it;
    // a chain anybody has touched is left exactly as it is.
    if was != now {
        for sequence in p.sequences.iter_mut() {
            let mut grades = false;
            for clip in sequence
                .tracks
                .iter_mut()
                .flat_map(|track| track.clips.iter_mut())
                .filter(|clip| clip.source.media_id() == Some(media_id))
            {
                if let Some(relaid) = crate::color::relaid(&clip.color_nodes, was, now) {
                    grades |= crate::color::needs_timeline_color(&relaid);
                    clip.color_nodes = relaid;
                }
            }
            // Log footage now converts, and a conversion is graded against the
            // sequence's timeline colour space, so the sequence has one from here on.
            if grades && sequence.timeline_color.is_none() {
                sequence.timeline_color = Some(crate::color_management::TimelineColor::default());
            }
        }
    }
    Ok(())
}

/// Take an asset out of the bin. Refused while any clip is using it: the clip would
/// have nothing to play.
pub(super) fn remove(p: &mut Project, media_id: MediaId) -> Result<(), EditError> {
    if p.media(media_id).is_none() {
        return Err(not_found("media", media_id));
    }
    if p.all_clips()
        .any(|(_, c)| c.source.media_id() == Some(media_id))
    {
        return Err(EditError::MediaInUse { media: media_id });
    }
    p.media.retain(|m| m.id != media_id);
    Ok(())
}
