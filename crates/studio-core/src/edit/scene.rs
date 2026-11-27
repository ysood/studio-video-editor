//! 3D scenes: adding one, naming it, and replacing what it is made of.

use super::guards::checked_name;
use super::{not_found, EditError};
use crate::effect::Rgb;
use crate::ids::SceneId;
use crate::model::Project;
use crate::scene::{Scene, SceneNode};

/// A new scene in the bin, starting as a cube, a camera and a sun. Answers with its id.
pub(super) fn add(p: &mut Project, name: &str) -> Result<SceneId, EditError> {
    let scene = Scene::new(checked_name(name)?);
    let id = scene.id;
    p.scenes.push(scene);
    Ok(id)
}

/// Take a scene out of the bin. Refused while any clip plays it: the clip would have
/// nothing to draw.
pub(super) fn remove(p: &mut Project, scene_id: SceneId) -> Result<(), EditError> {
    if p.scene(scene_id).is_none() {
        return Err(not_found("scene", scene_id));
    }
    if p.all_clips()
        .any(|(_, c)| c.source.scene_id() == Some(scene_id))
    {
        return Err(EditError::SceneInUse { scene: scene_id });
    }
    p.scenes.retain(|s| s.id != scene_id);
    Ok(())
}

pub(super) fn rename(p: &mut Project, scene_id: SceneId, name: &str) -> Result<(), EditError> {
    let name = checked_name(name)?;
    scene_mut(p, scene_id)?.name = name;
    Ok(())
}

/// Replace the whole node list. The names are tidied here as every other name is; the
/// rest of what a node may hold is validation's to refuse, so a bad list changes nothing.
pub(super) fn set_nodes(
    p: &mut Project,
    scene_id: SceneId,
    nodes: &[SceneNode],
) -> Result<(), EditError> {
    let mut nodes = nodes.to_vec();
    for node in &mut nodes {
        node.name = checked_name(&node.name)?;
    }
    scene_mut(p, scene_id)?.nodes = nodes;
    Ok(())
}

pub(super) fn set_script(
    p: &mut Project,
    scene_id: SceneId,
    script: &str,
) -> Result<(), EditError> {
    scene_mut(p, scene_id)?.script = script.to_string();
    Ok(())
}

pub(super) fn set_background(
    p: &mut Project,
    scene_id: SceneId,
    color: Option<Rgb>,
) -> Result<(), EditError> {
    scene_mut(p, scene_id)?.background = color;
    Ok(())
}

fn scene_mut(p: &mut Project, scene_id: SceneId) -> Result<&mut Scene, EditError> {
    p.scene_mut(scene_id)
        .ok_or_else(|| not_found("scene", scene_id))
}
