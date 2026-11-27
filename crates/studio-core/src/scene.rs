//! The 3D scene a project owns (ADR-0011): a list of nodes and a script.
//!
//! A scene has no length and no media. A clip plays it through `ClipSource::Scene`, and
//! frame `n` of the scene is source frame `n` of that clip. Everything here is integers
//! for the reason the rest of the document's numbers are: undo compares whole projects.
//! A new kind of node is a new `NodeKind` variant, a rule for it in `validate.rs`, and a
//! schema version.

use crate::effect::Rgb;
use crate::ids::{NodeId, SceneId};
use crate::model::between;
use crate::time::Frame;
use crate::units::{Milli, MILLI};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

pub mod bake;
pub mod script;

#[cfg(feature = "schema")]
fn without_default(schema: &mut schemars::Schema) {
    schema.remove("default");
}

/// More nodes than anybody builds by hand, and few enough that a scene stays cheap to
/// build, bake and send to an agent.
pub const MAX_NODES: usize = 512;
/// The script is code that runs in a sandbox; the bound keeps a project file and an
/// agent's reply from carrying a program of any size.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;
/// Keyframes on one node.
pub const MAX_NODE_KEYFRAMES: usize = 1024;
/// A camera's vertical field of view, in thousandths of a degree.
pub const MIN_FOV: Milli = MILLI;
pub const MAX_FOV: Milli = 179 * MILLI;
/// A light's strength, in thousandths of a unit.
pub const MAX_INTENSITY: Milli = 100 * MILLI;

/// A point or a direction in three dimensions, in thousandths of a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Vec3 {
    pub x: Milli,
    pub y: Milli,
    pub z: Milli,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 { x: 0, y: 0, z: 0 };
    pub const ONE: Vec3 = Vec3 {
        x: MILLI,
        y: MILLI,
        z: MILLI,
    };

    fn has_zero(self) -> bool {
        [self.x, self.y, self.z].contains(&0)
    }

    fn toward(self, to: Vec3, done: i128, of: i128) -> Vec3 {
        let mix = |a, b| between(a, b, done, of);
        Vec3 {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            z: mix(self.z, to.z),
        }
    }
}

/// Where a node is, how it is turned and how large it is.
///
/// Position in thousandths of a unit, rotation in thousandths of a degree as XYZ Euler
/// angles (three.js's own convention), scale in thousandths of a factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Transform3 {
    pub position: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Transform3 {
    /// At the origin, not turned, at full size.
    pub const IDENTITY: Transform3 = Transform3 {
        position: Vec3::ZERO,
        rotation: Vec3::ZERO,
        scale: Vec3::ONE,
    };

    /// Part of the way from this transform to `to`, every number moved the same share
    /// of its own distance. Rotation goes the way the numbers say, as a clip's does.
    pub fn toward(self, to: Transform3, done: i128, of: i128) -> Transform3 {
        Transform3 {
            position: self.position.toward(to.position, done, of),
            rotation: self.rotation.toward(to.rotation, done, of),
            scale: self.scale.toward(to.scale, done, of),
        }
    }
}

impl Default for Transform3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// What a light is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LightKind {
    /// Parallel rays from far away, shining along the node's own -Z axis.
    Sun,
    /// Rays from the node's position in every direction.
    Point,
}

/// What a node is. The primitives are the shapes three.js builds without a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[ts(export)]
pub enum NodeKind {
    Cube,
    Sphere,
    Plane,
    Cylinder,
    Cone,
    Torus,
    /// Nothing to draw: a place for the script to hang things from or aim at.
    Empty,
    Camera {
        /// Vertical field of view, in thousandths of a degree.
        fov: Milli,
    },
    Light {
        light: LightKind,
        /// Strength in thousandths of a unit, from 0 to 100 units.
        intensity: Milli,
    },
}

/// The transform a node has at one frame of the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct NodeKeyframe {
    /// A frame of the scene.
    #[ts(type = "number")]
    pub at: Frame,
    pub transform: Transform3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SceneNode {
    /// Left out for a new node, which is given one.
    // The default is a fresh uuid, which would otherwise be written into the schema and
    // change it on every run.
    #[serde(default = "NodeId::new")]
    #[cfg_attr(feature = "schema", schemars(transform = without_default))]
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    /// A hidden node is not drawn, and a hidden light does not light.
    pub visible: bool,
    /// Where the node is when it has no keyframes.
    pub transform: Transform3,
    pub color: Rgb,
    /// The transform at chosen frames of the scene, sorted by `at`, one to a frame.
    /// Linear between two, held before the first and after the last. Empty for a node
    /// that sits still, which is most of them.
    pub keyframes: Vec<NodeKeyframe>,
}

impl SceneNode {
    /// A node at rest with the neutral grey a new primitive is drawn in.
    pub fn new(name: impl Into<String>, kind: NodeKind, transform: Transform3) -> Self {
        Self {
            id: NodeId::new(),
            name: name.into(),
            kind,
            visible: true,
            transform,
            color: Rgb {
                r: 204,
                g: 204,
                b: 204,
            },
            keyframes: Vec::new(),
        }
    }

    /// The first rule the node breaks, in words. What each kind may hold is decided
    /// here, so a new `NodeKind` adds its arm and nothing else.
    fn check(&self) -> Result<(), &'static str> {
        if self.transform.scale.has_zero() {
            return Err("a scale of zero has no size");
        }
        match self.kind {
            NodeKind::Camera { fov } if !(MIN_FOV..=MAX_FOV).contains(&fov) => {
                return Err("field of view must be 1 to 179 degrees");
            }
            NodeKind::Light { intensity, .. } if !(0..=MAX_INTENSITY).contains(&intensity) => {
                return Err("light intensity must be 0 to 100");
            }
            _ => {}
        }
        self.check_keyframes()
    }

    fn check_keyframes(&self) -> Result<(), &'static str> {
        let keys = &self.keyframes;
        if keys.len() > MAX_NODE_KEYFRAMES {
            return Err("too many keyframes on a node");
        }
        if keys
            .iter()
            .any(|k| k.at < 0 || k.transform.scale.has_zero())
        {
            return Err("a keyframe is before the scene starts or has a scale of zero");
        }
        if !keys.windows(2).all(|pair| pair[0].at < pair[1].at) {
            return Err("keyframes must be in order, one to a frame");
        }
        Ok(())
    }

    /// The transform at `frame`. This is the reference the TypeScript runtime mirrors,
    /// so the rounding (to the nearest thousandth, halves away from zero) is part of
    /// the contract.
    pub fn transform_at(&self, frame: Frame) -> Transform3 {
        let keys = &self.keyframes;
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return self.transform;
        };
        if frame <= first.at {
            return first.transform;
        }
        if frame >= last.at {
            return last.transform;
        }
        let next = keys.partition_point(|k| k.at <= frame);
        let (a, b) = (keys[next - 1], keys[next]);
        a.transform.toward(
            b.transform,
            i128::from(frame - a.at),
            i128::from(b.at - a.at),
        )
    }
}

/// A scene: what to draw, and code that may add to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Scene {
    pub id: SceneId,
    pub name: String,
    /// Flat, in the order the workspace lists them. Ids are unique within the scene.
    pub nodes: Vec<SceneNode>,
    /// three.js code that runs after the nodes are built and may return a function
    /// called once per frame. Empty for a scene that is only its nodes.
    pub script: String,
    /// The colour drawn behind everything, which makes the layer opaque. `None` is the
    /// usual case: nothing is drawn there, and what is under the clip on the timeline
    /// shows through.
    pub background: Option<Rgb>,
}

/// Where a new scene's camera stands, in thousandths of a unit.
const CAMERA_POSITION: Vec3 = Vec3 {
    x: 4 * MILLI,
    y: 3 * MILLI,
    z: 6 * MILLI,
};
/// The XYZ Euler angles, in thousandths of a degree, that turn a camera at
/// `CAMERA_POSITION` to look at the origin with the horizon level: three.js's `lookAt`
/// with Y up, read back as Euler angles. The roll is not zero because a level horizon
/// needs one once the camera is pitched and yawed in this order.
const CAMERA_ROTATION: Vec3 = Vec3 {
    x: -26_565,
    y: 30_807,
    z: 14_363,
};
const CAMERA_FOV: Milli = 50 * MILLI;

impl Scene {
    /// The scene a new 3D layer starts with, as Blender's does: a cube at the origin,
    /// a camera looking at it, and a sun.
    pub fn new(name: impl Into<String>) -> Self {
        let at = |position, rotation| Transform3 {
            position,
            rotation,
            scale: Vec3::ONE,
        };
        let sun = at(
            Vec3 {
                x: 3 * MILLI,
                y: 5 * MILLI,
                z: 4 * MILLI,
            },
            Vec3::ZERO,
        );
        Self {
            id: SceneId::new(),
            name: name.into(),
            nodes: vec![
                SceneNode::new("Cube", NodeKind::Cube, Transform3::IDENTITY),
                SceneNode::new(
                    "Camera",
                    NodeKind::Camera { fov: CAMERA_FOV },
                    at(CAMERA_POSITION, CAMERA_ROTATION),
                ),
                SceneNode::new(
                    "Sun",
                    NodeKind::Light {
                        light: LightKind::Sun,
                        intensity: 3 * MILLI,
                    },
                    sun,
                ),
            ],
            script: String::new(),
            background: None,
        }
    }

    /// The first rule the scene breaks, in words. The caller says which scene; the
    /// names are checked there, with every other name in the document.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.nodes.len() > MAX_NODES {
            return Err("too many nodes");
        }
        if self.script.len() > MAX_SCRIPT_BYTES {
            return Err("script is too long");
        }
        let mut ids = HashSet::new();
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err("two nodes share an id");
            }
            node.check()?;
        }
        Ok(())
    }

    pub fn node(&self, id: NodeId) -> Option<&SceneNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units3(v: Vec3) -> [f64; 3] {
        [v.x, v.y, v.z].map(|m| f64::from(m) / 1000.0)
    }

    fn radians(v: Vec3) -> [f64; 3] {
        units3(v).map(f64::to_radians)
    }

    /// Rotate `v` by XYZ Euler angles the way three.js does: the matrix is
    /// `Rx * Ry * Rz`, so Z is applied to the vector first.
    fn rotate(v: [f64; 3], angles: Vec3) -> [f64; 3] {
        let [a, b, c] = radians(angles);
        let [x, y, z] = v;
        let (x, y) = (x * c.cos() - y * c.sin(), x * c.sin() + y * c.cos());
        let (x, z) = (x * b.cos() + z * b.sin(), -x * b.sin() + z * b.cos());
        let (y, z) = (y * a.cos() - z * a.sin(), y * a.sin() + z * a.cos());
        [x, y, z]
    }

    fn camera(scene: &Scene) -> &SceneNode {
        scene
            .nodes
            .iter()
            .find(|n| matches!(n.kind, NodeKind::Camera { .. }))
            .unwrap()
    }

    #[test]
    fn a_new_scene_is_a_cube_a_camera_and_a_sun() {
        let scene = Scene::new("Scene 1");
        let kinds: Vec<_> = scene.nodes.iter().map(|n| n.kind).collect();
        assert!(matches!(kinds[0], NodeKind::Cube));
        assert_eq!(kinds[1], NodeKind::Camera { fov: 50_000 });
        assert!(matches!(
            kinds[2],
            NodeKind::Light {
                light: LightKind::Sun,
                ..
            }
        ));
        assert!(scene.script.is_empty());
    }

    #[test]
    fn the_new_camera_looks_at_the_origin() {
        let scene = Scene::new("Scene 1");
        let node = camera(&scene);
        let p = units3(node.transform.position);
        let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        let want = [-p[0] / len, -p[1] / len, -p[2] / len];
        let got = rotate([0.0, 0.0, -1.0], node.transform.rotation);
        for i in 0..3 {
            assert!((got[i] - want[i]).abs() < 1e-3, "{got:?} vs {want:?}");
        }
    }

    #[test]
    fn the_new_camera_keeps_the_horizon_level() {
        // The camera's own right-hand axis stays flat: that is what makes the view
        // upright rather than merely pointed at the cube.
        let scene = Scene::new("Scene 1");
        let right = rotate([1.0, 0.0, 0.0], camera(&scene).transform.rotation);
        assert!(right[1].abs() < 1e-3, "{right:?}");
    }

    fn at(frame: Frame, x: Milli) -> NodeKeyframe {
        let mut transform = Transform3::IDENTITY;
        transform.position.x = x;
        NodeKeyframe {
            at: frame,
            transform,
        }
    }

    fn keyed(keys: Vec<NodeKeyframe>) -> SceneNode {
        let mut node = SceneNode::new("n", NodeKind::Cube, Transform3::IDENTITY);
        node.keyframes = keys;
        node
    }

    fn x_at(node: &SceneNode, frame: Frame) -> Milli {
        node.transform_at(frame).position.x
    }

    #[test]
    fn a_node_without_keys_sits_where_its_transform_says() {
        let mut node = keyed(vec![]);
        node.transform.position.x = 7;
        assert_eq!(x_at(&node, 0), 7);
        assert_eq!(x_at(&node, 1000), 7);
    }

    #[test]
    fn a_node_holds_before_the_first_key_and_after_the_last() {
        let node = keyed(vec![at(10, 100), at(20, 300)]);
        assert_eq!(x_at(&node, -5), 100);
        assert_eq!(x_at(&node, 10), 100);
        assert_eq!(x_at(&node, 20), 300);
        assert_eq!(x_at(&node, 99), 300);
    }

    #[test]
    fn a_node_is_on_the_key_exactly_on_it_and_between_two_in_a_line() {
        let node = keyed(vec![at(0, 0), at(10, 1000), at(20, 0)]);
        assert_eq!(x_at(&node, 5), 500);
        assert_eq!(x_at(&node, 10), 1000);
        assert_eq!(x_at(&node, 15), 500);
    }

    #[test]
    fn interpolation_rounds_to_the_nearest_thousandth_away_from_zero() {
        // One third of 1 thousandth is 0.33, half of 1 is 0.5 and rounds up, and the
        // same going down rounds away from zero too.
        let up = keyed(vec![at(0, 0), at(3, 1)]);
        assert_eq!(x_at(&up, 1), 0);
        assert_eq!(x_at(&up, 2), 1);
        let half = keyed(vec![at(0, 0), at(2, 1)]);
        assert_eq!(x_at(&half, 1), 1);
        let down = keyed(vec![at(0, 0), at(2, -1)]);
        assert_eq!(x_at(&down, 1), -1);
    }

    #[test]
    fn every_number_of_the_transform_is_mixed() {
        let mut b = Transform3::IDENTITY;
        b.rotation.z = 90_000;
        b.scale.y = 3 * MILLI;
        let node = keyed(vec![
            NodeKeyframe {
                at: 0,
                transform: Transform3::IDENTITY,
            },
            NodeKeyframe {
                at: 2,
                transform: b,
            },
        ]);
        let mid = node.transform_at(1);
        assert_eq!(mid.rotation.z, 45_000);
        assert_eq!(mid.scale.y, 2 * MILLI);
    }

    #[test]
    fn a_node_is_found_by_id() {
        let scene = Scene::new("s");
        let id = scene.nodes[1].id;
        assert_eq!(scene.node(id).unwrap().name, "Camera");
        assert!(scene.node(NodeId::new()).is_none());
    }
}
