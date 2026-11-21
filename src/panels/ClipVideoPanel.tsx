import { CurveEditor } from "../ui/CurveEditor";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import type { Clip } from "../bindings/Clip";
import type { EditCommand } from "../bindings/EditCommand";
import type { Effect } from "../bindings/Effect";
import type { EffectKind } from "../bindings/EffectKind";
import type { Rgb } from "../bindings/Rgb";
import type { Track } from "../bindings/Track";
import { colorAt, effectOf, frameInClip, transformAt } from "../clip";
import type { BlendMode } from "../bindings/BlendMode";
import type { MaskShape } from "../bindings/MaskShape";
import type { SourceSpace } from "../bindings/SourceSpace";
import { moveClips, removeEffect, removeKeyframes, setBlend, setEffect, setKeyframe, type TransformPatch } from "../edits";
import { ipc } from "../ipc";
import { isBrowserPreview } from "../preview/mode";
import { useDocument, useViewport, useStatus, useActiveSequence } from "../store";
import { findClip } from "../timeline/geometry";
import { IDENTITY, MILLI, isIdentity, milli, units } from "../transform";
import { Button, Checkbox, EmptyState, Field, IconButton, Note, NumberInput, Param, Section, Select, Switch, TextArea, Value, type SelectOption } from "../ui";
import { FadeSection, SectionReset, SpeedSection, type Selected } from "./ClipSections";
import "./clip-video.css";

/** Percentages are what the UI shows; the document keeps plain factors in thousandths. */
const asPercent = (value: number) => Math.round(units(value) * 100);
const fromPercent = (value: number) => milli(value / 100);

/** A grade that changes nothing, which is what the sliders start from. */
const NEUTRAL_COLOR = { type: "color", brightness: 0, contrast: MILLI, saturation: MILLI, gamma: MILLI } as const;
/** Studio green, the usual backdrop, with a middling reach. */
const DEFAULT_KEY = { type: "chromaKey", color: { r: 0, g: 177, b: 64 }, similarity: 150, blend: 50 } as const;
/** A curve that changes nothing. */
const FLAT = { shadows: 0, midtones: 0, highlights: 0 } as const;
const NEUTRAL_CURVES: Extract<Effect, { type: "curves" }> = { type: "curves", ...FLAT, red: FLAT, green: FLAT, blue: FLAT };
/** A diamond in the middle of the picture: four points to start moving from. */
const DEFAULT_POLYGON = [
  { x: 500, y: 150 },
  { x: 850, y: 500 },
  { x: 500, y: 850 },
  { x: 150, y: 500 },
];
/** As `MIN_MASK_POINTS` and `MAX_MASK_POINTS` in the core. */
const POINT_LIMITS = { min: 3, max: 16 } as const;
/** The middle half of the picture, with a hard edge. */
const DEFAULT_MASK: Extract<Effect, { type: "mask" }> = { type: "mask", shape: "ellipse", points: [], x: 500, y: 500, width: 500, height: 500, feather: 0, invert: false };

/** In the order every editor lists them: the darkening ones, the lightening ones, then the rest. */
const BLENDS: SelectOption[] = [
  { value: "normal", label: "Normal" },
  { value: "darken", label: "Darken" },
  { value: "multiply", label: "Multiply" },
  { value: "lighten", label: "Lighten" },
  { value: "screen", label: "Screen" },
  { value: "add", label: "Add" },
  { value: "overlay", label: "Overlay" },
  { value: "softLight", label: "Soft light" },
  { value: "difference", label: "Difference" },
];

const SHAPES: SelectOption[] = [
  { value: "ellipse", label: "Ellipse" },
  { value: "rectangle", label: "Rectangle" },
  { value: "polygon", label: "Drawn, point by point" },
];

/** What the footage was shot in. Rec. 709 is what the sequence is, so it is no effect at all. */
const SPACES: SelectOption[] = [
  { value: "rec709", label: "Rec. 709 (no conversion)" },
  { value: "rec2020Hlg", label: "HDR, HLG (phones)" },
  { value: "rec2020Pq", label: "HDR, PQ (HDR10)" },
  { value: "rec2020", label: "Rec. 2020" },
  { value: "rec601Ntsc", label: "Rec. 601 NTSC" },
  { value: "rec601Pal", label: "Rec. 601 PAL" },
];

/** White, centred, a comfortable title size, with no plate behind it. */
/** Stands for no font named, since a select cannot hold an empty value. */
const DEFAULT_FONT = "default";

// Asked for once: what is installed does not change while the application runs.
let installedFonts: Promise<string[]> | null = null;

/** The installed font families, empty until they have been read and in the browser. */
function useFonts(): string[] {
  const [fonts, setFonts] = useState<string[]>([]);
  useEffect(() => {
    if (isBrowserPreview) return;
    installedFonts ??= ipc.fontFamilies().catch(() => []);
    let current = true;
    void installedFonts.then((list) => current && setFonts(list));
    return () => {
      current = false;
    };
  }, []);
  return fonts;
}

function fontOptions(fonts: string[], chosen: string | undefined) {
  const families = chosen && !fonts.includes(chosen) ? [chosen, ...fonts] : fonts;
  return [
    { value: DEFAULT_FONT, label: "Default" },
    ...families.map((family) => ({ value: family, label: family })),
  ];
}

const DEFAULT_TEXT = { type: "text", text: "Title", size: 80, color: { r: 255, g: 255, b: 255 }, x: 500, y: 500, plate: 0 } as const;

/**
 * A clip's picture: where it sits, how opaque it is, how it comes and goes, how fast it
 * plays, and what is done to it.
 *
 * The order is the order of the questions an editor asks of a shot, and near enough
 * the order the render applies them in. Only clips on video tracks have any of this;
 * the sound half of a linked pair is on the Audio tab.
 */
export function ClipVideoBody() {
  const snapshot = useDocument((s) => s.snapshot);
  const selection = useViewport((s) => s.selection);
  const sequence = useActiveSequence();
  if (!snapshot?.project || !sequence) return null;

  const selected = selection
    .map((id) => findClip(sequence, id))
    .filter((f): f is { clip: Clip; track: Track } => f !== null);
  const video = selected.filter((e) => e.track.kind === "video");

  if (selected.length === 0) return <EmptyState>Select a clip to move, grade or retime its picture.</EmptyState>;
  if (video.length === 0) {
    return (
      <Section title="Video">
        <Note>Sound has no picture to change.</Note>
      </Section>
    );
  }
  const chosen: Selected = {
    clip: video[0]!.clip,
    ids: video.map((e) => e.clip.id),
    clips: video.map((e) => e.clip),
    locked: video.some((e) => e.track.locked),
  };
  return (
    <>
      {/* Keyed by the clip: whether its zoom is linked is remembered per clip shown, and
          must not carry over from the last one, where it might have been the other way. */}
      <TransformSection key={chosen.clip.id} {...chosen} />
      <CompositeSection {...chosen} />
      <FadeSection
        {...chosen}
        rate={sequence.format.frameRate}
        follows={video[0]!.track.clips.some((c) => c.start + c.duration === chosen.clip.start)}
      />
      <SpeedSection {...chosen} />
      <ColorSection {...chosen} />
      <CurvesSection {...chosen} />
      <DetailSection {...chosen} />
      <KeySection {...chosen} />
      <MaskSection {...chosen} />
      <TextSection {...chosen} />
      <LutSection {...chosen} />
      <CorrectionSection {...chosen} />
      <PreviewNote clip={chosen.clip} count={video.length} />
    </>
  );
}

function TransformSection({ clip, clips, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  const fail = useStatus((s) => s.fail);
  const playhead = useViewport((s) => s.playhead);
  // What the clip is doing where the playhead is. For a clip that sits still that is
  // its one transform; for one with keyframes it is what they give at this frame, and
  // a change made here is made at this frame.
  const frame = frameInClip(clip, playhead);
  const t = transformAt(clip, frame - clip.start);
  const keyed = clip.keyframes.length > 0;
  const onKey = clip.keyframes.some((k) => k.at === frame - clip.start);
  // A tool setting rather than part of the document: Premiere keeps a Uniform Scale box
  // per clip, but nothing downstream cares, and one checkbox is one less thing to migrate.
  const [uniform, setUniform] = useState(t.scale.x === t.scale.y);
  const change = (patch: TransformPatch) => void runAll(edit, editAll, moveClips(clips, playhead, patch)).catch(fail);
  const scaleTo = (x: number, y: number) => change({ scale: { x, y } });
  // Everything but opacity, which is the next section's.
  const moved = !isIdentity({ ...t, opacity: MILLI });

  return (
    <Section
      title="Transform"
      action={
        <>
          {/* Where Resolve and Premiere put it: at the end of the heading, beside the
              reset. Empty when the playhead is between keyframes, solid when on one. */}
          <IconButton
            size="small"
            icon={onKey ? "keyframeOn" : "keyframe"}
            label={onKey ? "Remove the keyframe at the playhead" : "Add a keyframe at the playhead"}
            pressed={onKey}
            disabled={locked}
            onClick={() => void edit(onKey ? removeKeyframes(clip.id, frame) : setKeyframe(clip.id, frame, {})).catch(fail)}
          />
          <SectionReset
            label={keyed ? "Remove every keyframe" : "Reset transform"}
            show={!locked && (keyed || moved)}
            onClick={() =>
              keyed ? void edit(removeKeyframes(clip.id, null)).catch(fail) : change({ ...IDENTITY, opacity: t.opacity })
            }
          />
        </>
      }
    >
      {onKey && (
        <Field label="Ease out">
          {/* On the keyframe the playhead is at, since it is that keyframe's to have:
              how the picture leaves it for the next. */}
          <Switch
            checked={clip.keyframes.find((k) => k.at === frame - clip.start)?.ease === "smooth"}
            disabled={locked}
            ariaLabel="Leave this keyframe gently and arrive at the next gently"
            onChange={(smooth) => void edit(setKeyframe(clip.id, frame, { ease: smooth ? "smooth" : "linear" })).catch(fail)}
          />
        </Field>
      )}
      <Param
        label={uniform ? "Scale" : "Scale X"}
        unit="%"
        value={asPercent(t.scale.x)}
        min={1}
        max={10000}
        // Up to a four times punch in. Further than that is typed.
        sliderMin={10}
        sliderMax={400}
        step={1}
        resetTo={100}
        disabled={locked}
        onCommit={(x) => scaleTo(fromPercent(x), uniform ? fromPercent(x) : t.scale.y)}
      />
      {!uniform && (
        <Param
          label="Scale Y"
          unit="%"
          value={asPercent(t.scale.y)}
          min={1}
          max={10000}
          sliderMin={10}
          sliderMax={400}
          step={1}
          resetTo={100}
          disabled={locked}
          onCommit={(y) => scaleTo(t.scale.x, fromPercent(y))}
        />
      )}
      <Field label="Link scale">
        <Checkbox
          checked={uniform}
          disabled={locked}
          ariaLabel="Scale width and height together"
          onChange={(on) => {
            setUniform(on);
            if (on && t.scale.y !== t.scale.x) scaleTo(t.scale.x, t.scale.x);
          }}
        />
      </Field>
      <Field label="Position">
        <div className="clip-pair">
          <NumberInput
            value={units(t.position.x)}
            precision={1}
            disabled={locked}
            ariaLabel="Position X"
            onCommit={(x) => change({ position: { x: milli(x), y: t.position.y } })}
          />
          <NumberInput
            value={units(t.position.y)}
            precision={1}
            disabled={locked}
            ariaLabel="Position Y"
            onCommit={(y) => change({ position: { x: t.position.x, y: milli(y) } })}
          />
        </div>
      </Field>
      <Param
        label="Rotation"
        unit="°"
        value={units(t.rotation)}
        min={-360}
        max={360}
        sliderMin={-180}
        sliderMax={180}
        step={1}
        precision={1}
        resetTo={0}
        disabled={locked}
        onCommit={(degrees) => change({ rotation: milli(degrees) })}
      />
      <Field label="Anchor">
        <div className="clip-pair">
          <NumberInput
            value={units(t.anchor.x)}
            precision={1}
            disabled={locked}
            ariaLabel="Anchor X"
            onCommit={(x) => change({ anchor: { x: milli(x), y: t.anchor.y } })}
          />
          <NumberInput
            value={units(t.anchor.y)}
            precision={1}
            disabled={locked}
            ariaLabel="Anchor Y"
            onCommit={(y) => change({ anchor: { x: t.anchor.x, y: milli(y) } })}
          />
        </div>
      </Field>
    </Section>
  );
}

function CompositeSection({ clip, ids, clips, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  const playhead = useViewport((s) => s.playhead);
  const opacity = transformAt(clip, frameInClip(clip, playhead) - clip.start).opacity;
  return (
    <Section title="Composite">
      <Param
        label="Opacity"
        unit="%"
        value={asPercent(opacity)}
        min={0}
        max={100}
        step={1}
        resetTo={100}
        disabled={locked}
        onCommit={(percent) => void runAll(edit, editAll, moveClips(clips, playhead, { opacity: fromPercent(percent) }))}
      />
      <Field label="Blend">
        <Select
          value={clip.blend}
          options={BLENDS}
          disabled={locked}
          ariaLabel="Blend mode"
          onChange={(mode) => void edit(setBlend(ids, mode as BlendMode))}
        />
      </Field>
    </Section>
  );
}

function ColorSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  const fail = useStatus((s) => s.fail);
  const playhead = useViewport((s) => s.playhead);
  const frame = frameInClip(clip, playhead);
  // A colour that changes over the clip lives on its keyframes. The rows then show
  // the colour at the playhead, and a change is made there, as a keyframe.
  const keyed = colorAt(clip, frame - clip.start);
  const color = keyed ? { type: "color" as const, ...keyed } : (effectOf(clip, "color") ?? NEUTRAL_COLOR);
  const grade = (c: typeof color) => ({ brightness: c.brightness, contrast: c.contrast, saturation: c.saturation, gamma: c.gamma });
  const change = (patch: Partial<typeof color>) =>
    void edit(
      keyed ? setKeyframe(clip.id, frame, { color: grade({ ...color, ...patch }) }) : setEffect(ids, { ...color, ...patch }),
    ).catch(fail);
  return (
    <Section
      title="Color"
      action={
        <SectionReset
          label="Reset color"
          show={!locked && (keyed !== null || effectOf(clip, "color") !== undefined)}
          onClick={() => void edit(removeEffect(ids, "color"))}
        />
      }
    >
      {clip.keyframes.length > 0 && (
        <Field label="Change over time">
          {/* Only a clip with keyframes can have a colour that changes between them.
              On, the grade moves onto the keyframes, each starting from what it was;
              off, it is one grade again, the one the clip opens on. */}
          <Switch
            checked={keyed !== null}
            disabled={locked}
            ariaLabel="Let the color change from one keyframe to the next"
            onChange={(on) => {
              const opening = colorAt(clip, 0);
              void (on
                ? edit(setKeyframe(clip.id, frame, { color: grade(color) }))
                : editAll([removeEffect([clip.id], "color"), ...(opening ? [setEffect([clip.id], { type: "color", ...opening })] : [])])
              ).catch(fail);
            }}
          />
        </Field>
      )}
      <Param
        label="Brightness"
        value={asPercent(color.brightness)}
        min={-100}
        max={100}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(v) => change({ brightness: fromPercent(v) })}
      />
      <Param
        label="Contrast"
        unit="%"
        value={asPercent(color.contrast)}
        min={0}
        max={300}
        sliderMax={200}
        step={1}
        resetTo={100}
        disabled={locked}
        onCommit={(v) => change({ contrast: fromPercent(v) })}
      />
      <Param
        label="Saturation"
        ramp="saturation"
        unit="%"
        value={asPercent(color.saturation)}
        min={0}
        max={300}
        sliderMax={200}
        step={1}
        resetTo={100}
        disabled={locked}
        onCommit={(v) => change({ saturation: fromPercent(v) })}
      />
      <Param
        label="Gamma"
        value={units(color.gamma)}
        min={0.1}
        max={10}
        sliderMin={0.2}
        sliderMax={3}
        step={0.01}
        precision={2}
        resetTo={1}
        disabled={locked}
        onCommit={(v) => change({ gamma: milli(v) })}
      />
    </Section>
  );
}

function CurvesSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const curves = effectOf(clip, "curves") ?? NEUTRAL_CURVES;
  const value = useMemo(() => ({
    type: "curves" as const,
    master: { shadows: curves.shadows, midtones: curves.midtones, highlights: curves.highlights },
    red: curves.red, green: curves.green, blue: curves.blue,
  }), [curves]);
  return (
    <Section
      title="Tone curve"
      action={
        <SectionReset
          label="Reset tone curve"
          show={!locked && effectOf(clip, "curves") !== undefined}
          onClick={() => void edit(removeEffect(ids, "curves"))}
        />
      }
    >
      <CurveEditor key={clip.id} value={value} disabled={locked}
        onCommit={({ master, red, green, blue }) => void edit(setEffect(ids, { type: "curves", ...master, red, green, blue }))} />
    </Section>
  );
}

function MaskSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const mask = effectOf(clip, "mask");
  const drawing = useViewport((s) => s.maskDrawing);
  const setDrawing = useViewport((s) => s.setMaskDrawing);
  // The tool is put down when there is no drawn mask left to add points to, so it is
  // never on with nothing to act on, swallowing clicks meant for the clip.
  const drawn = mask?.shape === "polygon";
  useEffect(() => {
    if (!drawn && drawing) setDrawing(false);
  }, [drawn, drawing, setDrawing]);
  const change = (patch: Partial<Extract<Effect, { type: "mask" }>>) =>
    mask && void edit(setEffect(ids, { ...mask, ...patch }));
  const row = (label: string, key: "x" | "y" | "width" | "height" | "feather", max: number, resetTo: number) =>
    mask && (
      <Param
        label={label}
        unit="%"
        value={asTenths(mask[key])}
        min={key === "width" || key === "height" ? 1 : 0}
        max={max}
        sliderMax={100}
        step={1}
        resetTo={resetTo}
        disabled={locked}
        onCommit={(v) => change({ [key]: fromTenths(v) })}
      />
    );
  return (
    <Section
      title="Mask"
      lead={
        <Switch
          checked={mask !== undefined}
          disabled={locked}
          ariaLabel="Show only part of the picture"
          onChange={(on) => void edit(on ? setEffect(ids, DEFAULT_MASK) : removeEffect(ids, "mask"))}
        />
      }
    >
      {mask && (
        <>
          <Field label="Shape">
            <Select
              value={mask.shape}
              options={SHAPES}
              disabled={locked}
              ariaLabel="Mask shape"
              // A drawn mask is its points and the others have none, so changing
              // between them gives or takes the points with the shape.
              onChange={(shape) =>
                change({ shape: shape as MaskShape, points: shape === "polygon" ? DEFAULT_POLYGON : [], feather: shape === "polygon" ? 0 : mask.feather })
              }
            />
          </Field>
          {mask.shape === "polygon" ? (
            <>
              <Field label="Place on picture">
                {/* While this is on, a click on the picture puts a point there, and
                    the clip is not grabbed. The points are marked on the picture. */}
                <Switch
                  checked={drawing}
                  disabled={locked || mask.points.length >= POINT_LIMITS.max}
                  ariaLabel="Click on the picture to add points to the mask"
                  onChange={setDrawing}
                />
              </Field>
              {mask.points.map((point, index) => (
                <Field key={index} label={`Point ${index + 1} %`}>
                  <div className="clip-point">
                    {(["x", "y"] as const).map((axis) => (
                      <NumberInput
                        key={axis}
                        value={asTenths(point[axis])}
                        precision={1}
                        min={0}
                        max={100}
                        step={0.5}
                        disabled={locked}
                        ariaLabel={`Point ${index + 1}, ${axis === "x" ? "across" : "down"}`}
                        onCommit={(v) =>
                          change({ points: mask.points.map((p, i) => (i === index ? { ...p, [axis]: fromTenths(v) } : p)) })
                        }
                      />
                    ))}
                    <IconButton
                      size="small"
                      icon="close"
                      label={`Remove point ${index + 1}`}
                      disabled={locked || mask.points.length <= POINT_LIMITS.min}
                      onClick={() => change({ points: mask.points.filter((_, i) => i !== index) })}
                    />
                  </div>
                </Field>
              ))}
              <Field label="Points">
                <Button
                  size="small"
                  disabled={locked || mask.points.length >= POINT_LIMITS.max}
                  // Half way along the side that closes the shape, so the new point
                  // changes nothing until it is moved.
                  onClick={() => {
                    const [first, last] = [mask.points[0]!, mask.points[mask.points.length - 1]!];
                    change({ points: [...mask.points, { x: Math.round((first.x + last.x) / 2), y: Math.round((first.y + last.y) / 2) }] });
                  }}
                >
                  Add a point
                </Button>
              </Field>
            </>
          ) : (
            <>
              {row("Across", "x", 100, 50)}
              {row("Down", "y", 100, 50)}
              {row("Width", "width", 200, 50)}
              {row("Height", "height", 200, 50)}
              {row("Feather", "feather", 100, 0)}
            </>
          )}
          <Field label="Invert">
            <Switch checked={mask.invert} disabled={locked} ariaLabel="Invert the mask" onChange={(invert) => change({ invert })} />
          </Field>
        </>
      )}
    </Section>
  );
}

function DetailSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  const blur = effectOf(clip, "blur")?.radius ?? 0;
  const sharpen = effectOf(clip, "sharpen")?.amount ?? 0;
  const denoise = effectOf(clip, "denoise")?.strength ?? 0;
  const kinds: EffectKind[] = ["blur", "sharpen", "denoise"];
  return (
    <Section
      title="Detail"
      action={
        <SectionReset
          label="Reset detail"
          show={!locked && (blur !== 0 || sharpen !== 0 || denoise !== 0)}
          // One step to undo: putting a section back is one thing to have done.
          onClick={() => void editAll(kinds.map((kind) => removeEffect(ids, kind)))}
        />
      }
    >
      <Param
        label="Blur"
        unit="px"
        value={units(blur)}
        min={0}
        max={100}
        sliderMax={25}
        step={0.5}
        precision={1}
        resetTo={0}
        disabled={locked}
        onCommit={(v) => void edit(setEffect(ids, { type: "blur", radius: milli(v) }))}
      />
      <Param
        label="Sharpen"
        value={units(sharpen)}
        min={0}
        max={5}
        sliderMax={2}
        step={0.05}
        precision={2}
        resetTo={0}
        disabled={locked}
        onCommit={(v) => void edit(setEffect(ids, { type: "sharpen", amount: milli(v) }))}
      />
      <Param
        label="Denoise"
        unit="%"
        value={asPercent(denoise)}
        min={0}
        max={100}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(v) => void edit(setEffect(ids, { type: "denoise", strength: fromPercent(v) }))}
      />
    </Section>
  );
}

const toHex = (c: Rgb) => `#${[c.r, c.g, c.b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;
const fromHex = (text: string): Rgb => ({
  r: Number.parseInt(text.slice(1, 3), 16),
  g: Number.parseInt(text.slice(3, 5), 16),
  b: Number.parseInt(text.slice(5, 7), 16),
});

function KeySection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const key = effectOf(clip, "chromaKey");
  const change = (patch: Partial<Extract<Effect, { type: "chromaKey" }>>) =>
    key && void edit(setEffect(ids, { ...key, ...patch }));
  return (
    <Section
      title="Chroma key"
      lead={
        <Switch
          checked={key !== undefined}
          disabled={locked}
          ariaLabel="Key out a color"
          onChange={(on) => void edit(on ? setEffect(ids, DEFAULT_KEY) : removeEffect(ids, "chromaKey"))}
        />
      }
    >
      {key && (
        <>
          <Field label="Color">
            {/* The system's colour well. Nothing in the component library picks a
                colour, and the platform's own picker has an eyedropper, which is the
                way a key colour is actually chosen. */}
            <input
              className="clip-swatch"
              type="color"
              value={toHex(key.color)}
              disabled={locked}
              aria-label="Color to remove"
              onChange={(e) => change({ color: fromHex(e.target.value) })}
            />
          </Field>
          <Param
            label="Reach"
            unit="%"
            value={asPercent(key.similarity)}
            min={1}
            max={100}
            sliderMax={60}
            step={1}
            resetTo={asPercent(DEFAULT_KEY.similarity)}
            disabled={locked}
            onCommit={(v) => change({ similarity: fromPercent(v) })}
          />
          <Param
            label="Edge"
            unit="%"
            value={asPercent(key.blend)}
            min={0}
            max={100}
            sliderMax={50}
            step={1}
            resetTo={asPercent(DEFAULT_KEY.blend)}
            disabled={locked}
            onCommit={(v) => change({ blend: fromPercent(v) })}
          />
        </>
      )}
    </Section>
  );
}

/**
 * One command as itself and several as one step, so that undo names what was done
 * ("Undo Set keyframe") whenever it was one thing, and only says "several changes"
 * when it was.
 */
function runAll(
  edit: (command: EditCommand) => Promise<unknown>,
  editAll: (commands: EditCommand[]) => Promise<unknown>,
  commands: EditCommand[],
): Promise<unknown> {
  const [only] = commands;
  return commands.length === 1 && only ? edit(only) : editAll(commands);
}

/** A tenth of a percent is the document's own unit here, so the rows show percent. */
const asTenths = (value: number) => value / 10;
const fromTenths = (value: number) => Math.round(value * 10);

function TextSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const fail = useStatus((s) => s.fail);
  const text = effectOf(clip, "text");
  const change = (patch: Partial<Extract<Effect, { type: "text" }>>) =>
    text && void edit(setEffect(ids, { ...text, ...patch })).catch(fail);
  const fonts = useFonts();
  return (
    <Section
      title="Text"
      lead={
        <Switch
          checked={text !== undefined}
          disabled={locked}
          ariaLabel="Draw text on the picture"
          onChange={(on) => void edit(on ? setEffect(ids, DEFAULT_TEXT) : removeEffect(ids, "text"))}
        />
      }
    >
      {text && (
        <>
          <Field label="Words">
            {/* Emptied, the text changes nothing, and the core drops an effect that
                changes nothing: clearing the field is the same as the switch. */}
            <TextArea value={text.text} disabled={locked} ariaLabel="Words" onCommit={(words) => change({ text: words })} />
          </Field>
          <Field label="Font">
            <Select
              value={text.font ?? DEFAULT_FONT}
              disabled={locked}
              ariaLabel="Font"
              // A font named in the document and not installed here is still listed,
              // so opening a project on another machine does not quietly change it.
              options={fontOptions(fonts, text.font)}
              onChange={(family) => {
                const { font: _, ...rest } = text;
                void edit(
                  setEffect(ids, family === DEFAULT_FONT ? rest : { ...rest, font: family }),
                ).catch(fail);
              }}
            />
          </Field>
          <Param
            label="Size"
            unit="%"
            value={asTenths(text.size)}
            min={1}
            max={50}
            sliderMax={25}
            step={0.5}
            precision={1}
            resetTo={asTenths(DEFAULT_TEXT.size)}
            disabled={locked}
            onCommit={(v) => change({ size: fromTenths(v) })}
          />
          <Param
            label="Across"
            unit="%"
            value={asTenths(text.x)}
            min={0}
            max={100}
            step={1}
            resetTo={50}
            disabled={locked}
            onCommit={(v) => change({ x: fromTenths(v) })}
          />
          <Param
            label="Down"
            unit="%"
            value={asTenths(text.y)}
            min={0}
            max={100}
            step={1}
            resetTo={50}
            disabled={locked}
            onCommit={(v) => change({ y: fromTenths(v) })}
          />
          <Field label="Color">
            <input
              className="clip-swatch"
              type="color"
              value={toHex(text.color)}
              disabled={locked}
              aria-label="Color of the text"
              onChange={(e) => change({ color: fromHex(e.target.value) })}
            />
          </Field>
          <Param
            label="Plate"
            unit="%"
            value={asTenths(text.plate)}
            min={0}
            max={100}
            step={1}
            resetTo={0}
            disabled={locked}
            onCommit={(v) => change({ plate: fromTenths(v) })}
          />
        </>
      )}
    </Section>
  );
}

function LutSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const fail = useStatus((s) => s.fail);
  const lut = effectOf(clip, "lut");
  const choose = async () => {
    const path = await open({
      multiple: false,
      directory: false,
      title: "Choose a lookup table",
      filters: [{ name: "Lookup table", extensions: ["cube", "3dl"] }],
    });
    if (typeof path !== "string") return;
    // The core refuses a path it could not hand to the renderer safely, and says why.
    await edit(setEffect(ids, { type: "lut", path })).catch(fail);
  };
  return (
    <Section
      title="Lookup table"
      action={
        <SectionReset
          label="Remove lookup table"
          show={!locked && lut !== undefined}
          onClick={() => void edit(removeEffect(ids, "lut"))}
        />
      }
    >
      <Field label="File">
        <div className="clip-file">
          <Value truncate="start" title={lut?.path}>
            {lut ? lut.path : "None"}
          </Value>
          <Button size="small" disabled={locked || isBrowserPreview} onClick={() => void choose()}>
            Choose
          </Button>
        </div>
      </Field>
    </Section>
  );
}

function CorrectionSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const toggle = (kind: "deinterlace" | "stabilize") => (on: boolean) =>
    void edit(on ? setEffect(ids, { type: kind }) : removeEffect(ids, kind));
  return (
    <Section title="Corrections">
      <Field label="Source color">
        <Select
          value={effectOf(clip, "colorSpace")?.from ?? "rec709"}
          options={SPACES}
          disabled={locked}
          ariaLabel="The color space the footage was shot in"
          onChange={(from) =>
            void edit(
              from === "rec709"
                ? removeEffect(ids, "colorSpace")
                : setEffect(ids, { type: "colorSpace", from: from as SourceSpace }),
            )
          }
        />
      </Field>
      <Field label="Deinterlace">
        <Switch
          checked={effectOf(clip, "deinterlace") !== undefined}
          disabled={locked}
          ariaLabel="Deinterlace"
          onChange={toggle("deinterlace")}
        />
      </Field>
      <Field label="Stabilise">
        <Switch
          checked={effectOf(clip, "stabilize") !== undefined}
          disabled={locked}
          ariaLabel="Stabilise"
          onChange={toggle("stabilize")}
        />
      </Field>
    </Section>
  );
}

/**
 * Says what the viewer is not showing. Silence here would be read as the effect not
 * working, and the truth is that the render is where an effect is defined (ADR-0007).
 */
function PreviewNote({ clip, count }: { clip: Clip; count: number }) {
  const picture = clip.effects.filter((e) => e.type !== "pan" && e.type !== "loudness");
  return (
    <>
      {picture.length > 0 && (
        <Note>
          {isBrowserPreview
            ? "The viewer approximates color and blur and leaves the other effects out. The export applies all of them."
            : "While playing, the viewer shows this clip without its effects. Paused, it shows the frame as the export draws it."}
        </Note>
      )}
      {count > 1 && <Note>{count} clips selected. Changes apply to all of them.</Note>}
    </>
  );
}
