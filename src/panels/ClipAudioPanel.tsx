import type { Clip } from "../bindings/Clip";
import type { Track } from "../bindings/Track";
import { GAIN_RANGE, effectOf } from "../clip";
import { removeEffect, setEffect, setGain } from "../edits";
import { useDocument, useViewport, useActiveSequence } from "../store";
import { findClip } from "../timeline/geometry";
import { milli, units } from "../transform";
import { EmptyState, Note, Param, Section, Switch } from "../ui";
import { FadeSection, SectionReset, SpeedSection, type Selected } from "./ClipSections";

/** What streaming platforms ask for, and so the target a loudness effect starts at. */
const DEFAULT_LUFS = -14;

/**
 * A clip's sound: how loud it is, how it comes and goes, how fast it plays, where it
 * sits between the speakers, and whether it is brought to a standard loudness.
 */
export function ClipAudioBody() {
  const snapshot = useDocument((s) => s.snapshot);
  const selection = useViewport((s) => s.selection);
  const sequence = useActiveSequence();
  if (!snapshot?.project || !sequence) return null;

  const selected = selection
    .map((id) => findClip(sequence, id))
    .filter((f): f is { clip: Clip; track: Track } => f !== null);
  const audio = selected.filter((e) => e.track.kind === "audio");

  if (selected.length === 0) return <EmptyState>Select a clip to set its level, fades and speed.</EmptyState>;
  if (audio.length === 0) {
    return (
      <Section title="Audio">
        <Note>This clip has no sound on the timeline.</Note>
      </Section>
    );
  }
  const chosen: Selected = {
    clip: audio[0]!.clip,
    ids: audio.map((e) => e.clip.id),
    clips: audio.map((e) => e.clip),
    locked: audio.some((e) => e.track.locked),
  };
  return (
    <>
      <LevelSection {...chosen} />
      <FadeSection
        {...chosen}
        rate={sequence.format.frameRate}
        follows={audio[0]!.track.clips.some((c) => c.start + c.duration === chosen.clip.start)}
      />
      <SpeedSection {...chosen} />
      <LoudnessSection {...chosen} />
      {audio.length > 1 && <Note>{audio.length} clips selected. Changes apply to all of them.</Note>}
    </>
  );
}

function LevelSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  const pan = effectOf(clip, "pan");
  return (
    <Section
      title="Level"
      action={
        <SectionReset
          label="Reset level and balance"
          show={!locked && (clip.gain !== 0 || pan !== undefined)}
          // One step to undo: putting a section back is one thing to have done.
          onClick={() => void editAll([setGain(ids, 0), removeEffect(ids, "pan")])}
        />
      }
    >
      <Param
        label="Gain"
        unit="dB"
        value={units(clip.gain)}
        min={units(GAIN_RANGE.min)}
        max={units(GAIN_RANGE.max)}
        // Where a level is actually set. Below this a clip is being silenced, which a
        // typed number or disabling the clip says more plainly.
        sliderMin={-24}
        sliderMax={12}
        step={0.5}
        precision={1}
        resetTo={0}
        disabled={locked}
        onCommit={(db) => void edit(setGain(ids, milli(db)))}
      />
      <Param
        label="Balance"
        value={Math.round(units(pan?.balance ?? 0) * 100)}
        min={-100}
        max={100}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(percent) => void edit(setEffect(ids, { type: "pan", balance: milli(percent / 100) }))}
      />
    </Section>
  );
}

function LoudnessSection({ clip, ids, locked }: Selected) {
  const edit = useDocument((s) => s.edit);
  const loudness = effectOf(clip, "loudness");
  return (
    <Section
      title="Loudness"
      lead={
        <Switch
          checked={loudness !== undefined}
          disabled={locked}
          ariaLabel="Normalise loudness"
          onChange={(on) =>
            void edit(
              on
                ? setEffect(ids, { type: "loudness", targetLufs: milli(DEFAULT_LUFS) })
                : removeEffect(ids, "loudness"),
            )
          }
        />
      }
    >
      {loudness && (
        <Param
          label="Target"
          unit="LUFS"
          value={units(loudness.targetLufs)}
          min={-70}
          max={-5}
          // From broadcast to the loudest any platform asks for.
          sliderMin={-30}
          sliderMax={-9}
          step={0.5}
          precision={1}
          resetTo={DEFAULT_LUFS}
          disabled={locked}
          onCommit={(lufs) => void edit(setEffect(ids, { type: "loudness", targetLufs: milli(lufs) }))}
        />
      )}
    </Section>
  );
}
