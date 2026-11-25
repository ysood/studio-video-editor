// What a gizmo drag writes into the document. Plain data in, plain data out.
//
// The rule: a drag changes exactly one component (translate changes position, rotate
// changes rotation, scale changes scale). The other two come from the document's pose
// for that node at the frame, never from the dragged object, because a script moves the
// object after the document poses it and reading that back would save the script's
// motion as if the user had made it. The dragged component is the document's pose plus
// the change the drag made to the object (its value now minus its value when the drag
// began), so a script that also offsets it (`cube.position.y = Math.sin(frame)`) has its
// offset left out of what is saved too.
//
// Position and rotation use a difference. Rotation is a difference of XYZ Euler degrees,
// which is exact for a turn about one axis of an object that was not already turned
// about another, and with no script it is exact in general: the object began at the
// document's pose, so pose + (now - start) is simply `now`. Scale uses a ratio, so a
// script that scales the object by a factor leaves the document's own value alone; a
// start of zero has no ratio, so the object's value is taken as it is.

import type { Transform3 } from "../bindings/Transform3";
import type { Vec3 } from "../bindings/Vec3";
import type { Tool } from "./protocol";

export type DragTool = Exclude<Tool, "select">;

const apply = (f: (axis: "x" | "y" | "z") => number): Vec3 => ({ x: f("x"), y: f("y"), z: f("z") });

function shifted(pose: Vec3, start: Vec3, now: Vec3): Vec3 {
  return apply((a) => pose[a] + (now[a] - start[a]));
}

function scaled(pose: Vec3, start: Vec3, now: Vec3): Vec3 {
  // A scale that rounds to zero is not one the core accepts, so the result keeps the
  // sign of the object's value and stays at least a thousandth.
  return apply((a) => {
    if (start[a] === 0) return now[a];
    const value = Math.round((pose[a] * now[a]) / start[a]);
    return value === 0 ? Math.sign(now[a]) || 1 : value;
  });
}

/**
 * The transform to save for a drag of `tool`, all in document units. `pose` is the
 * document's transform for the node at the current frame, `start` the object's when the
 * drag began and `now` its transform at this moment of the drag.
 */
export function dragged(tool: DragTool, pose: Transform3, start: Transform3, now: Transform3): Transform3 {
  switch (tool) {
    case "translate":
      return { ...pose, position: shifted(pose.position, start.position, now.position) };
    case "rotate":
      return { ...pose, rotation: shifted(pose.rotation, start.rotation, now.rotation) };
    case "scale":
      return { ...pose, scale: scaled(pose.scale, start.scale, now.scale) };
  }
}
