import type { Clip } from "../bindings/Clip";
import type { Project } from "../bindings/Project";
import type { Rational } from "../bindings/Rational";
import type { SequenceFormat } from "../bindings/SequenceFormat";
import type { Track } from "../bindings/Track";
import { formatRate } from "../format";
import { setTransition } from "../edits";
import { findClip } from "../timeline/geometry";
import { TransitionFields } from "./ClipSections";
import { useDocument, useViewport, useActiveSequence } from "../store";
import {
  Actions,
  Button,
  Checkbox,
  Field,
  NumberInput,
  Param,
  Section,
  Select,
  TextInput,
  Value,
} from "../ui";
import "./inspector.css";
import type { Sequence } from "../bindings/Sequence";
import { mediaIdOf } from "../clip";

export const FRAME_RATES: Rational[] = [
  { num: 24000, den: 1001 },
  { num: 24, den: 1 },
  { num: 25, den: 1 },
  { num: 30000, den: 1001 },
  { num: 30, den: 1 },
  { num: 50, den: 1 },
  { num: 60000, den: 1001 },
  { num: 60, den: 1 },
];

export const SIZES: { label: string; width: number; height: number }[] = [
  { label: "HD 1920×1080", width: 1920, height: 1080 },
  { label: "UHD 3840×2160", width: 3840, height: 2160 },
  { label: "HD 1280×720", width: 1280, height: 720 },
  { label: "Vertical 1080×1920", width: 1080, height: 1920 },
  { label: "Square 1080×1080", width: 1080, height: 1080 },
  { label: "Portrait 1080×1350", width: 1080, height: 1350 },
];

export function InspectorBody() {
  const snapshot = useDocument((s) => s.snapshot);
  const selection = useViewport((s) => s.selection);
  const transition = useViewport((s) => s.transition);
  const project = snapshot?.project;
  const sequence = useActiveSequence();
  if (!project || !sequence) return null;

  // A transition that was clicked is shown by itself: it is what was asked about.
  const picked = transition ? findClip(sequence, transition) : null;
  if (picked?.clip.transitionIn) {
    return <TransitionDetails sequence={sequence} entry={picked} ids={selection} />;
  }

  const selected = selection
    .map((id) => findClip(sequence, id))
    .filter((f): f is { clip: Clip; track: Track } => f !== null);
  // A linked pair reads as one clip in the inspector.
  const links = new Set(selected.map((s) => s.clip.link ?? s.clip.id));

  return (
    <>
      {selected.length === 0 && <SequenceSettings project={project} sequence={sequence} />}
      {selected.length > 0 && links.size === 1 && (
        <ClipDetails project={project} entry={selected[0]!} />
      )}
      {links.size > 1 && <MultipleClips count={links.size} ids={selection} />}
    </>
  );
}

function TransitionDetails({ sequence, entry, ids }: {
  sequence: Sequence;
  entry: { clip: Clip; track: Track };
  ids: string[];
}) {
  const edit = useDocument((s) => s.edit);
  const { clip, track } = entry;
  const rate = sequence.format.frameRate;
  const before = track.clips.find((c) => c.start + c.duration === clip.start);
  return (
    <Section title="Transition">
      {/* Two lines, not one: two file names side by side do not fit and the second,
          which is the one that says which cut this is, was the one cut off. */}
      <Field label="From">
        <Value>{before?.name ?? "Nothing"}</Value>
      </Field>
      <Field label="To">
        <Value>{clip.name}</Value>
      </Field>
      <TransitionFields clip={clip} ids={ids} locked={track.locked} rate={rate} />
      <Param
        label="Duration"
        unit="f"
        value={clip.fadeIn}
        min={1}
        max={clip.duration}
        // Two seconds is as long as most are, and a slider the length of the clip
        // would put every useful value in its first few pixels.
        sliderMax={Math.max(2, Math.round((2 * rate.num) / rate.den))}
        step={1}
        // A second, which is what a new one is given.
        resetTo={Math.max(1, Math.round(rate.num / rate.den))}
        disabled={track.locked}
        onCommit={(frames) => void edit(setTransition(ids, frames))}
      />
      <Actions>
        <Button disabled={track.locked} onClick={() => void edit(setTransition(ids, 0))}>
          Remove transition
        </Button>
      </Actions>
    </Section>
  );
}

function ClipDetails({
  project,
  entry,
}: {
  project: Project;
  entry: { clip: Clip; track: Track };
}) {
  const edit = useDocument((s) => s.edit);
  const { clip, track } = entry;
  const media = project.media.find((m) => m.id === mediaIdOf(clip.source));
  const locked = track.locked;

  return (
    <>
      <Section title="Clip">
        <Field label="Name">
          <TextInput
            value={clip.name}
            disabled={locked}
            onCommit={(name) => void edit({ type: "RenameClip", clipId: clip.id, name })}
          />
        </Field>
        <Field label="Track">
          <Value>
            {track.name}
            {clip.link ? " + linked" : ""}
          </Value>
        </Field>
        <Field label="Enabled">
          <Checkbox
            checked={clip.enabled}
            disabled={locked}
            onChange={(enabled) => void edit({ type: "SetClipsEnabled", clipIds: [clip.id], enabled })}
          />
        </Field>
      </Section>
      {media && (
        <Section title="Source">
          <Field label="File">
            <Value truncate="start" title={media.path}>
              {media.name}
            </Value>
          </Field>
          {/* One fact to a row, so a column of them is read down and none has to be
              picked out of a sentence. */}
          {media.video && (
            <>
              <Field label="Resolution">
                <Value numeric>
                  {media.video.width} × {media.video.height}
                </Value>
              </Field>
              <Field label="Frame rate">
                <Value numeric>{formatRate(media.video.frameRate)} fps</Value>
              </Field>
              <Field label="Video codec">
                <Value>{media.video.codec}</Value>
              </Field>
            </>
          )}
          {media.audio && (
            <>
              <Field label="Sample rate">
                <Value numeric>{media.audio.sampleRate} Hz</Value>
              </Field>
              <Field label="Channels">
                <Value numeric>{media.audio.channels}</Value>
              </Field>
              <Field label="Audio codec">
                <Value>{media.audio.codec}</Value>
              </Field>
            </>
          )}
        </Section>
      )}
      {clip.link && (
        <Actions>
          <Button disabled={locked} onClick={() => void edit({ type: "UnlinkClips", clipIds: [clip.id] })}>
            Unlink video and audio
          </Button>
        </Actions>
      )}
    </>
  );
}

function MultipleClips({ count, ids }: { count: number; ids: string[] }) {
  const edit = useDocument((s) => s.edit);
  return (
    <Section title={`${count} clips selected`}>
      <Actions>
        <Button onClick={() => void edit({ type: "SetClipsEnabled", clipIds: ids, enabled: true })}>Enable</Button>
        <Button onClick={() => void edit({ type: "SetClipsEnabled", clipIds: ids, enabled: false })}>Disable</Button>
        <Button variant="ghost" onClick={() => void edit({ type: "DeleteClips", clipIds: ids })}>
          Delete
        </Button>
      </Actions>
    </Section>
  );
}

function SequenceSettings({ project, sequence }: { project: Project; sequence: Sequence }) {
  const edit = useDocument((s) => s.edit);
  const format = sequence.format;
  const hasClips = sequence.tracks.some((t) => t.clips.length > 0);
  const apply = (patch: Partial<SequenceFormat>) =>
    void edit({
      type: "SetSequenceFormat",
      sequenceId: sequence.id,
      format: { ...format, ...patch },
    });
  const sizeKey = `${format.width}x${format.height}`;
  const preset = SIZES.find((s) => `${s.width}x${s.height}` === sizeKey);
  const sizeOptions = SIZES.map((s) => ({ value: `${s.width}x${s.height}`, label: s.label }));
  if (!preset) sizeOptions.push({ value: "custom", label: "Custom" });

  return (
    <>
      <Section title="Project">
        <Field label="Name">
          <TextInput value={project.name} onCommit={(name) => void edit({ type: "RenameProject", name })} />
        </Field>
      </Section>
      <Section title="Sequence">
        <Field label="Frame size">
          <Select
            value={preset ? sizeKey : "custom"}
            options={sizeOptions}
            onChange={(value) => {
              const size = SIZES.find((s) => `${s.width}x${s.height}` === value);
              if (size) apply({ width: size.width, height: size.height });
            }}
          />
        </Field>
        <Field label="Width">
          <NumberInput value={format.width} onCommit={(width) => apply({ width })} />
        </Field>
        <Field label="Height">
          <NumberInput value={format.height} onCommit={(height) => apply({ height })} />
        </Field>
        <Field label="Frame rate">
          <Select
            value={`${format.frameRate.num}/${format.frameRate.den}`}
            disabled={hasClips}
            options={FRAME_RATES.map((r) => ({ value: `${r.num}/${r.den}`, label: `${formatRate(r)} fps` }))}
            onChange={(value) => {
              const [num, den] = value.split("/").map(Number);
              apply({ frameRate: { num: num!, den: den! } });
            }}
          />
        </Field>
        <Field label="Sample rate">
          <Select
            value={String(format.sampleRate)}
            options={[
              { value: "44100", label: "44.1 kHz" },
              { value: "48000", label: "48 kHz" },
              { value: "96000", label: "96 kHz" },
            ]}
            onChange={(value) => apply({ sampleRate: Number(value) })}
          />
        </Field>
      </Section>
    </>
  );
}
