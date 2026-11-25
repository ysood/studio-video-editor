// One icon set for the whole app, drawn on a 16-unit grid with the current text color.
// Restyling icons (stroke weight, swapping the set) happens here and in the theme only.

import type { SVGProps } from "react";
import { cn } from "../lib/cn";

/** A four-pointed star about a centre, its sides drawn in toward the middle. */
function spark(cx: number, cy: number, r: number): string {
  const k = r * 0.16;
  const n = (v: number) => Number(v.toFixed(2));
  return [
    `M${n(cx)} ${n(cy - r)}`,
    `Q${n(cx + k)} ${n(cy - k)} ${n(cx + r)} ${n(cy)}`,
    `Q${n(cx + k)} ${n(cy + k)} ${n(cx)} ${n(cy + r)}`,
    `Q${n(cx - k)} ${n(cy + k)} ${n(cx - r)} ${n(cy)}`,
    `Q${n(cx - k)} ${n(cy - k)} ${n(cx)} ${n(cy - r)}z`,
  ].join("");
}

/** The frame every transition's icon is drawn in: a picture, with what crosses it inside. */
const FRAME = <rect x="2.5" y="3.5" width="11" height="9" rx="1" />;

const paths = {
  // Transitions. Two shots crossing is the mark the timeline draws for one, a wipe is
  // its edge with the way it travels, a push is the way the picture travels.
  dissolve: <>{FRAME}<path d="M3 4l10 8M13 4L3 12" /></>,
  dip: <>{FRAME}<path d="M4.5 5.5L8 10.5l3.5-5" /></>,
  wipeLeft: <>{FRAME}<path d="M8 3.5v9M6 6.5L4.5 8 6 9.5" /></>,
  wipeRight: <>{FRAME}<path d="M8 3.5v9M10 6.5L11.5 8 10 9.5" /></>,
  wipeUp: <>{FRAME}<path d="M2.5 8h11M6.5 6.5L8 5l1.5 1.5" /></>,
  wipeDown: <>{FRAME}<path d="M2.5 8h11M6.5 9.5L8 11l1.5-1.5" /></>,
  pushLeft: <>{FRAME}<path d="M11 8H5M7 6L5 8l2 2" /></>,
  pushRight: <>{FRAME}<path d="M5 8h6M9 6l2 2-2 2" /></>,
  pushUp: <>{FRAME}<path d="M8 10.5v-5M6 7.5l2-2 2 2" /></>,
  pushDown: <>{FRAME}<path d="M8 5.5v5M6 8.5l2 2 2-2" /></>,
  iris: <>{FRAME}<circle cx="8" cy="8" r="2.5" /></>,
  // Red, green and blue lights overlapping, which is the one icon with colours of its
  // own: they are the theme's, and they add where they cross, as light does.
  grade: (
    <g className="isolate" stroke="none">
      <circle className="fill-grade-red mix-blend-screen" cx="8" cy="5.6" r="3.9" />
      <circle className="fill-grade-green mix-blend-screen" cx="5.5" cy="9.9" r="3.9" />
      <circle className="fill-grade-blue mix-blend-screen" cx="10.5" cy="9.9" r="3.9" />
    </g>
  ),
  play: <path d="M5 3.5v9l7-4.5z" fill="currentColor" stroke="none" />,
  pause: (
    <>
      <rect x="4" y="3.5" width="2.6" height="9" rx="0.6" fill="currentColor" stroke="none" />
      <rect x="9.4" y="3.5" width="2.6" height="9" rx="0.6" fill="currentColor" stroke="none" />
    </>
  ),
  toStart: <path d="M4 3.5v9M12 3.5v9L6 8z" />,
  toEnd: <path d="M12 3.5v9M4 3.5v9L10 8z" />,
  stepBack: <path d="M10.5 3.5L5.5 8l5 4.5" />,
  stepForward: <path d="M5.5 3.5l5 4.5-5 4.5" />,
  eye: (
    <>
      <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8Z" />
      <circle cx="8" cy="8" r="2" />
    </>
  ),
  eyeOff: (
    <>
      <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8Z" />
      <path d="M2.5 13.5l11-11" />
    </>
  ),
  speaker: (
    <>
      <path d="M2.5 6h2.5L8.5 3v10L5 10H2.5Z" />
      <path d="M11 5.5a3.5 3.5 0 0 1 0 5" />
    </>
  ),
  mute: (
    <>
      <path d="M2.5 6h2.5L8.5 3v10L5 10H2.5Z" />
      <path d="M10.5 6l3.5 4M14 6l-3.5 4" />
    </>
  ),
  lock: (
    <>
      <rect x="3" y="7.5" width="10" height="6.5" rx="1" />
      <path d="M5.5 7.5V5a2.5 2.5 0 0 1 5 0v2.5" />
    </>
  ),
  unlock: (
    <>
      <rect x="3" y="7.5" width="10" height="6.5" rx="1" />
      <path d="M5.5 7.5V5a2.5 2.5 0 0 1 4.9-.7" />
    </>
  ),
  // An arrow turning back on itself: put this value back to what it was.
  reset: <path d="M3.5 8a4.5 4.5 0 1 0 1.5-3.4M3 3v2.8h2.8" />,
  minus: <path d="M3 8h10" />,
  // A diamond, which is what every editor marks a keyframe with: empty where there is
  // none at the playhead, solid where there is.
  keyframe: <path d="M8 2.5 13.5 8 8 13.5 2.5 8z" />,
  keyframeOn: <path d="M8 2.5 13.5 8 8 13.5 2.5 8z" fill="currentColor" />,
  close: <path d="M4 4l8 8M12 4l-8 8" />,
  video: (
    <>
      <rect x="2" y="4" width="8.5" height="8" rx="1" />
      <path d="M10.5 7l3.5-2v6l-3.5-2" />
    </>
  ),
  audio: <path d="M6 12.5V4l6.5-1.5V11M6 12.5a1.8 1.8 0 1 1-1.8-1.8A1.8 1.8 0 0 1 6 12.5Zm6.5-1.5a1.8 1.8 0 1 1-1.8-1.8 1.8 1.8 0 0 1 1.8 1.8Z" />,
  image: (
    <>
      <rect x="2" y="3" width="12" height="10" rx="1" />
      <path d="M2.5 11l3.5-3.5 3 3 2-2 2.5 2.5" />
      <circle cx="10.5" cy="6" r="1" />
    </>
  ),
  plus: <path d="M8 3v10M3 8h10" />,
  chevronDown: <path d="M4 6l4 4 4-4" />,
  check: <path d="M3.5 8.5l3 3 6-7" />,
  more: (
    <>
      <circle cx="3.5" cy="8" r="0.9" fill="currentColor" />
      <circle cx="8" cy="8" r="0.9" fill="currentColor" />
      <circle cx="12.5" cy="8" r="0.9" fill="currentColor" />
    </>
  ),
  scissors: (
    <>
      <circle cx="4.5" cy="11.5" r="2" />
      <circle cx="11.5" cy="11.5" r="2" />
      <path d="M6 10L12.5 2.5M10 10L3.5 2.5" />
    </>
  ),
  trash: <path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.7 8.5h5.6l.7-8.5" />,
  pencil: <path d="M11 2.5l2.5 2.5-8 8H3v-2.5zM9 4.5l2.5 2.5" />,
  arrowRight: <path d="M3 8h10M9.5 4.5L13 8l-3.5 3.5" />,
  unlink: <path d="M6.5 9.5l3-3M5 7L3.8 8.2a2.5 2.5 0 0 0 3.5 3.5L8.5 10.5M11 9l1.2-1.2a2.5 2.5 0 0 0-3.5-3.5L7.5 5.5M2.5 2.5l2 2M11.5 11.5l2 2" />,
  magnet: <path d="M3.5 3v5a4.5 4.5 0 0 0 9 0V3h-3v5a1.5 1.5 0 0 1-3 0V3zM3.5 5.5h3M9.5 5.5h3" />,
  fit: <path d="M2.5 6V3h3M10.5 3h3v3M13.5 10v3h-3M5.5 13h-3v-3" />,
  undo: <path d="M5.5 4L2.5 7l3 3M2.5 7h7a3.5 3.5 0 0 1 0 7H7" />,
  redo: <path d="M10.5 4l3 3-3 3M13.5 7h-7a3.5 3.5 0 0 0 0 7H9" />,
  export: <path d="M8 10V2.5M5 5.5l3-3 3 3M3 9.5v3.5h10V9.5" />,
  file: <path d="M4 2.5h5l3 3v8H4zM9 2.5v3h3" />,
  grid: (
    <>
      <rect x="2.5" y="2.5" width="4.5" height="4.5" rx="0.6" />
      <rect x="9" y="2.5" width="4.5" height="4.5" rx="0.6" />
      <rect x="2.5" y="9" width="4.5" height="4.5" rx="0.6" />
      <rect x="9" y="9" width="4.5" height="4.5" rx="0.6" />
    </>
  ),
  list: <path d="M5.5 4h8M5.5 8h8M5.5 12h8M2.5 4h0.5M2.5 8h0.5M2.5 12h0.5" />,
  sort: <path d="M2.5 4h11M2.5 8h7M2.5 12h3.5" />,
  timeline: (
    <>
      <rect x="2" y="5" width="12" height="6.5" rx="1" />
      <path d="M5.5 2.5v11" />
    </>
  ),
  folder: <path d="M2 4.5a1 1 0 0 1 1-1h3l1.5 1.5H13a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />,
  // A cube seen corner on: the mark of a 3D layer in the bin, the timeline and the page switch.
  cube: <path d="M8 2l5.5 3v6L8 14l-5.5-3V5zM2.5 5L8 8l5.5-3M8 8v6" />,
  stack: <path d="M8 2.5l5.5 3L8 8.5l-5.5-3zM2.5 8.5L8 11.5l5.5-3M2.5 11L8 14l5.5-3" />,
  // What a 3D node is: a shape, a light, a camera, or nothing to draw.
  mesh: <path d="M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM2.5 8h11M8 2.5c-2.2 2-2.2 9 0 11M8 2.5c2.2 2 2.2 9 0 11" />,
  light: <path d="M8 2.5a4 4 0 0 0-2 7.4V11h4V9.9A4 4 0 0 0 8 2.5zM6.5 13.5h3" />,
  camera: (
    <>
      <path d="M2.5 5.5h2l1-1.5h5l1 1.5h2v7h-11z" />
      <circle cx="8" cy="8.7" r="2.2" />
    </>
  ),
  empty: (
    <>
      <path d="M8 2.5v11M2.5 8h11" />
      <circle cx="8" cy="8" r="1.6" />
    </>
  ),
  // The four things the gizmo can be set to do.
  toolSelect: <path d="M4 2.5l8 5.5-3.5.8L11 13l-1.5.8-2.5-4.2L4.5 12z" />,
  toolMove: <path d="M8 2v12M2 8h12M6 4l2-2 2 2M6 12l2 2 2-2M4 6L2 8l2 2M12 6l2 2-2 2" />,
  toolRotate: <path d="M12.5 8a4.5 4.5 0 1 1-1.5-3.4M13 3v2.8h-2.8" />,
  toolScale: <path d="M2.5 6.5h7v7h-7zM9 7l4.5-4.5M10 2.5h3.5V6" />,
  warning: <path d="M8 2.5l6 11H2zM8 6.5v3.5M8 12h0" />,
  // Three sparks, for the assistant: something made rather than something said.
  assistant: (
    <g fill="currentColor" stroke="none">
      <path d={spark(10.2, 10.2, 5.3)} />
      <path d={spark(4.4, 6.2, 3.1)} />
      <path d={spark(8.6, 2.6, 1.9)} />
    </g>
  ),
  send: <path d="M2.5 8h9M8 4.5L11.5 8 8 11.5" />,
  search: (
    <>
      <circle cx="7" cy="7" r="4.5" />
      <path d="M10.3 10.3l3.2 3.2" />
    </>
  ),
} as const;

export type IconName = keyof typeof paths;

export const iconNames = Object.keys(paths) as IconName[];

export function Icon({ name, className, ...rest }: { name: IconName } & SVGProps<SVGSVGElement>) {
  return (
    <svg
      className={cn("size-icon icon-stroke shrink-0", className)}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      focusable={false}
      {...rest}
    >
      {paths[name]}
    </svg>
  );
}
