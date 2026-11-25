// Canvas painting for the timeline. Reads geometry and the theme; never decides
// behaviour. Every color, size, alpha, dash and font here comes from the theme, so the
// timeline restyles with the rest of the app.

import { PLAIN, gainFactor, mediaIdOf } from "../clip";
import type { Clip } from "../bindings/Clip";
import type { ClipId } from "../bindings/ClipId";
import type { Project } from "../bindings/Project";
import type { TrackId } from "../bindings/TrackId";
import { timecode } from "../format";
import { canvasFont, type ColorRoles, type Theme } from "../theme";
import { IDENTITY, MILLI, units } from "../transform";
import { clipEnd, frameToX, pendingRows, shownSpan, tickStep, type Row, type View } from "./geometry";
import { transitionTitle } from "../transitions";
import { columnLevel, type Waveform } from "./peaks";
import type { Sequence } from "../bindings/Sequence";

/** A clip drawn somewhere other than where the document has it (drag preview). */
export interface Ghost {
  /** Null for a track the drop would create, previewed in the strip it will occupy. */
  trackId: TrackId | null;
  start: number;
  duration: number;
  name: string;
  kind: "video" | "audio";
  /** A 3D layer being dropped, drawn in the colour it will have. */
  scene?: boolean;
}

export interface Scene {
  theme: Theme;
  /** Colors of the surface the canvas sits on (normally the "stage" surface). */
  colors: ColorRoles;
  project: Project;
  sequence: Sequence;
  rows: Row[];
  view: View;
  width: number;
  height: number;
  playhead: number;
  selection: Set<ClipId>;
  /** The clips whose transition is what is selected, rather than the clips themselves. */
  transitions: Set<ClipId>;
  offline: Set<string>;
  /** The 3D layers whose movie is not drawn yet, each with the share of it that is. */
  bakes: ReadonlyMap<string, number>;
  /** Clips hidden because a ghost stands in for them. */
  lifted: Set<ClipId>;
  /** One entry per asset with sound; null for an asset that has none. */
  peaks: Map<string, Waveform | null>;
  ghosts: Ghost[];
}

export function draw(ctx: CanvasRenderingContext2D, scene: Scene) {
  const { theme, view, width, height, rows, sequence } = scene;
  const c = scene.colors;
  const m = theme.timeline;
  const rate = sequence.format.frameRate;
  const fps = Math.round(rate.num / rate.den);

  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = c.surface.base;
  ctx.fillRect(0, 0, width, height);

  // Rows, plus a strip for every track the ghosts say the drop will have to create.
  const pending = pendingRows(
    rows,
    scene.ghosts.filter((g) => g.trackId === null).map((g) => g.kind),
    m,
    height,
  );
  for (const row of [...rows, ...pending]) {
    ctx.fillStyle = row.track.locked ? c.surface.locked : c.surface.panel;
    ctx.fillRect(0, row.y, width, row.height);
  }

  // Ruler and grid
  const line = theme.border.width;
  const step = tickStep(fps, view.zoom, m.tickMinSpacing);
  const firstFrame = Math.floor(view.scrollX / view.zoom / step) * step;
  ctx.font = canvasFont(theme, "canvas");
  ctx.textBaseline = "middle";
  ctx.lineWidth = line;
  for (let f = firstFrame; frameToX(f, view) < width; f += step) {
    const x = Math.round(frameToX(f, view)) + line / 2;
    ctx.strokeStyle = c.border.subtle;
    ctx.beginPath();
    ctx.moveTo(x, m.rulerHeight);
    ctx.lineTo(x, height);
    ctx.stroke();
    ctx.strokeStyle = c.text.tertiary;
    ctx.beginPath();
    ctx.moveTo(x, m.rulerHeight - m.tickLength);
    ctx.lineTo(x, m.rulerHeight);
    ctx.stroke();
    ctx.fillStyle = c.text.secondary;
    const label = step < fps ? timecode(f, rate) : timecode(f, rate).slice(0, 8);
    ctx.fillText(label, x + m.tickLabelInset, (m.rulerHeight - m.tickLength / 2) / 2);
  }
  ctx.fillStyle = c.border.subtle;
  ctx.fillRect(0, m.rulerHeight - line, width, line);

  // Clips
  for (const row of rows) {
    for (const clip of row.track.clips) {
      drawClip(ctx, scene, row, clip, scene.lifted.has(clip.id) ? { alpha: m.alpha.lifted } : {});
    }
  }
  for (const ghost of scene.ghosts) {
    const row =
      ghost.trackId === null
        ? pending.find((r) => r.track.kind === ghost.kind)
        : rows.find((r) => r.track.id === ghost.trackId);
    if (!row) continue;
    const fake: Clip = {
      id: "ghost",
      name: ghost.name,
      start: ghost.start,
      duration: ghost.duration,
      enabled: true,
      link: null,
      transform: IDENTITY,
      ...PLAIN,
      source: ghost.scene
        ? { type: "scene", sceneId: "", sourceStart: 0 }
        : { type: "media", mediaId: "", sourceStart: 0 },
    };
    drawClip(ctx, scene, row, fake, { ghost: true });
  }

  // Playhead: a line and a pentagon marker in the ruler.
  const px = Math.round(frameToX(scene.playhead, view)) + m.playheadWidth / 2;
  if (px >= 0 && px <= width) {
    const half = m.playheadHead;
    ctx.strokeStyle = c.playhead;
    ctx.lineWidth = m.playheadWidth;
    ctx.beginPath();
    ctx.moveTo(px, m.playheadTop);
    ctx.lineTo(px, height);
    ctx.stroke();
    ctx.fillStyle = c.playhead;
    ctx.beginPath();
    const top = m.playheadTop;
    ctx.moveTo(px - half, top);
    ctx.lineTo(px + half, top);
    ctx.lineTo(px + half, top + half * 1.4);
    ctx.lineTo(px, top + half * 2.4);
    ctx.lineTo(px - half, top + half * 1.4);
    ctx.closePath();
    ctx.fill();
  }
}

function drawClip(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  row: Row,
  clip: Clip,
  opts: { alpha?: number; ghost?: boolean },
) {
  const { theme } = scene;
  const c = scene.colors;
  const m = theme.timeline;
  // Drawn to the cut a transition was put on, not to where the document holds the
  // edit (`shownSpan`). A ghost is already where it is to be drawn.
  const shown = opts.ghost ? { start: clip.start, end: clipEnd(clip) } : shownSpan(row.track.clips, clip);
  const x0 = frameToX(shown.start, scene.view);
  const x1 = frameToX(shown.end, scene.view);
  // Where the clip's first frame is, for what is placed by the clip's own clock.
  const origin = frameToX(clip.start, scene.view);
  if (x1 < 0 || Math.min(x0, origin) > scene.width) return;
  const kind = opts.ghost
    ? row.track.kind
    : (scene.project.media.find((media) => media.id === mediaIdOf(clip.source))?.kind ?? row.track.kind);
  const isAudioTrack = row.track.kind === "audio";
  // A 3D layer is only ever on a video track, and is told from footage by its own colour.
  const isScene = clip.source.type === "scene";
  const fill = isAudioTrack ? c.media.audio : isScene ? c.media.scene : kind === "image" ? c.media.image : c.media.video;
  const band = isAudioTrack
    ? c.media.audioBand
    : isScene
      ? c.media.sceneBand
      : kind === "image"
        ? c.media.imageBand
        : c.media.videoBand;
  // How much of its movie is drawn, for a layer whose movie is not yet: the viewer cannot
  // show it until it is, and the clip says so rather than leaving a blank to be puzzled by.
  const baked = isScene && !opts.ghost && clip.source.type === "scene" ? scene.bakes.get(clip.source.sceneId) : undefined;
  const y = row.y + m.clipInset;
  const h = row.height - 2 * m.clipInset;
  // Air between butted clips keeps every cut visible.
  const w = Math.max(1, x1 - x0 - m.clipGap);
  // With its transition picked, the clip is not outlined: the transition is.
  const selected = scene.selection.has(clip.id) && !scene.transitions.has(clip.id) && !opts.ghost;
  const disabled = !clip.enabled || !row.track.enabled;
  const baseAlpha = opts.alpha ?? (disabled ? m.alpha.disabled : 1);

  ctx.save();
  // Held back while it has no picture to show; the name and the progress stay at full.
  ctx.globalAlpha = baked === undefined ? baseAlpha : baseAlpha * m.alpha.baking;
  ctx.fillStyle = fill;
  roundRect(ctx, x0, y, w, h, theme.radius.clip);
  ctx.fill();
  ctx.globalAlpha = baseAlpha;

  if (isAudioTrack && !opts.ghost) drawWaveform(ctx, scene, clip, x0, w, y, h, origin);
  if (!opts.ghost) drawFades(ctx, scene, clip, band, x0, w, y, h, baseAlpha);
  if (!opts.ghost) drawKeyframes(ctx, scene, clip, x0, w, y, h, origin);

  // A darker band along the top carries the name. Darker and not lighter: white type at
  // this size needs a ground it can hold against, and a vivid fill does not give it one.
  ctx.fillStyle = band;
  ctx.globalAlpha = baseAlpha * m.alpha.band;
  roundRect(ctx, x0, y, w, m.clipBand, theme.radius.clip);
  ctx.fill();
  ctx.globalAlpha = baseAlpha;

  const mediaId = mediaIdOf(clip.source);
  if (mediaId && scene.offline.has(mediaId)) {
    ctx.fillStyle = c.status.danger;
    ctx.fillRect(x0, y, w, m.offlineStripe);
  }

  if (baked !== undefined) drawBakeProgress(ctx, scene, baked, x0, w, y + h);

  const inset = m.clipLabelInset;
  if (w > inset * 5) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(x0 + inset, y, w - 2 * inset, h);
    ctx.clip();
    ctx.fillStyle = c.text.onMedia;
    ctx.font = canvasFont(theme, "canvas");
    ctx.textBaseline = "middle";
    let labelX = x0 + inset;
    if (isScene) {
      const size = theme.space[6];
      drawCube(ctx, labelX, y + m.clipBand / 2, size, c.text.onMedia, theme.border.width);
      labelX += size + theme.space[3];
    }
    // A retimed clip says so beside its name, as a percentage, because nothing else
    // about how it is drawn tells a clip at half speed from one twice as long.
    const speed = clip.speed === MILLI ? "" : `  ${Math.round(units(clip.speed) * 100)}%`;
    const baking = baked === undefined ? "" : baked > 0 ? `  baking ${Math.round(baked * 100)}%` : "  baking";
    ctx.fillText(clip.name + speed + baking, labelX, y + m.clipBand / 2);
    ctx.restore();
  }

  if (selected || opts.ghost) {
    const stroke = opts.ghost ? m.ghostWidth : m.selectionWidth;
    ctx.globalAlpha = 1;
    ctx.strokeStyle = c.selection;
    ctx.lineWidth = stroke;
    if (opts.ghost) ctx.setLineDash(m.ghostDash);
    roundRect(ctx, x0 + stroke / 2, y + stroke / 2, w - stroke, h - stroke, theme.radius.clip);
    ctx.stroke();
  }
  // Last, and from where the transition begins rather than where this clip is drawn
  // from, so it lies across the cut and over the end of the clip before.
  if (!opts.ghost && clip.transitionIn && clip.fadeIn > 0) {
    drawTransition(ctx, scene, clip, origin, clip.fadeIn * scene.view.zoom, y + m.clipBand, y + h, baseAlpha);
  }
  ctx.restore();
}

/**
 * How far a 3D layer's movie has got: a bar along the foot of the clip, the share that
 * is drawn lit and the rest as a faint track, so it reads as progress and not as a stripe.
 */
function drawBakeProgress(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  fraction: number,
  x0: number,
  w: number,
  bottom: number,
) {
  const { theme } = scene;
  const m = theme.timeline;
  const top = bottom - m.bakeBar;
  ctx.save();
  ctx.fillStyle = scene.colors.text.onMedia;
  ctx.globalAlpha = m.alpha.fade * m.alpha.baking;
  ctx.fillRect(x0, top, w, m.bakeBar);
  ctx.globalAlpha = 1;
  ctx.fillRect(x0, top, w * Math.min(1, Math.max(0, fraction)), m.bakeBar);
  ctx.restore();
}

/**
 * The cube the 3D layer has everywhere else (`Icon` `cube`), drawn on the canvas: a
 * hexagon with the three edges that meet at its near corner. `size` is its width and
 * height, and `x` its left edge.
 */
function drawCube(
  ctx: CanvasRenderingContext2D,
  x: number,
  cy: number,
  size: number,
  colour: string,
  lineWidth: number,
) {
  // The icon's own 16 unit grid, from (2.5, 2) to (13.5, 14), scaled to `size`.
  const unit = size / 12;
  const at = (gx: number, gy: number) => [x + (gx - 2.5) * unit, cy + (gy - 8) * unit] as const;
  ctx.save();
  ctx.strokeStyle = colour;
  ctx.lineWidth = lineWidth;
  ctx.lineJoin = "round";
  ctx.beginPath();
  const outline = [at(8, 2), at(13.5, 5), at(13.5, 11), at(8, 14), at(2.5, 11), at(2.5, 5)] as const;
  ctx.moveTo(...outline[0]);
  for (const point of outline.slice(1)) ctx.lineTo(...point);
  ctx.closePath();
  ctx.moveTo(...at(2.5, 5));
  ctx.lineTo(...at(8, 8));
  ctx.lineTo(...at(13.5, 5));
  ctx.moveTo(...at(8, 8));
  ctx.lineTo(...at(8, 14));
  ctx.stroke();
  ctx.restore();
}

/**
 * A clip's fades, as the corner each takes out of it: a wedge from full height at the
 * clip's edge down to nothing where the fade ends, which is the shape of the level over
 * that stretch turned upside down. Drawn in the band's tone, under the name band, so a
 * faded clip reads as the same clip with its corners eased rather than as something
 * laid on top of it.
 */
function drawFades(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  clip: Clip,
  tone: string,
  x0: number,
  w: number,
  y: number,
  h: number,
  baseAlpha: number,
) {
  if (clip.fadeIn === 0 && clip.fadeOut === 0) return;
  const m = scene.theme.timeline;
  const top = y + m.clipBand;
  const bottom = y + h;
  ctx.save();
  ctx.beginPath();
  ctx.rect(x0, top, w, bottom - top);
  ctx.clip();
  ctx.globalAlpha = baseAlpha * m.alpha.fade;
  ctx.fillStyle = tone;
  if (clip.fadeIn > 0 && clip.transitionIn) {
    // Drawn by `drawClip`, over both clips, once everything else is down.
  } else if (clip.fadeIn > 0) {
    const reach = Math.min(w, clip.fadeIn * scene.view.zoom);
    ctx.beginPath();
    ctx.moveTo(x0, top);
    ctx.lineTo(x0 + reach, top);
    ctx.lineTo(x0, bottom);
    ctx.closePath();
    ctx.fill();
  }
  if (clip.fadeOut > 0) {
    const reach = Math.min(w, clip.fadeOut * scene.view.zoom);
    ctx.beginPath();
    ctx.moveTo(x0 + w, top);
    ctx.lineTo(x0 + w - reach, top);
    ctx.lineTo(x0 + w, bottom);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

/**
 * A transition into a clip, as a plate laid over the stretch of the clip it lasts for:
 * lighter than the clip, outlined, with the two shots crossing in it and its name, the
 * way every editor shows that a cut has something on it and gives it somewhere to be
 * clicked. An upright marks the cut it was put on when that is not the clip's edge.
 */
function drawTransition(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  clip: Clip,
  x0: number,
  reach: number,
  top: number,
  bottom: number,
  baseAlpha: number,
) {
  const { theme } = scene;
  const m = theme.timeline;
  const ink = scene.colors.text.onMedia;
  const line = theme.border.width;
  const picked = scene.transitions.has(clip.id);
  const [x, y, w, h] = [x0 + line / 2, top + line / 2, reach - line, bottom - top - line];
  if (w <= 0 || h <= 0) return;
  ctx.save();
  ctx.globalAlpha = baseAlpha * m.alpha.transition;
  ctx.fillStyle = ink;
  roundRect(ctx, x, y, w, h, theme.radius.clip);
  ctx.fill();
  ctx.clip();
  ctx.strokeStyle = ink;
  ctx.lineWidth = line;
  ctx.globalAlpha = baseAlpha * m.alpha.fade;
  ctx.beginPath();
  ctx.moveTo(x, y);
  ctx.lineTo(x + w, y + h);
  ctx.moveTo(x, y + h);
  ctx.lineTo(x + w, y);
  const cut = clip.transitionIn ? clip.transitionIn.cut * scene.view.zoom : 0;
  if (cut > 0 && cut < reach) {
    ctx.moveTo(x0 + cut, y);
    ctx.lineTo(x0 + cut, y + h);
  }
  ctx.stroke();
  const inset = m.clipLabelInset;
  if (clip.transitionIn && w > inset * 6) {
    ctx.globalAlpha = baseAlpha;
    ctx.fillStyle = ink;
    ctx.font = canvasFont(theme, "canvas");
    ctx.textBaseline = "bottom";
    ctx.fillText(transitionTitle(clip.transitionIn.kind), x + inset, y + h - inset / 2);
  }
  ctx.restore();
  ctx.save();
  ctx.globalAlpha = picked ? 1 : baseAlpha * m.alpha.fade;
  ctx.strokeStyle = picked ? scene.colors.selection : ink;
  ctx.lineWidth = picked ? m.selectionWidth : line;
  const half = ctx.lineWidth / 2;
  roundRect(ctx, x0 + half, top + half, reach - 2 * half, bottom - top - 2 * half, theme.radius.clip);
  ctx.stroke();
  ctx.restore();
}

/**
 * A diamond along the foot of the clip at each keyframe, the mark every editor uses,
 * in the text colour so it reads against the clip whatever colour the track is.
 */
function drawKeyframes(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  clip: Clip,
  x0: number,
  w: number,
  y: number,
  h: number,
  origin: number,
) {
  if (clip.keyframes.length === 0) return;
  const half = scene.theme.space[2];
  const centre = y + h - half - scene.theme.space[1];
  ctx.save();
  ctx.beginPath();
  ctx.rect(x0, y, w, h);
  ctx.clip();
  ctx.fillStyle = scene.theme.color.text.primary;
  for (const key of clip.keyframes) {
    // On the middle of the frame it is set at, not on its leading edge.
    const x = origin + (key.at + 0.5) * scene.view.zoom;
    ctx.beginPath();
    ctx.moveTo(x, centre - half);
    ctx.lineTo(x + half, centre);
    ctx.lineTo(x, centre + half);
    ctx.lineTo(x - half, centre);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

/**
 * The clip's sound, as one vertical line per pixel column, mirrored about the centre of
 * the body below the name band. `columnLevel` decides what each column shows.
 */
function drawWaveform(
  ctx: CanvasRenderingContext2D,
  scene: Scene,
  clip: Clip,
  x0: number,
  w: number,
  y: number,
  h: number,
  /** Where the clip's first frame is, which is not `x0` on a clip a transition leads into. */
  origin: number,
) {
  const mediaId = mediaIdOf(clip.source);
  const wave = mediaId ? scene.peaks.get(mediaId) : undefined;
  if (!wave || wave.levels.length === 0) return;
  const m = scene.theme.timeline;
  const body = h - m.clipBand;
  const half = body / 2 - m.waveInset;
  if (half <= 0) return;

  const rate = scene.sequence.format.frameRate;
  const fps = rate.num / rate.den;
  const level = gainFactor(clip.gain);
  const middle = y + m.clipBand + body / 2;
  // Only the columns on screen: a clip can be far wider than the canvas.
  const from = Math.max(0, Math.floor(x0));
  const to = Math.min(scene.width, Math.ceil(x0 + w));

  ctx.save();
  ctx.beginPath();
  ctx.rect(x0, y + m.clipBand, w, body);
  ctx.clip();
  ctx.fillStyle = scene.colors.media.audioWave;
  ctx.beginPath();
  for (let x = from; x < to; x += 1) {
    const loudest = columnLevel(wave, clip.source.sourceStart, x - origin, scene.view.zoom, fps, units(clip.speed));
    // Drawn at the level the clip plays at, not the level it was recorded at, so
    // turning a clip down is something you can see happen. Stopped at the top of the
    // row: a boost past full scale is clipped in the drawing as it would be in the ear.
    // A hairline through silence, so the clip reads as sound that happens to be quiet
    // rather than as a clip whose waveform failed to load.
    const reach = Math.max(Math.min(1, (loudest / 255) * level) * half, 0.5);
    ctx.rect(x, middle - reach, 1, reach * 2);
  }
  ctx.fill();
  ctx.restore();
}

function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  const radius = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, radius);
}
