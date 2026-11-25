# Design system

Last verified: 2026-11-19

Every visual decision in Studio lives in one place, `src/theme/`. Components and panels
never hardcode a color, size, font or spacing value, and `npm run check:design` fails the
build if one slips in.

Studio is dark, and it ships one theme. A video editor is dark for a reason that is not
fashion: every judgement made in it is a judgement about a picture, and a bright interface
around a picture changes what you think the picture is doing. Premiere, Resolve and Avid
all arrive at the same answer.

## Layers

```
src/theme/
  types.ts          the Theme shape: every role a theme must define
  primitives.ts     raw values (the colour ramp, the hues, font stacks)
  themes/studio.ts  the theme
  themes/index.ts   the registry
  vocabulary.ts     which Tailwind utility names exist, as data
  tailwind.css      what each of those names means, mapped onto the tokens
  runtime.ts        applyTheme(): writes CSS variables, loads fonts, notifies the canvas
  base.css          document reset and base typography, in the `base` cascade layer
  layers.ts         the z-index scale
  fonts/            self-hosted font files (the app is offline; no font CDNs)

src/lib/cn.ts       shadcn's `cn`, taught Studio's vocabulary
src/ui/             the primitives, built on shadcn/ui and Radix, styled in tokens.
                    Domain free: `check:design` fails on an import of the bindings,
                    a store or the colour module from here
src/controls/       the controls that know what they are controlling: wheels, curves,
                    scopes, a timecode field. Built out of the primitives
src/panels/         compose both; their CSS is layout only
src/timeline/draw.ts paints the canvas from the theme object
```

## Levels

The window has three, and no more.

| Level | What it is | Who draws it |
|-------|------------|--------------|
| Window | The black everything rests on, and the gaps between cards | `.dock`, the topbar |
| Card | A faint outline, the panel corner, the panel fill, a gap round it | the dock, for each docked panel; a `Stack`, for each of its regions |
| Well | A step in from a card: a fill, a corner, no outline | `Well`, `data-surface="well"` |

**A card never contains a card.** Two outlines a gap-width apart read as a box in a box,
which is what the colour page looked like while it drew its own regions inside the frame
its dock panel already had, their outlines touching at the window's edge.

Most pages are one docked panel each, so the dock draws their card. A page that is
several regions at once wraps itself in `Stack` (`src/ui/Surface.tsx`): it then takes no
frame of its own, and its regions take one each, at the dock's own gap, so a region sits
exactly where a docked panel would. `Stack.Row` is regions side by side; it is not a
card, and what it holds are.

Anything set apart *inside* a card is a well: a fill, not a second outline. On black, a
step up in surface is what reads as depth anyway. `npm run check:design` fails on a rule
that draws the strong hairline and the panel corner together anywhere but
`src/styles.css`, where the one card is defined.


Tiers inside a theme:

1. **Primitives**: raw values such as `ash[850]`. Never referenced by components.
2. **Semantic roles**: what a value is for. `color.surface.raised`, `color.text.secondary`,
   `color.accent.base`, `color.state.hover`, `type.label`, `space[4]`, `radius.control`,
   `size.control`, `motion.quick`, `elevation.dialog`.
3. **Component tokens**: knobs specific to one part, kept in their own group. Today that
   is `timeline.*` (row and ruler height, header width, clip inset, band height, playhead
   and selection widths, ghost dash, alphas).

## Tailwind and shadcn/ui

Components are shadcn/ui's, which means they are Radix primitives with known-good
accessibility, keyboard handling and focus management, written in Tailwind. **If shadcn
has the component, we use shadcn's** and adapt it; we do not write our own. The place
that rule earns its keep is the small controls: a hand-rolled checkbox is where a focus
ring and an ARIA role quietly fail to exist.

shadcn components are not a dependency. `npx shadcn@latest add <name>` copies source into
`src/ui/`, where it becomes ours to edit, and two edits make it Studio's rather than
generic: its Tailwind classes become Studio's tokens, and its lucide icons become
`src/ui/Icon.tsx`.

Tailwind is wired up as **a second spelling of the tokens, not a second set of them.**
`src/theme/tailwind.css` maps every utility namespace onto the variables `applyTheme()`
already writes, using `@theme inline`, which emits the variable reference into the
utility and writes nothing to `:root`. So `bg-panel` compiles to
`background-color: var(--color-surface-panel)` and resolves wherever it lands. Two things
follow for free:

- Runtime theme changes reach every utility, because the utility holds a reference and
  not a value.
- `[data-surface]` keeps working. A well restates the colour variables, so the same
  `bg-panel` is the well's panel colour inside a well and the panel's everywhere else.

Tailwind's own 4px spacing multiplier is switched off in favour of the theme's 2px steps,
so a utility can only ask for a value the theme defines. Zero is defined explicitly
alongside them: it is not a design decision, but it is a value a utility has to be able to
ask for, and while `--spacing-0` was missing every `px-0`, `p-0`, `min-w-0` and `min-h-0`
in the app compiled to nothing and failed silently.

Preflight is deliberately not imported: `base.css` owns the document reset, and
Tailwind's would fight the panel stylesheets. `base.css` sits in the `base` cascade layer,
which matters more than it looks: **unlayered rules beat layered ones whatever their
specificity**, so an unlayered `button { color: inherit }` would outrank every `text-*`
utility in the app and no component could colour a button.

### The vocabulary, and why it is checked

`src/theme/vocabulary.ts` lists the names that exist; `tailwind.css` says what each means.
Two consumers need the list in a form CSS cannot give them:

- `src/lib/cn.ts` hands it to tailwind-merge. Out of the box tailwind-merge only knows
  Tailwind's stock scale, where `text-body` and `text-fg-muted` look like the same kind of
  class, so merging the two silently drops the colour.
- `scripts/check-design.mjs` uses the spacing names to tell a utility that resolves to a
  value from one that resolves to nothing.

Both failures are invisible: the class list looks right in the source and the style is
simply absent in the browser. So `check:design` asserts that `vocabulary.ts` and the
`@theme inline` block name exactly the same tokens, and a mismatch fails the build.

## Colour

The greys are the ohm design system's dark palette (design.ohmmmm.com), held as `ohm` in
`primitives.ts`. Only its greys and its red are taken: its green accent was tried and
taken out again, and sizes, radii and type stay an editor's. The whole idea is that
**colour is rationed**, and the chrome gets none of it.

| | Values | What it is |
|---|---|---|
| `ohm` | 11 | the chrome's greys, the white accent, and danger |
| `neutral` | 12 steps | the greys ohm does not name: tertiary text, the wordmark |
| `red` | 1 | the playhead |
| `mediaBlue`, `mediaGreen`, `mediaViolet`, `mediaAmber` | 2 each | video, audio, stills, 3D layers |

**The greys** have a chroma of exactly zero, ohm's and Tailwind's `neutral` alike, and
that is the important thing about them. An earlier ramp here carried
about 8% of blue on the theory that a trace of hue reads as an instrument rather than a
utility. It does not. At these lightnesses a tinted grey reads as a grey that has gone
wrong, the whole window looks lifted toward blue, and on a tool whose job is judging
colour that is the one mistake worth never making.

ohm's names map onto shadcn's semantic tokens, which is what lets a pasted component
land correctly: `panel` is `background` and `card`, `menu` is `popover`, `wash` is
`secondary` and `muted`, `muted` is `muted-foreground`, `ink` is `primary`, `foreground`
and `ring`.

**The accent is white** (ohm's ink). It has been amber and it has been ohm's forest
green, and both times a brand hue turned up on the Export button, the timecode, every
toggle that was on and every slider, across the chrome of a tool whose whole job is
showing you someone else's colours. It is still three roles, so that an accent with a
hue can be tried again by changing values and nothing else:

| Role | Where |
|---|---|
| `accent.base` (`bg-accent`) | a fill with type on it: the primary button, a checked box, a switch that is on |
| `accent.mark` (`bg-accent-mark`, `text-accent-mark`) | the accent drawn on the surface: a slider's range, a toggle that is on, a link, a progress bar, the viewer's handles |
| `focus` (`focus-ring`) | the focus ring |

They are one white today. They differ when the fill is dark (forest green carries white
type but cannot be seen as a hairline on black), which is why a new use picks by asking
whether it has type on it. The native viewer's clip handles are `accent.mark` as a
constant in `viewer.rs`, and `check:design` fails when the two differ.

Three things have a hue, and nothing else gets one:

1. **Blue, green, violet and amber mean media kind** (amber is a 3D layer, which is drawn
   rather than filmed and has no counterpart in either reference editor), on clips, bin swatches and tiles, never on
   chrome. The assignment follows Premiere and Resolve rather than taste: video is blue
   (Premiere's Iris), audio is green (Caribbean, and Resolve's audio green), stills are
   violet (Lavender). An editor arriving from either already knows what a green bar is.
   **These are the only saturated fills in the product**, which is the point: with the
   chrome at chroma zero they are the only thing the eye is pulled to, so they can afford
   to be vivid.
2. **Red means now.** The playhead is a role of its own rather than the accent, because
   with a neutral accent there would be no colour left saying "this is the current frame",
   and that is the one thing on a timeline that has to be found without being looked for.
   Red is what Resolve uses, and against blue, green and violet clips it is the one hue
   none of them occupy.
3. **Red also means danger**: offline media, destructive menu items, in a softer shade,
   because an alarm set in type wants less saturation than a one pixel line. The two never
   share a surface.

The one drawing in the chrome with colours of its own is the Color page's icon in the
page switch: red, green and blue lights overlapping, in the theme's channel colours.

**Selection is white**, and that is not a collision with the accent. "This is now" is the
red one, so the only two whites in play are "this is chosen" and "this is the action",
which never appear on the same element.

Each media kind is a pair. `base` fills the clip; `band` is the same hue taken down hard
and carries the clip's name. The band **darkens** rather than lightening, which is what
makes a vivid fill affordable: white type at 11px sits at about 3:1 on a saturated fill
and clears 7:1 on the band. Premiere draws its clip names on a darker header for the same
reason.

**Borders are the text they separate, faded**, and they are alphas rather than greys:
shadcn's own white at 10% and 15%. One value is then correct on the panel, inside a well
and on the stage, and a hairline never has to be re-picked per surface.

## Depth

The window is black, and so is every panel: a panel is the window's own black inside a
faint outline (`border.strong`) with a 12px corner, and the window shows in an 8px gap
round it. Lifting the panels to a grey so they read as cards was tried and taken out; it
made most of the screen grey. The outline is the one line the frame draws. No line is
drawn under a header, between the sections of a panel, or round a field.

| Surface | Value | What is on it |
|---|---|---|
| base, panel (`ohm.paper`) | `#000000` | the window, the top bar, every panel, the stage |
| field (`ohm.inkFill`) | ink at 4.5% | an input, a select, a search box, a switcher's trough |
| raised (`ohm.lift`) | `#202020` | what is pressed: a quiet button, the chosen segment, a slider's rail |
| overlay (`ohm.wash`) | `#171717` | menus and dialogs, with a shadow |

The gap between docked panels is `space[4]`, made in `styles.css` by each panel's cell
keeping half of it on every side; Dockview's own root is cleared there, since it paints
itself in the panel colour and would fill the gaps. The Color page is one docked panel
made of several regions, and gives each the same outline and gap in `color.css`.

The value beside a slider is the exception among fields: a plain number with no fill,
which becomes a field under the pointer and while it is typed in. A checkbox keeps the
small corner (`radius.clip`), because at a field's radius it is a circle and reads as a radio.

**A field is a fill, not an outline.** Its border is kept, transparent, and comes up under
the pointer, so nothing moves. A field's value is secondary text at rest and primary
once the field has focus; a read-only value is secondary always.

**Order comes from text colour.** A section's title is the only primary text in a panel
at rest. Names and values are secondary. Sections are separated by space alone.

Hairlines (white at 6% and 10%) remain only where a line is the thing itself: the
timeline's ruler and track rows, a checkbox, a floating panel's edge.

## Panel anatomy

Every panel is the same three parts, and the numbers are the same in all of them:

| | Value |
|---|---|
| header and footer height | `size.toolbar`, 44px, the same as the top bar |
| inset at the sides of a bar, and of anything in the body | `space[6]`, 12px |
| rule between a bar and the body | `border.width` at `border.subtle` |
| control height inside a bar | `size.control`, 28px, leaving 8px above and below |
| corner | none: a panel meets its neighbours and the window square |

The header is `PanelToolbar`, or `Tabs fill`, or the dock's own title strip, and all three
come out as the same bar. Whatever a panel puts in its body starts at the 12px inset, so
the first thing in a bar and the first thing under it share a left edge in every panel.
That shared edge is most of what makes four panels read as one product.

Three spacing rules hold inside a panel, taken from how real product UI is built:

- **Words keep 12px from any edge**, and neighbouring values keep a fixed 8 to 12px gap.
  Never leftover `space-between`.
- **No near-tangents.** Two edges 1 to 3px apart read as an accident. Line them up
  exactly or part them by at least 8px. This is why a bar is 44 and not 40: a 34px
  button in a 40px bar sat 3px off its rule.
- **A table has one column definition**, shared by its heading row and its body rows,
  with fixed tracks. It keeps a minimum width and scrolls sideways under it rather than
  dropping a column or crushing one.

### Parameter rows

A value that is set by dragging is a `Param`: label, slider, number, reset, on the four
columns of `grid-param`. Every such row in a panel shares those columns, so the sliders
start and end on the same two lines and the numbers form a column, which is what makes a
dozen controls read as a table of values. This is the row Resolve's and Premiere's
inspectors are built from, and the proportions are theirs: a rail two pixels thick, a
handle ten across, and the number, not the slider, carrying the reading.

- **The slider's range is the useful range, the number's is the allowed one**
  (`sliderMin`, `sliderMax`). A speed may be typed up to 1600%, but a slider that long
  has every ordinary value in its first tenth.
- **A drag is one edit.** `Slider.onCommit` fires when the handle is let go, so a drag
  across a hundred positions is one step to undo. `onChange` is for view state that
  should follow the hand, such as zoom.
- **Reset is always in the same place**: at the end of the row for one value, at the end
  of the section heading (`Section action`) for the section. It keeps its column when
  there is nothing to reset, so the row does not reflow. Double clicking a slider resets
  it too.
- **A field is shorter than its row** (`rows-compact`, applied by `Section`). Measured
  against Resolve 21's inspector at the same scale: its rows are on a 19 point pitch
  and its number fields are 15 points tall, so every field has about 4 points of air
  around it; its slider is about a third of the panel's width, with a 1.5 point rail
  and a 7 point handle; the number is about an eighth. Studio's row is `size.control`
  (28) and its slider and number were already in those proportions (36% and 15%, a 2
  pixel rail, a 10 pixel handle), but its fields were 28 tall in a 28 row, so stacked
  fields shared an edge and a column of numbers read as one box with lines in it. A
  field in a section is now `size.controlSmall` (24) in the same 28 row. No token
  changed value.
- **A section that is either on or off leads with a `Switch`** (`Section lead`), as an
  effect does. A `Checkbox` says a thing is true; a `Switch` says a thing is running.

### Measured against DaVinci Resolve

Resolve 21's Edit page and Studio's Edit workspace, each captured at the same window
width and measured in points. Resolve is the reference for where things go and how
large they are relative to each other; none of Studio's colours, type or token values
were changed to match it. "Kept" means the difference is Studio's own design and was
left alone on purpose.

Eight things changed and the rest were kept.

| What | Resolve | Studio | Decision |
|---|---|---|---|
| Parameter row pitch | 19 | 24.5 (`size.control`) | Kept: Studio's one control height |
| Field height in a row | 15, so 4 of air | was 24.5, none | **Changed**: 21 (`size.controlSmall`) in the same row (`rows-compact`) |
| Slider share of the panel | 32% (104 of 321) | 36% (125 of 350) | Kept: within a few points |
| Slider rail and handle | 1.5 and 7 | 1.75 and 8.75 | Kept: already brought down from a 4 and 14 that read as a volume control |
| Number field share | 13% (41) | 15% (52) | Kept: holds 1600.0 without clipping |
| Label | right aligned against the control | left aligned in a fixed column | Kept: every `Field` in the product is left aligned, and one panel differing would be the inconsistency |
| Reset | every row, far right, dim until needed | every row, far right, hidden until needed | **Changed**: always there, dim while there is nothing to put back. A control that appears only after a value has moved is one nobody knows is there |
| Number fields | press and drag sideways to change the value; click to type | type only | **Added**: a `NumberInput` given a `step` scrubs, one step a pixel, committed once on release like a slider's drag. A press that does not move is still a click |
| Toolbar groups | hairlines between groups of tools that do different jobs | one row, groups told apart by gaps alone | **Added**: `ToolbarRule`, in the timeline toolbar after the timecode and between fit and zoom |
| Keyframe control | a diamond at the end of the row and of the section heading | none | **Added**: a diamond at the end of the Transform heading, beside the reset, empty or solid as Resolve's is |
| Effect on/off | a switch leading the section heading | the same (`Section lead`) | Already matched |
| Transport | five buttons centred under the picture, 24 apart | five, centred, 30 apart, play filled | Kept: the filled play is the one primary control on the page |
| Timeline zoom | minus, a 55 rail, plus, right of the tools | minus, a 76 rail, plus, far right | Kept |
| Workspace switch | a bar along the bottom, 24 tall, the current page underlined | a bar along the bottom, 38 tall, a segmented control | **Changed**: three icons at the left of the top bar, so the bottom edge belongs to the panels |
| Tools dialog | an area's switch and its tools in one column read as one list | the same fault | **Changed**: tools sit a step in under their area |

#### Panel by panel

Every panel of the Edit page in both, captured from the running applications at the same
window width and measured in points. "Kept" is a difference that is Studio's own design.

| Panel | Part | Resolve | Studio | Decision |
|---|---|---|---|---|
| Bin | Thumbnails across a 350 point panel | four, 55 wide | two, 160 wide | **Changed**: a thumbnail size slider, from the full size down to about a third, which fits five across |
| Bin | Where the view, search and sort controls are | a row along the top | a row along the bottom | Kept: Premiere's place for them, and the bin's tabs have the top |
| Bin | What a tile says | a name, cut short | a name and a duration | Kept: the duration is why the tile is wider |
| Bin | Which tile is chosen | an outline in the accent | the same | Already matched |
| Viewer | Timecodes | in the header, left and right | in the transport row, left and right | Kept: one row less, the same two ends |
| Viewer | Transport | five buttons centred, 24 apart, 14 glyphs | five centred, 30 apart, 12 glyphs, play filled | Kept |
| Timeline | Toolbar height | 37 | 38 | Already matched |
| Timeline | Playhead timecode | 16 point, over the track headers | 11 point, first in the toolbar | Kept: Studio's one size of numeric text |
| Timeline | Tool groups | ruled apart | gaps only | **Changed**: `ToolbarRule` |
| Timeline | Zoom | minus, 55 rail, plus | minus, 76 rail, plus | Kept |
| Timeline | Ruler labels | left of their tick, 7 point | the same, 9 point | Already matched |
| Timeline | Track header width | 200 | 140 | Kept: Studio's has a name and two switches, Resolve's five |
| Timeline | Track header icons | 9 glyphs, 21 apart | 11 glyphs, 23 apart | Already matched |
| Timeline | Keyframes on a clip | diamonds along the clip | the same | Added with keyframes |
| Inspector | Rows, sliders, fields, resets | see the next table | | Three changed |
| Inspector | Tabs | six, icon over label, underlined | three, labels, segmented | Kept: three is few enough to read |
| Inspector | Section on and off | a switch leading the heading | the same | Already matched |
| Audio tab | Rows | the same row as picture | the same row as picture | Already matched: one `Param` for both |
| Bottom bar | Workspace switch | centred, 24 tall, underline | centred, 38 tall, segmented | Kept |
| Bottom bar | What else is on it | project and settings buttons, right | the project's path, right | Kept |
| Dialogs | Tools list | n/a | an area's switch read as one more tool | **Changed**: tools sit a step in |

#### A slider row, part by part

Both measured from a capture of the running application at the same window width, in
points. The last column is what makes two rows look alike or not: each part as a share
of the thing beside it, which is what the eye compares.

| Part | Resolve | Studio | As a proportion |
|---|---|---|---|
| Row pitch | 19.2 | 24.5 | |
| Rail length | 103.7 | 126 | 5.4 and 5.1 row pitches |
| Rail thickness | 1.2 | 1.75 | |
| Handle diameter | 6.9 | 8.75 | 36% of the row pitch in both; 6.7% and 6.9% of the rail |
| Rail to number field | 4.2 | 7.4 | |
| Number field width | 41 | 51.6 | rail is 2.5 and 2.4 fields long |
| Number field height | 14.6 | 21 | 76% and 86% of the row pitch (was 100%) |
| Field to first icon | 22 | 17.5 | |
| Icon glyph | 10 | 9.6 | |
| Icon to panel edge | 16 | 16.6 | |
| Track header icon pitch | 21 | 23 | |
| Track header icon glyph | 9 | 11 | |

Studio's row is a quarter larger all round, which is its own control height, and inside
that the parts are in Resolve's proportions to within a few percent. The one part that
was not, the field filling its row, is the one that was changed.

A row reads towards its slider. The name is set against the slider's start and the
number against its end, with no box round the number until the pointer is on it or it
is being typed in, which is how Premiere's Lumetri rows are built. Units are not part
of a name: `Param` takes a `unit` and says it on hover and to a screen reader. Rows sit
`space.5` in from their section's title, so the titles of a panel share one edge and
each one's rows are seen to belong to it.

### Workspaces

The top bar is the window's only bar, so the panels run to the bottom edge. It carries
the page switch at its left: three icons, each named by its tooltip, for Edit (every
panel), Color and Assistant (the conversation down the left at a quarter of the window,
the viewer and the timeline beside it). What just happened and what is rendering are
written at its right, beside the commands. Each workspace keeps its own saved arrangement
(`src/workspace/layout.ts`). Measured in the built application at a 1400 point window: the conversation is 350 points wide, a quarter of the window and one to three against the rest, and runs the full height under the top bar; beside it are the viewer and the timeline and nothing else. The same two are in the native Workspace menu
(Cmd+Shift+1 and Cmd+Shift+2), with Assistant Tools under them.

Stacking is `src/theme/layers.ts`, not a theme: `--z-raised`, `--z-sticky`, `--z-overlay`,
reached as `z-raised`, `z-sticky`, `z-overlay`. How things stack is a fact about the
interface rather than a look, and a theme that could reorder it would only be a way to
break it. Dialogs are deliberately absent from the scale: they are real `<dialog>`
elements, so the browser puts them and their backdrop in the top layer.

## Type

The system's interface face (San Francisco on a Mac), for text, numbers and timecode alike, with tabular figures on numbers; Geist is bundled for the wordmark only. The scale is four sizes and it is closed:

| Size | Role | Used for |
|---|---|---|
| 11 | `caption` | what annotates something else: column headings, hints, status text |
| 12 | `label` | the interface itself: every control, row, field, tab and timecode |
| 13 | `body`, `title` | prose meant to be read in sentences, and the project's name |
| 20 | `timecodeDisplay` | the one large readout |

Almost everything in an editor is 12, and `Panel` sets it. Hierarchy inside a panel comes
from colour (primary, secondary, tertiary) and the two weights (400, 500), never from a
size picked for the occasion: that is how a list ends up with a 13px name under a 12px
heading beside an 11px value. Mono is for timecode and number fields only; a value in a
table is sans with tabular figures.

## Surfaces

A theme colors regions differently. Every element marked `data-surface="<name>"` gets the
base colors merged with that surface's overrides from `theme.surfaces`:

Components keep using the same variables (`--color-surface-panel`, `--color-text-primary`)
and the same utilities (`bg-panel`, `text-fg`); the surface decides their values. Mark a
new region with `<Panel surface="...">`, `<Well>`, `<Section surface="well">` or
`data-surface` on any element; canvas code gets the resolved colors from
`surfaceColors(theme, "stage")` rather than from the DOM, which is why the timeline paints
stage colours whatever surface its panel is on.

Panel header strips follow the active panel: `PANEL_SURFACES` in
`src/workspace/PanelHeader.tsx` maps a panel id to a surface, because a header belongs to
the panel under it rather than to the frame around it. A panel listed in `HEADLESS` there
shows no strip at all, for a panel whose own toolbar already says what it is. Add a
panel's actions to the `makeHeaderActions` call in `Workspace.tsx`.

## Component rules

These keep every panel reading as one product. The gallery shows each rule.

1. **One control height.** Every button, input, select and segmented control is
   `size.control` tall. Only icon buttons inside dense rows (track headers, list items)
   use `size="small"`. `controlBase` in `src/ui/Button.tsx` holds the height, radius,
   focus ring, transition and disabled treatment every control shares; a new control
   spreads it rather than restating parts of it.
2. **Button hierarchy.** `solid` is the one primary action in a region, and it is white. `quiet` is the
   default action. `ghost` is for low-emphasis actions; square icon buttons are ghost.
   There is no fourth: a region that seems to need two solid buttons has two things
   claiming to be the main one, which is a layout problem rather than a variant problem.
   Toggles that are on show accent text on the accent wash. A control whose content is a
   block of layout rather than a label is a `PlainButton`.
3. **Disabled fades.** Disabled controls use `opacity.disabled` instead of a color, so
   they stay legible on any surface.
4. **Inputs.** `inputBase` in `src/ui/Field.tsx`: `surface.input` fill, no
   outline at rest, `border.strong` on hover, the one focus ring. Select triggers are the same
   `inputBase`, because a thing that sits beside an input has to read as its equal.
5. **Toolbars.** `PanelToolbar` at the top or bottom of a panel: `size.toolbar` tall, the
   panel inset at the sides, `space.2` between controls, `Gap` between groups. Prefer icon
   buttons with tooltips over text buttons. A bar draws no line against the body and
   takes no margin: its height already clears its controls from both edges.
6. **Wells.** A panel body that holds wells uses `PanelBody layout="wells"`. Wells never
   set their own margins.
7. **Lists.** Rows go in a `List`, and a row that can be picked is a `Row`. `Row` owns the
   hover fill, the selected fill and the selection marker (`edge` for a line in a list,
   `outline` for a tile); the caller's own class owns the grid, the padding and the
   radius, because a bin folder, a media row and an export choice differ there and nowhere
   else. Never restate selection in a panel's stylesheet.
8. **Overlays.** Menus, select lists, popovers and tooltips share one anatomy, in
   `src/ui/overlayStyles.ts` rather than in four stylesheets that drift apart a line at a
   time: the overlay surface, `radius.dialog`, `elevation.popover`, items `size.control`
   tall, a highlight fill instead of a focus ring, shortcuts in tertiary text on the
   right. Overlay rows take a highlight rather than a ring because the keyboard and the
   pointer move the same highlight, and a ring on top would say the same thing twice.
9. **Icon buttons always explain themselves.** `IconButton` requires a label, shown as a
   tooltip with the keyboard shortcut when there is one.
10. **Interaction fills are translucent, and they layer.** What a thing *is* comes from
    `color.surface.*`. What is *happening to it* comes from `color.state.*`. The state
    fills are translucent so one value is right over a bare row and over a raised button
    alike, which is what stops the two from drifting into separate ladders of opaque
    greys. Use the `state-hover` and `state-selected` utilities, which apply the fill as a
    background image so the resting fill underneath survives; `bg-hover` would replace it
    and show the panel through. Selection also carries `color.selection` on a border or
    outline, never a different fill per panel.
11. **A panel switches views with one control, in one place.** A centred `Segmented`
    (`align="center"`) in the panel's header bar. The bin choosing a bin and the
    properties panel choosing Inspector or Transform are the same question, so they are
    the same control; a filled pill on one side of the window and underlined text on the
    other is two design languages for one idea.
12. **No hints.** A panel does not explain itself in a line of small text under a
    control. If a control needs a sentence to be understood, the control is wrong; if it
    is disabled, its disabled state says so. Text in a panel is a label, a value or an
    empty state.
13. **Menus mirror the toolbar.** A context menu or overflow menu offers the same action
    with the same label, icon and shortcut as its button, so `chord()` from
    `src/keyboard.ts` writes every shortcut. A right click selects what is under the
    pointer before the menu opens. Destructive items use `tone: "danger"` and sit last,
    after a separator; a disabled item says why in its label when that is not obvious.

## Naming

The Tailwind class name is the token path, so there is one thing to learn rather than two:

| Token | CSS variable | Utility |
|---|---|---|
| `color.surface.panel` | `--color-surface-panel` | `bg-panel` |
| `color.text.secondary` | `--color-text-secondary` | `text-fg-muted` |
| `color.border.subtle` | `--color-border-subtle` | `border-edge` |
| `color.media.videoBand` | `--color-media-video-band` | `bg-media-video-band` |
| `space[4]` | `--space-4` | `p-4`, `gap-4` |
| `size.control` | `--size-control` | `h-control`, `size-control` |
| `radius.button` | `--radius-button` | `rounded-button` |
| `type.label` | `--type-label` | `text-label` |

In plain CSS, set type with the shorthand and tracking: `font: var(--type-label);
letter-spacing: var(--type-label-tracking);`. In TypeScript, read the object with
`useTheme()`; for canvas text use `canvasFont(theme, "canvas")`.

## Common changes

| To change | Edit |
|---|---|
| A colour's value, everywhere it is used | `ohm` in `primitives.ts` |
| Which colour a role uses | `color` in `themes/studio.ts`, and `surfaces` for per-region colors |
| Fonts | `font.ui` / `font.display` / `font.numeric`, plus `font.faces` |
| Type scale or weights | `type` roles |
| Density | `size` (control and bar heights) and `timeline.rowHeight` / `rulerHeight` |
| Corner shape | `radius` |
| Icon weight | `border.iconStroke`; icon drawings are in `src/ui/Icon.tsx` |
| How a control looks everywhere | its file in `src/ui/` |
| Adding a Tailwind utility name | `vocabulary.ts` and `tailwind.css`, together |

## Adding a theme

Usually, do not. Studio ships one theme and the registry exists because the canvas
painters and the gallery read a theme as an object rather than as the document's current
variables. A look that needs a new theme is usually a change to this one.

If a second is genuinely wanted: copy `themes/studio.ts`, change `id`, `name` and values,
and add it to `themes` in `themes/index.ts`. The gallery's theme picker appears by itself
once there is more than one.

## Adding a font

Put the files in `src/theme/fonts/`, import them in the theme file so Vite bundles them,
and list them in `font.faces`. The runtime loads faces before notifying subscribers, so
the timeline canvas repaints in the right font.

## Design gallery

Open `#gallery` (add it to the address in the browser preview) to see every color token, type role, spacing
step, radius, primitive, icon and the real timeline painter under the active theme. It
works in the desktop app and in the browser preview.

## Browser preview

Outside Tauri the UI installs a sample backend (`src/preview/`) with a fixed project and
bundled sample media, so `npm run dev` in any browser, or the hosted preview built with
`npm run build:preview`, shows the real interface. Editing, import and export are refused
with a clear message; selection, playback and layout work.
