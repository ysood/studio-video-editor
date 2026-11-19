// The sections a clip's picture and its sound have in common: how fast it plays and how
// it comes and goes. Written once so the Video and Audio tabs cannot drift apart on
// something that is the same control doing the same thing.

import type { Clip } from "../bindings/Clip";
import type { Rational } from "../bindings/Rational";
import { SPEED_RANGE } from "../clip";
import { setDissolve, setFade, setSpeed } from "../edits";
import { useEditor } from "../store";
import { MILLI, milli, units } from "../transform";
import { Field, IconButton, Note, Param, Section, Switch } from "../ui";

/** What every section here is told: which clips, and whether they may be changed. */
export interface Selected {
  /** The clip whose values are shown. With several selected, the first. */
  clip: Clip;
  /** Every clip the change is made to. */
  ids: string[];
  /** Those clips themselves, for a change that depends on what each one is. */
  clips: Clip[];
  locked: boolean;
}

/** The reset at the end of a section's heading, there only while there is something to reset. */
export function SectionReset({ label, show, onClick }: { label: string; show: boolean; onClick: () => void }) {
  return (
    // Dim while there is nothing to put back, never gone: see `Param`.
    <IconButton size="small" icon="reset" label={label} disabled={!show} onClick={onClick} />
  );
}

export function SpeedSection({ clip, ids, locked }: Selected) {
  const edit = useEditor((s) => s.edit);
  return (
    <Section
      title="Speed"
      action={
        <SectionReset
          label="Reset speed"
          show={!locked && clip.speed !== MILLI}
          onClick={() => void edit(setSpeed(ids, MILLI))}
        />
      }
    >
      <Param
        label="Speed %"
        value={Math.round(units(clip.speed) * 100)}
        min={SPEED_RANGE.min / 10}
        max={SPEED_RANGE.max / 10}
        // The ordinary range, a quarter speed to four times. Anything past it is typed.
        sliderMin={25}
        sliderMax={400}
        step={1}
        resetTo={100}
        disabled={locked}
        onCommit={(percent) => void edit(setSpeed(ids, milli(percent / 100)))}
      />
      {clip.link !== null && <Note>The linked clip changes speed with it.</Note>}
    </Section>
  );
}

export function FadeSection({ clip, ids, locked, rate, follows }: Selected & {
  rate: Rational;
  /** Whether a clip on the same track ends exactly where this one begins. */
  follows: boolean;
}) {
  const edit = useEditor((s) => s.edit);
  const second = Math.max(1, Math.round(rate.num / rate.den));
  // A fade longer than two seconds is rare, and a slider the length of the clip would
  // put every useful value in its first few pixels.
  const reach = Math.max(1, Math.min(clip.duration, Math.round((2 * rate.num) / rate.den)));
  return (
    <Section
      title="Fades"
      action={
        <SectionReset
          label="Remove fades"
          show={!locked && (clip.fadeIn !== 0 || clip.fadeOut !== 0)}
          onClick={() => void edit(setFade(ids, { fadeIn: 0, fadeOut: 0 }))}
        />
      }
    >
      <Param
        label="Fade in"
        value={clip.fadeIn}
        min={0}
        max={clip.duration}
        sliderMax={reach}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(fadeIn) => void edit(setFade(ids, { fadeIn }))}
      />
      {/* Offered only where it can be had: on a clip that begins where another ends. */}
      {(clip.dissolveIn || follows) && (
        <Field label="Dissolve">
          <Switch
            checked={clip.dissolveIn}
            disabled={locked}
            ariaLabel="Dissolve in from the clip before"
            onChange={(on) =>
              void edit(on ? setDissolve(ids, clip.fadeIn > 0 ? clip.fadeIn : second) : setFade(ids, { fadeIn: 0 }))
            }
          />
        </Field>
      )}
      <Param
        label="Fade out"
        value={clip.fadeOut}
        min={0}
        max={clip.duration}
        sliderMax={reach}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(fadeOut) => void edit(setFade(ids, { fadeOut }))}
      />
    </Section>
  );
}
