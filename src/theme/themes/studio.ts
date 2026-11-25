// Studio: the product's one theme, and a dark one.
//
// A video editor is dark for a reason that is not fashion: every judgement made in it
// is a judgement about a picture, and a bright interface around a picture changes what
// you think the picture is doing. Premiere, Resolve and Avid all arrive at the same
// answer, and so does this.
//
// The colours are the ohm design system's dark palette (`ohm` in primitives.ts), less
// its green: greys at chroma zero, so there is no hue anywhere in the frame. Colour
// appears in exactly three places:
//
//   1. The clips. Blue, green and violet mean media kind, and they are vivid because
//      they are the only thing in the product a person reads meaning from colour.
//   2. The playhead, which is red, because time has to be found without looking for it
//      and red is the one hue none of the clips occupy.
//   3. Danger: offline media, destructive menu items.
//
// The primary action is white, and so is selection, which is not a collision: "this
// is now" is red, so the only two whites in play are "this is chosen" and "this is the
// action", and they never appear on the same element. The page switch's colour icon
// is the one drawing in the chrome with a hue, and it is a picture of what it opens.

import {
  geistFaces,
  geistSans,
  mediaAmber,
  mediaBlue,
  mediaGreen,
  mediaViolet,
  neutral,
  ohm,
  red,
  systemMono,
  systemSans,
} from "../primitives";
import type { Theme } from "../types";

export const studioTheme: Theme = {
  id: "studio",
  name: "Studio",
  scheme: "dark",

  color: {
    grade: { red: "#f36a73", green: "#69d599", blue: "#719fff", yellow: "#efc969", cyan: "#68d8db", magenta: "#d182ee" },
    // Black throughout. A panel is the window's own black inside a faint outline with
    // a corner, and the window shows in the gaps between panels. Lifting the panels to
    // a grey so they would read as cards was tried: it made most of the screen grey,
    // which is the wrong way round on a tool for looking at a picture.
    //
    // Inside a panel nothing is ruled. A field is a faint fill with no outline, and
    // what is pressed (a quiet button, the chosen segment) is a step above that.
    surface: {
      base: ohm.paper,
      gutter: ohm.paper,
      panel: ohm.paper,
      raised: ohm.lift,
      // Translucent, as the states and hairlines are, so a field is the same step up
      // from whatever it sits on.
      input: ohm.inkFill,
      overlay: ohm.wash,
      locked: ohm.wash,
    },

    // What is happening to a thing, rather than what the thing is. Translucent, so one
    // pair of values is right over a bare row and over a raised button alike and the
    // theme never has to keep two ladders of opaque greys in step.
    state: {
      hover: "rgba(255, 255, 255, 0.06)",
      selected: "rgba(255, 255, 255, 0.10)",
    },

    // White at 6% and 10%, a step under shadcn's own 10 and 15: in a window that is
    // nothing but panels the rules add up, and at shadcn's weight the grid of lines was
    // the loudest thing on screen. Alphas rather than
    // greys, so one value is correct on the panel, inside a well and on the stage, and
    // a hairline never has to be re-picked per surface.
    border: {
      strong: "rgba(255, 255, 255, 0.10)",
      subtle: "rgba(255, 255, 255, 0.06)",
    },

    text: {
      primary: ohm.ink, // shadcn `foreground`
      secondary: ohm.muted, // shadcn `muted-foreground`
      tertiary: neutral[500],
      onAccent: ohm.wash,
      onMedia: "rgba(255, 255, 255, 0.95)",
      // The only primary text in a panel besides what is being edited: with titles,
      // names and values all one grey a panel had no order to read it in.
      heading: ohm.ink,
    },

    accent: {
      base: ohm.ink,
      hover: ohm.inkBright,
      // The same white as the fill today. It stays a role of its own so that an accent
      // with a hue can give its fill and its lines different values (a fill dark
      // enough for white type cannot be seen as a hairline).
      mark: ohm.ink,
      wash: ohm.inkWash,
    },

    focus: ohm.ink,

    // Lit from inside: the core sits above the ground and the edge below it, so the
    // letters look pressed into the page rather than printed on it.
    // Both ends stay above the ground. With the edge at black on a near-black window
    // the outer half of every letter was simply not there.
    wordmark: { core: neutral[700], edge: neutral[900] },

    selection: "#ffffff",
    playhead: red.now,

    media: {
      video: mediaBlue.base,
      videoBand: mediaBlue.band,
      audio: mediaGreen.base,
      audioBand: mediaGreen.band,
      // The band's tone, not a fourth green: the waveform wants the same "this hue taken
      // down hard" treatment the name band gets, and one dark tone per hue is what keeps
      // a clip reading as one object.
      audioWave: mediaGreen.band,
      image: mediaViolet.base,
      imageBand: mediaViolet.band,
      scene: mediaAmber.base,
      sceneBand: mediaAmber.band,
    },

    status: { danger: ohm.red },

    // Neutral around the picture and black behind it. Nothing else may sit here.
    viewer: {
      surround: ohm.paper,
      matte: ohm.paper,
    },

    scrim: "rgba(0, 0, 0, 0.68)",
    shadow: "rgba(0, 0, 0, 0.6)",
  },

  // Only the stage differs: the timeline canvas and the viewer's frame sit on true
  // black, so an empty track reads as part of the timeline and the picture has nothing
  // behind it. Chrome, panels and wells are deliberately the same surface.
  //
  // `well` is the surface overlays carry: dialogs, menus, popovers. They are themselves
  // raised, so everything inside one has to step again or it vanishes: a quiet button
  // at the raised grey on a dialog at the raised grey is a button with no fill, and an
  // input likewise. Inside an overlay, raised goes up one more and an input sinks back
  // to black.
  surfaces: {
    well: { surface: { panel: ohm.wash, raised: ohm.line, input: ohm.panel } },
    stage: { surface: { base: ohm.paper, panel: ohm.paper } },
  },

  font: {
    ui: systemSans,
    display: systemSans,
    numeric: systemSans,
    mono: systemMono,
    wordmark: geistSans,
    faces: [...geistFaces],
    numericVariant: "tabular-nums",
  },

  /**
   * The scale is four sizes and it is closed: 11, 12, 13, 20.
   *
   *   11  caption   what annotates something else: column headings, hints, status text
   *   12  label     the interface itself: every control, row, field, tab and timecode
   *   13  body      prose meant to be read in sentences, and the project's own name
   *   20  display   the one large readout
   *
   * Almost everything in an editor is 12. Hierarchy inside a panel comes from colour
   * (primary, secondary, tertiary) and from the two weights, never from a size picked
   * for the occasion: that is how a list ends up with a 13px name under a 12px heading
   * beside an 11px value.
   *
   * Two weights, 400 and 500, and nothing heavier. Line height is about 1.3 for anything
   * dense and 1.5 for prose.
   */
  type: {
    caption: { family: "ui", size: 11, weight: 400, lineHeight: 1.4, tracking: 0 },
    label: { family: "ui", size: 12, weight: 400, lineHeight: 1.35, tracking: 0 },
    body: { family: "ui", size: 13, weight: 400, lineHeight: 1.5, tracking: 0 },
    heading: { family: "ui", size: 12, weight: 500, lineHeight: 1.3, tracking: 0 },
    title: { family: "display", size: 13, weight: 500, lineHeight: 1.3, tracking: 0 },
    timecode: { family: "numeric", size: 12, weight: 500, lineHeight: 1.2, tracking: 0 },
    timecodeDisplay: { family: "numeric", size: 20, weight: 500, lineHeight: 1.1, tracking: -0.02 },
    // Ruler labels and clip names. A step under caption: on the canvas they are marks
    // on an instrument, read at a glance against a tick, not text to be read.
    canvas: { family: "ui", size: 10, weight: 400, lineHeight: 1, tracking: 0 },
    overline: { family: "ui", size: 10, weight: 500, lineHeight: 1.2, tracking: 0.14 },
    projectName: { family: "wordmark", size: 14, weight: 500, lineHeight: 1.2, tracking: -0.005 },
    wordmark: { family: "wordmark", size: 60, weight: 500, lineHeight: 1, tracking: -0.03 },
  },

  // Steps 1 to 9 are the editor's own, close together because panels are dense. The
  // last three are for the places that are not an editor, where the scale has to open
  // out: each is a third again on the one before, so no two are confusable.
  space: { hairline: 1, 1: 2, 2: 4, 3: 6, 4: 8, 5: 10, 6: 12, 7: 16, 8: 20, 9: 24, 10: 32, 11: 48, 12: 64 },

  // Buttons are pills and icon buttons circles: what is pressed is round, and what is
  // typed into or read (a field, a panel, a clip) keeps a small corner, so the two are
  // told apart by shape before they are read.
  radius: { control: 8, button: 9999, panel: 12, dialog: 14, clip: 4, round: 9999 },

  // 1.25 on a 16 unit grid, which comes out a shade under a pixel and a quarter at the
  // size icons are actually drawn. At 1.5 the set read as heavy next to Geist, which is
  // the comparison that matters: an icon is a word in the same sentence as its label.
  border: { width: 1, focusWidth: 2, iconStroke: 1.25 },

  size: {
    controlSmall: 24,
    control: 28,
    controlLarge: 36,
    // One bar height, for the top bar and for the header and footer of every panel. A
    // control is 28, so a bar leaves 8 above and below it: enough that nothing in a bar
    // sits a hair off the rule beside it, which reads as an accident.
    topbar: 44,
    toolbar: 44,
    tabbar: 44,
    panelFooter: 44,
    playButton: 28,
    swatch: 20,
    icon: 16,
    dot: 6,
    progressWidth: 120,
    progressHeight: 4,
    dialogWidth: 520,
    fieldLabel: 124,
    fieldNumber: 60,
    // A slider long enough for fine moves, and no longer: across a wide inspector a
    // rail that spans it makes every small move a long reach. About Lumetri's length.
    paramSlider: 200,
    // Short: it sits between a minus and a plus, which carry the meaning of its ends.
    zoomSlider: 88,
    timecodeMin: 96,
    viewerPadding: 16,
    viewerHandle: 9,
    binPane: 168,
    thumbnail: 128,
    thumbnailMin: 96,
    thumbnailMax: 288,
    menuMinWidth: 200,
    homeColumn: 640,
    wordmarkCap: 220,
    // A rail two pixels thick and a handle ten across. At four and fourteen the
    // slider was the heaviest thing in any panel it sat in, heavier than the number
    // beside it that actually says the value; the handle only has to be findable and
    // grabbable, and its hit area is the full height of the row, not its own disc.
    sliderTrack: 2,
    sliderThumb: 10,
    switchWidth: 26,
    switchHeight: 14,
  },

  opacity: { disabled: 0.4 },

  motion: { quick: 120, base: 200, easing: "cubic-bezier(0.2, 0, 0, 1)", tooltipDelay: 450 },

  elevation: {
    dialog: "0 24px 64px rgba(0, 0, 0, 0.6)",
    popover: "0 8px 24px rgba(0, 0, 0, 0.5)",
  },

  // The 3D viewport is a stage like the viewer, so it sits on near black with a quiet
  // grey grid: the objects are the only bright things in it. The axes keep the grade
  // colours' red, green and blue because every 3D tool teaches X, Y and Z by those hues.
  scene3d: {
    background: ohm.panel,
    surround: ohm.paper,
    ambient: { sky: neutral[200], ground: neutral[700], intensity: 0.6 },
    grid: { extent: 10, divisions: 20, line: neutral[800], centre: neutral[600] },
    // The same three hues as `color.grade`, which a theme literal cannot point at.
    axis: { x: "#f36a73", y: "#69d599", z: "#719fff" },
    helper: neutral[400],
    marker: { size: 0.5, pick: 0.3 },
    gizmo: { size: 1 },
    clickSlop: 4,
    orbit: { x: 6, y: 5, z: 8, fov: 45, minDistance: 0.5, maxDistance: 200 },
  },

  timeline: {
    rulerHeight: 28,
    // Tall enough for a name and a waveform, which is what the row is for. Resolve and
    // Premiere both default near here and both let it grow.
    rowHeight: 52,
    rowGap: 1,
    headerWidth: 160,
    headerStripe: 3,
    edgeGrab: 6,
    snap: 8,
    clipInset: 2,
    clipGap: 1,
    clipBand: 16,
    clipLabelInset: 6,
    waveInset: 3,
    offlineStripe: 2,
    playheadWidth: 1,
    playheadHead: 5,
    playheadTop: 8,
    selectionWidth: 2,
    ghostWidth: 1,
    ghostDash: [4, 3],
    tickLength: 8,
    tickMinSpacing: 96,
    tickLabelInset: 5,
    // The band is opaque now: it is a darker shade of the clip's own hue rather than a
    // wash over it, because that is what makes the name legible on a vivid fill.
    // The fade's corner is the band's dark tone at a little over half strength:
    // plainly a shape on the clip, without hiding the waveform it sits over.
    alpha: { disabled: 0.4, lifted: 0.25, band: 1, fade: 0.6, transition: 0.22, baking: 0.6 },
    bakeBar: 3,
  },
};
