// The shape of a Studio theme. Components and CSS only ever reference these semantic
// roles (as CSS variables or through `useTheme`), never raw values. A new look is a new
// object of this type; nothing else in the app needs to change.

export type FontRole =
  | "ui"
  | "display"
  | "numeric"
  /** Code: the script editor, where columns of characters have to line up. */
  | "mono"
  /** The wordmark alone. Kept apart from `display` because a face chosen to carry a
   *  name at 60px is rarely the one you want on a 17px panel title. */
  | "wordmark";

export interface FontFaceSpec {
  /** Family name as used in the `font` stacks below. */
  family: string;
  /** URL of the font file, usually imported from `src/theme/fonts/` so Vite bundles it. */
  src: string;
  /** A range like "200 900" for a variable font, so the browser does not clamp it. */
  weight?: string;
  /** A range like "50% 125%" for a variable width axis, for the same reason. */
  stretch?: string;
  style?: "normal" | "italic";
}

export interface TypeRole {
  family: FontRole;
  /** Pixels. */
  size: number;
  weight: number;
  /** Unitless multiple of size. */
  lineHeight: number;
  /** Letter spacing in em. */
  tracking: number;
  /** `font-variation-settings` for a variable face, as the axes are the only way to
   *  reach a width or an optical size the weight alone cannot. */
  variation?: string;
}

export type TypeRoleName =
  | "caption" // small metadata: durations, formats, status text
  | "label" // control labels, toolbar buttons, inspector rows
  | "body" // default text
  | "title" // project title, dialog titles
  | "heading" // section headings inside panels
  | "timecode" // timeline toolbar timecode
  | "timecodeDisplay" // the viewer's large timecode
  | "canvas" // text painted on the timeline canvas
  | "overline" // small tracked capitals: taglines, section labels, timestamps
  | "projectName" // a project's name, set in the wordmark face
  | "wordmark"; // the app's name on the home screen

/**
 * Where a piece of UI sits. Surfaces let a theme color regions differently, for example a
 * saturated chrome frame around dark content wells.
 * - chrome: top bar, panel tab strips, gaps between panels
 * - panel: panel bodies (the default)
 * - well: inset content inside a panel (bin list, inspector groups, dialogs)
 * - stage: picture and time (viewer frame, timeline)
 */
export type SurfaceName = "chrome" | "panel" | "well" | "stage";

export type DeepPartial<T> = { [K in keyof T]?: T[K] extends object ? DeepPartial<T[K]> : T[K] };

export interface ColorRoles {
  grade: { red: string; green: string; blue: string; yellow: string; cyan: string; magenta: string };
  surface: {
    base: string; // app background behind everything; on chrome, the panel tab strips
    gutter: string; // the gaps between dock panels
    panel: string; // the background of the current surface
    /** The resting fill of something lifted off the panel: a quiet button, a track
     *  header, a slider rail, the trough of a segmented control. */
    raised: string;
    input: string; // text fields
    overlay: string; // dialogs
    locked: string; // locked track rows
  };
  /**
   * Interaction fills: what is happening to a thing, rather than what the thing is.
   * They are translucent and layer over whatever the element already carries, so one
   * value is right on a bare row and on a raised button alike and a theme never has to
   * keep two ladders of opaque greys in step. A surface that inverts, such as a light
   * frame around dark wells, overrides them to darken instead of lighten.
   */
  state: {
    hover: string;
    selected: string; // a selected row, item or tile
  };
  border: {
    strong: string; // control outlines
    subtle: string; // dividers between regions
  };
  text: {
    primary: string;
    secondary: string;
    tertiary: string;
    onAccent: string; // text on the accent fill
    onMedia: string; // labels on clips and media swatches
    heading: string; // section headings inside panels
  };
  accent: {
    base: string; // a fill with a label on it: the one primary action in a region
    hover: string;
    /** The accent drawn on the surface itself, as a line, a dot or type: a slider's
     *  range, a toggle that is on, a link. Its own value because a fill dark enough
     *  to carry white type cannot be seen as a hairline. */
    mark: string;
    wash: string; // translucent accent for drop targets
  };
  /** The focus ring. Not the accent: it has to be found on every surface, the accent
   *  fill included. */
  focus: string;
  /** The wordmark is filled with a gradient between these, not a flat color, so the
   *  letters read as lit rather than printed. Both sit near the text color. */
  wordmark: {
    core: string; // where the light falls
    edge: string; // everywhere else
  };
  /** Outline of selected clips and bin items. */
  selection: string;
  /**
   * The playhead, and nothing else. It is a role of its own rather than the accent
   * because the accent is neutral: with a white primary there would be no colour left
   * saying "this is now", and that is the one thing on a timeline that has to be found
   * without looking for it.
   */
  playhead: string;
  /**
   * Media kind. `base` fills a clip, a bin swatch or a tile; `band` is the same hue
   * taken down hard and carries the clip's name, because white type needs a dark ground
   * at 11px and a vivid fill does not give it one.
   */
  media: {
    video: string;
    videoBand: string;
    audio: string;
    audioBand: string;
    /** The waveform drawn inside an audio clip. */
    audioWave: string;
    image: string;
    imageBand: string;
    /** A 3D layer, which is drawn rather than filmed. */
    scene: string;
    sceneBand: string;
  };
  status: {
    danger: string;
  };
  viewer: {
    surround: string; // around the picture frame
    matte: string; // behind picture inside the frame
  };
  scrim: string; // behind modal dialogs
  shadow: string; // shadow color for elevation
}

/**
 * What the 3D scene frame draws with. It runs in a sandboxed page that cannot read the
 * app's CSS, so these values travel to it in a message (`FrameTheme` in
 * `src/scene3d/protocol.ts` adds the selection colour). Colours are opaque `#rrggbb`
 * because three.js colours carry no alpha; distances are scene units unless a name says
 * pixels.
 */
export interface Scene3dTokens {
  /** Behind the scene in the workspace viewport. */
  background: string;
  /** Outside the picture when looking through the scene's camera. */
  surround: string;
  /** The dim fill light that keeps unlit sides readable (and is part of every bake). */
  ambient: { sky: string; ground: string; intensity: number };
  /** The ground grid: half-width in units, lines per side, and the two line colours. */
  grid: { extent: number; divisions: number; line: string; centre: string };
  /** The X, Y and Z axes, on the ground and on the transform gizmo. */
  axis: { x: string; y: string; z: string };
  /** Camera, light and empty markers. */
  helper: string;
  /** Marker size in units, and the radius of the invisible sphere that makes it clickable. */
  marker: { size: number; pick: number };
  /** The transform gizmo's size. */
  gizmo: { size: number };
  /** The most a pointer may travel between press and release and still count as a click. */
  clickSlop: number;
  /** Where the orbit camera starts, and how close and far it may go. */
  orbit: { x: number; y: number; z: number; fov: number; minDistance: number; maxDistance: number };
}

export interface Theme {
  id: string;
  name: string;
  scheme: "dark" | "light";

  /** Base colors. They apply to the "panel" surface and to anything not inside another. */
  color: ColorRoles;

  /**
   * Per-surface color overrides. Any element with `data-surface="<name>"` gets the base
   * colors merged with that surface's overrides, so the same component reads correctly on
   * a light chrome bar and inside a dark well. Leave empty for a uniform theme.
   */
  surfaces: Partial<Record<SurfaceName, DeepPartial<ColorRoles>>>;

  font: Record<FontRole, string> & {
    faces: FontFaceSpec[];
    /** font-variant-numeric for numbers that must not jitter (timecode, durations). */
    numericVariant: string;
  };

  type: Record<TypeRoleName, TypeRole>;

  /** Spacing scale in pixels. Layout uses these steps only. */
  space: {
    hairline: number;
    1: number;
    2: number;
    3: number;
    4: number;
    5: number;
    6: number;
    7: number;
    8: number;
    9: number;
    10: number;
    11: number;
    12: number;
  };

  radius: {
    control: number;
    /** Buttons and segmented controls, which a theme may make pills without rounding
     *  every input and menu item to match. */
    button: number;
    panel: number;
    dialog: number;
    clip: number;
    round: number;
  };

  border: {
    width: number;
    focusWidth: number;
    /** Stroke weight of line icons, in icon grid units (16 per icon). */
    iconStroke: number;
  };

  /** Fixed component dimensions in pixels. */
  size: {
    controlSmall: number; // icon buttons
    controlLarge: number; // controls away from the editor, where density is not the point
    control: number; // every button, input, select and segmented control
    topbar: number;
    toolbar: number;
    tabbar: number;
    /** Bottom strip of a panel: the viewer transport, the bin's view controls. */
    panelFooter: number;
    playButton: number;
    swatch: number;
    icon: number;
    dot: number;
    progressWidth: number;
    progressHeight: number;
    dialogWidth: number;
    fieldLabel: number;
    fieldNumber: number; // a number that sits beside a slider rather than filling the row
    paramSlider: number; // the most a parameter row's slider grows to in a wide panel
    zoomSlider: number;
    timecodeMin: number;
    viewerPadding: number;
    viewerHandle: number; // a corner mark on the clip being framed
    binPane: number; // width of the media bin's folder column
    thumbnail: number; // default gallery tile width
    thumbnailMin: number;
    thumbnailMax: number;
    menuMinWidth: number; // menus, select lists, popovers
    homeColumn: number; // the reading column on the home screen
    wordmarkCap: number; // the wordmark stops growing here, however wide the window
    sliderTrack: number; // slider rail thickness
    sliderThumb: number; // slider handle diameter
    switchWidth: number; // an on/off switch's rail
    switchHeight: number;
  };

  /** Disabled controls fade instead of recoloring, so they stay legible on any surface. */
  opacity: {
    disabled: number;
  };

  motion: {
    /** Milliseconds. */
    quick: number;
    base: number;
    easing: string;
    /** Hover time before a tooltip appears. */
    tooltipDelay: number;
  };

  elevation: {
    dialog: string;
    popover: string; // menus, select lists, tooltips
  };

  scene3d: Scene3dTokens;

  timeline: {
    rulerHeight: number;
    rowHeight: number;
    rowGap: number;
    headerWidth: number;
    headerStripe: number; // colored edge on track headers
    /** Pixels from a clip edge that grab the edge for trimming. */
    edgeGrab: number;
    /** Snap distance in pixels. */
    snap: number;
    clipInset: number; // vertical inset of a clip inside its row
    clipGap: number; // air between butted clips
    clipBand: number; // height of the lighter name band
    clipLabelInset: number;
    /** Air above and below the waveform, so a loud clip does not fill its body edge to edge. */
    waveInset: number;
    offlineStripe: number;
    playheadWidth: number;
    playheadHead: number; // half-width of the playhead marker
    /** How far the marker hangs below the top of the ruler, so it never touches the rule above. */
    playheadTop: number;
    selectionWidth: number;
    ghostWidth: number;
    ghostDash: [number, number];
    tickLength: number;
    tickMinSpacing: number;
    tickLabelInset: number;
    alpha: {
      disabled: number;
      lifted: number;
      band: number;
      /** The corner a fade takes out of a clip. */
      fade: number;
      /** The plate a transition is drawn on, over the clip it leads into. */
      transition: number;
      /** A 3D layer whose movie is not yet drawn: the clip is held back until it is. */
      baking: number;
    };
    /** Height of the progress bar along the foot of a clip that is being baked. */
    bakeBar: number;
  };
}
