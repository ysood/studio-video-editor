// The sections a clip's picture and its sound have in common: how fast it plays and how
// it comes and goes. Written once so the Video and Audio tabs cannot drift apart on
// something that is the same control doing the same thing.

import type { Clip } from "../bindings/Clip";
import type { Rational } from "../bindings/Rational";
import { RAMP_LIMIT, SPEED_RANGE } from "../clip";
import type { TransitionAlign } from "../bindings/TransitionAlign";
import type { TransitionKind } from "../bindings/TransitionKind";
import { setFade, setRamp, setSpeed, setTransition } from "../edits";
import { alignOf, TRANSITIONS } from "../transitions";
import { useDocument } from "../store";
import { MILLI, milli, units } from "../transform";
import { Field, IconButton, Note, Param, Section, Select, type SelectOption } from "../ui";

/** The choice that is no transition at all: a plain fade up, or a cut. */
const NO_TRANSITION = "none";

const TRANSITION_OPTIONS: SelectOption[] = [
  { value: NO_TRANSITION, label: "None" },
  ...TRANSITIONS.map((t) => ({ value: t.kind, label: t.title })),
];

const ALIGNMENTS: SelectOption[] = [
  { value: "center", label: "Centred on it" },
  { value: "start", label: "Starts on it" },
  { value: "end", label: "Ends on it" },
];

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
  const edit = useDocument((s) => s.edit);
  const editAll = useDocument((s) => s.editAll);
  return (
    <Section
      title="Speed"
      action={
        <SectionReset
          label="Reset speed"
          show={!locked && (clip.speed !== MILLI || clip.ramp !== 0)}
          // One step to undo: putting the section back is one thing to have done.
          onClick={() => void editAll([setSpeed(ids, MILLI), setRamp(ids, 0)])}
        />
      }
    >
      <Param
        label="Speed"
        unit="%"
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
      {/* How the speed leans across the clip. Nought is one steady speed; to the right
          it starts slower than the speed above and ends faster, to the left the other
          way. The clip stays the same length and shows the same media either way. */}
      <Param
        label="Ramp"
        unit="%"
        value={Math.round(units(clip.ramp) * 100)}
        min={-RAMP_LIMIT / 10}
        max={RAMP_LIMIT / 10}
        step={1}
        resetTo={0}
        disabled={locked}
        onCommit={(percent) => void edit(setRamp(ids, milli(percent / 100)))}
      />
      {clip.ramp !== 0 && (
        <Note>
          Starts at {Math.round(units(clip.speed) * (100 - units(clip.ramp) * 100))}% and ends at{" "}
          {Math.round(units(clip.speed) * (100 + units(clip.ramp) * 100))}%. The viewer plays it at its average speed; the
          export ramps it.
        </Note>
      )}
      {clip.link !== null && <Note>The linked clip changes speed with it.</Note>}
    </Section>
  );
}

/**
 * Which transition a clip comes in by, and where it sits against its cut. The same two
 * choices wherever a transition is shown: among a clip's fades, and on its own when the
 * transition is what was clicked.
 */
export function TransitionFields({ clip, ids, locked, rate }: {
  clip: Clip;
  ids: string[];
  locked: boolean;
  rate: Rational;
}) {
  const edit = useDocument((s) => s.edit);
  const second = Math.max(1, Math.round(rate.num / rate.den));
  return (
    <>
      <Field label="Transition">
        <Select
          value={clip.transitionIn?.kind ?? NO_TRANSITION}
          options={TRANSITION_OPTIONS}
          disabled={locked}
          ariaLabel="Transition from the clip before"
          onChange={(kind) =>
            void edit(
              kind === NO_TRANSITION
                ? setTransition(ids, 0)
                : setTransition(ids, clip.fadeIn > 0 ? clip.fadeIn : second, { kind: kind as TransitionKind }),
            )
          }
        />
      </Field>
      {clip.transitionIn && (
        <Field label="Against the cut">
          <Select
            value={alignOf(clip) ?? "center"}
            options={ALIGNMENTS}
            disabled={locked}
            ariaLabel="Where the transition sits against the cut"
            onChange={(align) => void edit(setTransition(ids, clip.fadeIn, { align: align as TransitionAlign }))}
          />
        </Field>
      )}
    </>
  );
}

export function FadeSection({ clip, ids, locked, rate, follows }: Selected & {
  rate: Rational;
  /** Whether a clip on the same track ends exactly where this one begins. */
  follows: boolean;
}) {
  const edit = useDocument((s) => s.edit);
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
      {(clip.transitionIn || follows) && <TransitionFields clip={clip} ids={ids} locked={locked} rate={rate} />}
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
