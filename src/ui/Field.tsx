import "./slider-ramps.css";
import "./swatch.css";
import * as CheckboxPrimitive from "@radix-ui/react-checkbox";
import * as RadioGroupPrimitive from "@radix-ui/react-radio-group";
import * as SelectPrimitive from "@radix-ui/react-select";
import * as SliderPrimitive from "@radix-ui/react-slider";
import * as SwitchPrimitive from "@radix-ui/react-switch";
import { useEffect, useRef, useState, type InputHTMLAttributes, type ReactNode } from "react";
import { cn } from "../lib/cn";
import { controlBase, IconButton } from "./Button";
import { Icon } from "./Icon";
import { Row } from "./List";
import { useOverlayContainer, useOverlayOpen } from "./overlay";
import { overlayItem, overlayMenuPanel } from "./overlayStyles";

/**
 * A field's frame, and the text in one. They are the two halves of `inputBase`, named
 * apart for the two fields that cannot wear it whole: a search box, whose frame goes
 * round an icon and a field together, and a composer, which has no frame because the
 * strip it sits in is one. Both still take their look from here, so changing what a
 * field looks like changes every field.
 */
// A field is a fill a step up from its panel, and no outline: a panel of fields drawn
// as outlines is a panel of boxes, and the lines were most of what was on screen. The
// border is kept, transparent, so the pointer can bring one up without moving anything.
const fieldFrame = "h-control rounded-control border border-transparent bg-field hover:border-edge-strong";
// The value is secondary text at rest and primary once the field has focus. A panel of
// fields is mostly values, and with every one of them at full white the panel had no
// quiet part; the field you are in is now the one that stands out.
const fieldText = "text-label text-fg-muted focus:text-fg";

/**
 * The one input look, shared by text fields and by anything that has to sit beside one
 * and read as its equal, such as a select trigger. A sunk fill, a hairline that firms
 * up under the pointer, and the product's single focus ring.
 */
export const inputBase = cn(
  controlBase,
  fieldFrame,
  "w-full justify-between px-4",
  fieldText,
  "disabled:opacity-disabled data-[disabled]:opacity-disabled",
);

/** A labelled row: label on the left, control on the right. */
export function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="grid-field grid min-h-control items-center gap-4 text-label">
      <span className="truncate text-fg-muted">{label}</span>
      {children}
    </label>
  );
}

/** Read-only value shown in a Field. */
export function Value({ children, numeric, truncate = "end", title }: {
  children: ReactNode;
  numeric?: boolean;
  truncate?: "end" | "start";
  title?: string;
}) {
  // Truncating at the start is done by flipping the element to RTL so the ellipsis
  // lands on the left. That also reorders the text's own runs, which turns "14.mp4"
  // into "mp4.14", so the content is isolated in a <bdi>: it keeps its own left to
  // right order while the element still clips from the left.
  const content = truncate === "start" ? <bdi>{children}</bdi> : children;
  return (
    <span
      // Secondary, as a field's value is at rest: it is read, not acted on, and at full
      // white a column of these was the loudest thing in the panel.
      className={cn("truncate text-fg-muted", numeric && "numeric", truncate === "start" && "text-left")}
      dir={truncate === "start" ? "rtl" : undefined}
      title={title}
    >
      {content}
    </span>
  );
}

interface CommitProps {
  value: string;
  onCommit: (value: string) => void;
  disabled?: boolean;
  ariaLabel?: string;
}

/**
 * Text input that commits on Enter or blur and reverts on Escape.
 *
 * `focused` is for an input that replaces the text it edits, as renaming in place does:
 * it takes the caret on mount and selects what is there, so typing replaces the old name.
 * `onDone` then says the input is finished with, whether it committed or reverted.
 */
/** How far a press on a number has to travel before it is a drag and not a click. */
const SCRUB_SLACK = 3;

/** Pointer handlers for a field that does more than take typing, such as a number that scrubs. */
type ScrubHandlers = Pick<
  InputHTMLAttributes<HTMLInputElement>,
  "onPointerDown" | "onPointerMove" | "onPointerUp" | "onPointerCancel"
>;

export function TextInput({ value, onCommit, disabled, ariaLabel, numeric, focused, onDone, className, inputProps }: CommitProps & {
  numeric?: boolean;
  focused?: boolean;
  onDone?: () => void;
  className?: string;
  inputProps?: ScrubHandlers;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  return (
    <input
      className={cn(inputBase, "cursor-text select-text", numeric && "numeric", className)}
      type={numeric ? "number" : "text"}
      value={draft}
      disabled={disabled}
      aria-label={ariaLabel}
      autoFocus={focused}
      {...inputProps}
      onFocus={focused ? (e) => e.currentTarget.select() : undefined}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        if (draft !== value) onCommit(draft);
        onDone?.();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") {
          setDraft(value);
          e.currentTarget.blur();
        }
      }}
    />
  );
}

/**
 * Several lines of text, committed on blur or with Cmd/Ctrl+Enter and reverted on
 * Escape. Enter alone starts a new line, which is the point of it.
 *
 * shadcn's textarea is a styled `<textarea>` and nothing more, so this is the same
 * thing wearing `inputBase`, with the commit behaviour every other field here has.
 */
export function TextArea({ value, onCommit, disabled, ariaLabel, rows = 2, placeholder }: CommitProps & {
  rows?: number;
  placeholder?: string;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  return (
    <textarea
      className={cn(inputBase, "h-auto cursor-text select-text resize-none py-2")}
      rows={rows}
      value={draft}
      disabled={disabled}
      placeholder={placeholder}
      aria-label={ariaLabel}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        if (draft !== value) onCommit(draft);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.blur();
        if (e.key === "Escape") {
          setDraft(value);
          e.currentTarget.blur();
        }
      }}
    />
  );
}

/**
 * Code being written: the same field as `TextArea`, but controlled and in the code face,
 * because a script's text is held by whoever applies it and not committed on blur.
 * Cmd/Ctrl+Enter reports `onSubmit`. No Escape-to-revert: that belongs to the person
 * holding the draft, who has a button for it, and an Escape that throws away a page of
 * code is how it gets lost.
 *
 * shadcn's textarea is a styled `<textarea>`; this is that, wearing `inputBase`.
 */
export function CodeArea({ value, onChange, onSubmit, disabled, ariaLabel, className }: {
  value: string;
  onChange: (value: string) => void;
  onSubmit?: () => void;
  disabled?: boolean;
  ariaLabel: string;
  className?: string;
}) {
  return (
    <textarea
      className={cn(
        inputBase,
        "h-auto cursor-text resize-none justify-start py-4 font-mono whitespace-pre select-text",
        "overflow-auto",
        className,
      )}
      value={value}
      disabled={disabled}
      aria-label={ariaLabel}
      spellCheck={false}
      autoCapitalize="off"
      autoCorrect="off"
      wrap="off"
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          onSubmit?.();
        }
      }}
    />
  );
}

/**
 * A colour, as the system's own well. The platform's picker has an eyedropper, which is
 * how a colour is actually chosen, and nothing in the component library picks one.
 *
 * `onChange` hears the colour once, when the picker settles (the DOM's `change`), and
 * not on every position of a drag through it: each report is an edit to the document,
 * and a drag through a hundred colours is one thing to undo. While picking, the well
 * shows what is being picked from a draft kept here.
 */
export function ColorInput({ value, onChange, disabled, ariaLabel }: {
  value: string;
  onChange: (hex: string) => void;
  disabled?: boolean;
  ariaLabel: string;
}) {
  const [draft, setDraft] = useState(value);
  const input = useRef<HTMLInputElement>(null);
  const report = useRef(onChange);
  report.current = onChange;
  useEffect(() => setDraft(value), [value]);
  useEffect(() => {
    const well = input.current;
    if (!well) return;
    const settled = () => report.current(well.value);
    well.addEventListener("change", settled);
    return () => well.removeEventListener("change", settled);
  }, []);
  return (
    <input
      ref={input}
      className="ui-swatch"
      type="color"
      value={draft}
      disabled={disabled}
      aria-label={ariaLabel}
      onChange={(e) => setDraft(e.target.value)}
    />
  );
}

/**
 * A filter field: unlike TextInput it reports every keystroke, because a filter that
 * waits for Enter is not filtering as you type. Escape empties it, and a clear button
 * shows while there is text so the mouse has the same way out.
 */
export function SearchInput({ value, onChange, ariaLabel, placeholder, className }: {
  value: string;
  onChange: (value: string) => void;
  ariaLabel: string;
  placeholder?: string;
  className?: string;
}) {
  return (
    // The wrapper is the field and the input inside it is bare. The magnifier used to be
    // laid over a padded input, which cost the text a gutter far wider than the glyph,
    // and the focus ring lifts whatever it is on above its neighbours, so a focused
    // input painted its own fill over the icon. As siblings in one row the text starts
    // where the icon ends and the ring goes round all of it.
    <div
      className={cn(
        fieldFrame,
        "flex min-w-0 flex-1 items-center gap-3 ps-4",
        "text-fg-faint transition-colors duration-quick ease-standard",
        "has-focus-visible:focus-ring",
        value === "" ? "pe-4" : "pe-1",
        className,
      )}
    >
      <Icon name="search" className="pointer-events-none shrink-0" />
      <input
        className={cn(fieldText, "h-full min-w-0 flex-1 cursor-text bg-transparent outline-none select-text")}
        type="text"
        role="searchbox"
        value={value}
        placeholder={placeholder}
        aria-label={ariaLabel}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          // Only swallow Escape while there is something to clear, so an empty field
          // still lets Escape reach whatever else is listening for it.
          if (e.key === "Escape" && value !== "") {
            e.preventDefault();
            e.stopPropagation();
            onChange("");
          }
        }}
      />
      {value !== "" && (
        <IconButton
          size="small"
          icon="close"
          label="Clear search"
          onClick={() => onChange("")}
        />
      )}
    </div>
  );
}

/**
 * A message being written: a text box with no frame, for a strip that is already one.
 * It reports every keystroke, Enter sends, and Shift-Enter starts a new line, which
 * matters for anyone pasting something with shape to it.
 *
 * shadcn has no composer; this is its textarea wearing the shared field text, and
 * nothing a panel styles for itself.
 */
export function Composer({ value, onChange, onSubmit, ariaLabel, placeholder }: {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  ariaLabel: string;
  placeholder?: string;
}) {
  return (
    <textarea
      className={cn(
        fieldText,
        "min-w-0 flex-1 cursor-text resize-none self-center border-0 bg-transparent p-0 outline-none select-text",
        "placeholder:text-fg-faint",
      )}
      rows={1}
      value={value}
      placeholder={placeholder}
      aria-label={ariaLabel}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          onSubmit();
        }
      }}
    />
  );
}

/**
 * Number input built on TextInput; text that is not a number is ignored.
 *
 * Whole numbers unless `precision` says how many decimal places the value has. What is
 * typed is rounded to that and brought inside `min` and `max` before it is committed,
 * so a field can never hand back a value its slider could not have.
 */
export function NumberInput({ value, onCommit, disabled, ariaLabel, precision = 0, min, max, step, className }: {
  value: number;
  onCommit: (value: number) => void;
  disabled?: boolean;
  ariaLabel?: string;
  precision?: number;
  min?: number;
  max?: number;
  /**
   * How much one pixel of a sideways drag on the number changes it. Given, the field
   * can be scrubbed as well as typed in, which is how every editor's numbers work:
   * press on the number and drag. A press that does not move is still a click.
   */
  step?: number;
  className?: string;
}) {
  const scale = 10 ** precision;
  const within = (next: number) =>
    Math.min(max ?? Infinity, Math.max(min ?? -Infinity, Math.round(next * scale) / scale));
  const [scrubbed, setScrubbed] = useState<number | null>(null);
  const scrub = useRef<{ from: number; at: number; moved: boolean } | null>(null);
  // What is shown while scrubbing is where the drag has got to; the document hears
  // once, when it is let go, so a drag is one step to undo as a slider's is.
  useEffect(() => setScrubbed(null), [value]);
  const scrubbing: ScrubHandlers =
    step === undefined || disabled
      ? {}
      : {
          onPointerDown: (e) => {
            // A field already being typed in is being typed in: the drag there
            // selects text, as it should.
            if (document.activeElement === e.currentTarget || e.button !== 0) return;
            scrub.current = { from: value, at: e.clientX, moved: false };
            e.currentTarget.setPointerCapture(e.pointerId);
          },
          onPointerMove: (e) => {
            const started = scrub.current;
            if (!started) return;
            const travelled = e.clientX - started.at;
            // A few pixels of slack, so a click with an unsteady hand is still a click.
            if (!started.moved && Math.abs(travelled) < SCRUB_SLACK) return;
            started.moved = true;
            setScrubbed(within(started.from + travelled * step));
          },
          onPointerUp: (e) => {
            const started = scrub.current;
            scrub.current = null;
            if (!started?.moved) return;
            e.currentTarget.blur();
            const next = within(started.from + (e.clientX - started.at) * step);
            if (next !== value) onCommit(next);
            else setScrubbed(null);
          },
          onPointerCancel: () => {
            scrub.current = null;
            setScrubbed(null);
          },
        };
  return (
    <TextInput
      numeric
      className={cn(step !== undefined && !disabled && "cursor-ew-resize focus:cursor-text", className)}
      value={(scrubbed ?? value).toFixed(precision)}
      disabled={disabled}
      ariaLabel={ariaLabel}
      inputProps={scrubbing}
      onCommit={(text) => {
        // An emptied field is nothing typed, not a zero: `Number("")` is 0, and
        // clearing a speed to retype it must not set the clip to its slowest.
        if (text.trim() === "") return;
        const typed = Number(text);
        if (!Number.isFinite(typed)) return;
        const rounded = Math.round(typed * scale) / scale;
        onCommit(Math.min(max ?? Infinity, Math.max(min ?? -Infinity, rounded)));
      }}
    />
  );
}

export interface SelectOption {
  value: string;
  label: string;
}

export function Select({ value, options, onChange, disabled, ariaLabel }: {
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  const container = useOverlayContainer();
  const [open, setOpen] = useOverlayOpen();
  return (
    <SelectPrimitive.Root value={value} onValueChange={onChange} disabled={disabled} open={open} onOpenChange={setOpen}>
      <SelectPrimitive.Trigger className={cn(inputBase, "gap-4")} aria-label={ariaLabel}>
        <SelectPrimitive.Value />
        <SelectPrimitive.Icon asChild>
          <Icon name="chevronDown" className="text-fg-muted" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal container={container}>
        <SelectPrimitive.Content
          className={cn(overlayMenuPanel, "w-(--radix-select-trigger-width)")}
          data-surface="well"
          position="popper"
          sideOffset={4}
        >
          <SelectPrimitive.Viewport>
            {options.map((o) => (
              <SelectPrimitive.Item key={o.value} value={o.value} className={overlayItem}>
                <SelectPrimitive.ItemText>{o.label}</SelectPrimitive.ItemText>
                <SelectPrimitive.ItemIndicator className="ms-auto ps-6">
                  <Icon name="check" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}

/**
 * A real box with a drawn check, not the browser's widget tinted with `accent-color`.
 * The native control cannot take the product's radius, border or focus ring, which is
 * most of why it used to read as something pasted in from another application.
 */
export function Checkbox({ checked, onChange, disabled, ariaLabel }: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  return (
    <CheckboxPrimitive.Root
      className={cn(
        controlBase,
        // The small corner, not the control's: at a field's radius a box this size is a
        // circle, and a round box with a tick in it reads as a radio.
        "size-icon justify-self-start rounded-clip border border-edge-strong bg-field",
        "data-[state=checked]:border-accent data-[state=checked]:bg-accent data-[state=checked]:text-fg-on-accent",
        "[&_svg]:size-6",
      )}
      checked={checked}
      disabled={disabled}
      aria-label={ariaLabel}
      onCheckedChange={(next) => onChange(next === true)}
    >
      <CheckboxPrimitive.Indicator asChild>
        <Icon name="check" />
      </CheckboxPrimitive.Indicator>
    </CheckboxPrimitive.Root>
  );
}

export interface RadioOption {
  value: string;
  label: string;
  /** One line saying what choosing this does. */
  detail?: string;
}

/**
 * Exclusive choices, all of them visible at once and each with room for a line of
 * explanation. Use it where the choice deserves to be read before it is made; use
 * Select where the options are a list of names and the panel has no room.
 *
 * `Row` supplies the hover and selected fills that every other choosable thing in the
 * app uses, so a chosen export preset and a chosen clip are marked the same way.
 */
export function RadioGroup({ value, options, onChange, name, ariaLabel }: {
  value: string;
  options: RadioOption[];
  onChange: (value: string) => void;
  /** Ties the inputs into one group, so only one can be chosen and arrows move within it. */
  name: string;
  ariaLabel: string;
}) {
  return (
    <RadioGroupPrimitive.Root
      className="grid gap-2"
      value={value}
      name={name}
      aria-label={ariaLabel}
      onValueChange={onChange}
    >
      {options.map((option) => (
        // The whole card is the target, so the Item *is* the row rather than a dot
        // inside it: clicking the explanation chooses the option, as it must.
        <RadioGroupPrimitive.Item key={option.value} value={option.value} asChild>
          <Row
            element="div"
            // Not `controlBase`: that describes a control one line tall, and its
            // `whitespace-nowrap` would stop an option's explanation wrapping inside
            // the card. A card takes the parts of it that are about being a target.
            className={cn(
              "grid-lead grid cursor-default gap-5 rounded-control p-5 text-start",
              "outline-none focus-visible:focus-ring",
            )}
            marker="outline"
            selected={option.value === value}
          >
            <span
              className={cn(
                // The dot sits on the first line of the label rather than centred
                // against a block that may be one line or two.
                "mt-1 grid size-icon place-items-center self-start rounded-round",
                "border border-edge-strong bg-field",
                option.value === value && "border-accent-mark",
              )}
            >
              <RadioGroupPrimitive.Indicator className="size-dot rounded-round bg-accent-mark" />
            </span>
            {/* min-w-0, or a grid child keeps its content's intrinsic width and a long
                explanation runs out past the card instead of wrapping inside it. */}
            <span className="grid min-w-0 gap-1">
              <span>{option.label}</span>
              {option.detail && <span className="text-label text-fg-muted">{option.detail}</span>}
            </span>
          </Row>
        </RadioGroupPrimitive.Item>
      ))}
    </RadioGroupPrimitive.Root>
  );
}

/** A rail drawn as what moving along it does, in place of the accent's travelled part. */
export type SliderRamp = "tone" | "saturation" | "temperature" | "tint";

/** How long a slider waits for a committed value to come back before giving up on it. */
const SETTLE_MS = 600;

/**
 * A slider.
 *
 * `onChange` hears every position while it is dragged, for something that should
 * follow the hand, such as a zoom. `onCommit` hears once, when it is let go, for
 * something that should be one step to undo, which is anything in the document: a drag
 * across a hundred positions is one change, not a hundred. With only `onCommit` the
 * handle still moves under the pointer, from a draft kept here.
 *
 * Double clicking puts it back to `resetTo`, the way every editor's sliders do.
 */
export function Slider({ value, min, max, step, onChange, onCommit, resetTo, disabled, ariaLabel, className, ramp }: {
  value: number;
  min: number;
  max: number;
  step: number;
  onChange?: (value: number) => void;
  onCommit?: (value: number) => void;
  resetTo?: number;
  disabled?: boolean;
  ariaLabel: string;
  ramp?: SliderRamp;
  className?: string;
}) {
  const [draft, setDraft] = useState<number | null>(null);
  const settle = useRef<number | undefined>(undefined);
  // A value that arrives from outside while nothing is being dragged replaces the
  // draft: an undo, or another control setting the same thing.
  useEffect(() => setDraft(null), [value]);
  useEffect(() => () => window.clearTimeout(settle.current), []);
  const shown = Math.min(max, Math.max(min, draft ?? value));
  return (
    <SliderPrimitive.Root
      // The row is the target, not the rail: two pixels cannot be aimed at, a control's
      // height can.
      className={cn(
        "relative flex h-control w-full touch-none items-center select-none",
        "data-[disabled]:opacity-disabled",
        className,
      )}
      min={min}
      max={max}
      step={step}
      value={[shown]}
      disabled={disabled}
      onValueChange={(values) => {
        const next = values[0];
        if (next === undefined) return;
        setDraft(next);
        onChange?.(next);
      }}
      onValueCommit={(values) => {
        const next = values[0];
        if (next === undefined || next === value) {
          setDraft(null);
          return;
        }
        onCommit?.(next);
        // The handle stays where it was let go until the new value comes back, so it
        // does not jump home and out again across the round trip. But a commit can be
        // refused, a locked track or a value the document will not take, and then no
        // new value ever comes: without this the handle would sit for good on a
        // position the document does not have.
        window.clearTimeout(settle.current);
        settle.current = window.setTimeout(() => setDraft(null), SETTLE_MS);
      }}
      onDoubleClick={() => {
        if (resetTo === undefined || disabled || resetTo === value) return;
        onChange?.(resetTo);
        onCommit?.(resetTo);
      }}
    >
      <SliderPrimitive.Track data-grade-ramp={ramp} className="relative h-slider-track w-full grow overflow-hidden rounded-round bg-edge-strong">
        {/* The travelled part is the accent, because a slider is a value being set and
            the accent is the colour of committing one. */}
        {!ramp && <SliderPrimitive.Range className="absolute h-full bg-accent-mark" />}
      </SliderPrimitive.Track>
      <SliderPrimitive.Thumb
        className={cn(
          controlBase,
          // White, not the accent: the travelled range already carries the accent, and a
          // handle has to be found against the rail rather than agree with it.
          "block size-slider-thumb rounded-round bg-fg shadow-popover",
        )}
        aria-label={ariaLabel}
      />
    </SliderPrimitive.Root>
  );
}

/**
 * On or off, for a thing that is either there or not: an effect, a whole section. A
 * checkbox says "this is true"; a switch says "this is running", which is the
 * difference between Uniform Scale and Stabilise.
 */
export function Switch({ checked, onChange, disabled, ariaLabel }: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  ariaLabel: string;
}) {
  return (
    <SwitchPrimitive.Root
      className={cn(
        controlBase,
        "h-switch-height w-switch-width justify-start rounded-round border border-edge-strong bg-field p-hairline",
        "data-[state=checked]:border-accent data-[state=checked]:bg-accent",
      )}
      checked={checked}
      disabled={disabled}
      aria-label={ariaLabel}
      onCheckedChange={onChange}
    >
      <SwitchPrimitive.Thumb
        className={cn(
          "block aspect-square h-full rounded-round bg-fg-muted data-[state=checked]:bg-fg-on-accent",
          "transition-transform duration-quick ease-standard",
          // The knob travels the rail less its own width and the two hairlines.
          "data-[state=checked]:translate-x-[calc(var(--size-switch-width)-var(--size-switch-height))]", // design-allow: derived from two tokens
        )}
      />
    </SwitchPrimitive.Root>
  );
}

/**
 * One parameter: its label, a slider to set it, the number it is at, and a button that
 * puts it back.
 *
 * The four always sit on the same four columns (`grid-param`), so a panel of these has
 * one left edge for its sliders, one right edge, and a column of numbers, which is what
 * makes a dozen controls read as a table of values rather than a dozen controls. The
 * reset keeps its column even when there is nothing to reset, for the same reason.
 *
 * `value` and everything else here is in the unit the person reads, a percentage or
 * decibels or pixels. The document's thousandths are the caller's to convert.
 */
export function Param({ label, unit, value, min, max, step, precision = 0, resetTo, onCommit, onChange, disabled, sliderMin, sliderMax, ramp }: {
  label: string;
  /** A rail that shows what the value does, for a colour control. */
  ramp?: SliderRamp;
  /**
   * What the number is counted in, such as % or dB. Kept out of the label, where it
   * made every name end in a symbol, and said on hover and to a screen reader instead.
   */
  unit?: string;
  value: number;
  min: number;
  max: number;
  step: number;
  precision?: number;
  /** The value the reset button puts back, and a double click on the slider. */
  resetTo: number;
  onCommit: (value: number) => void;
  /**
   * Hears every position while the slider is dragged, for showing what the value
   * would do before it is set. The document is still told once, by `onCommit`.
   */
  onChange?: (value: number) => void;
  disabled?: boolean;
  /**
   * A narrower range for the slider than for the number, when the useful part of a
   * range is a small part of the allowed one. A speed may be typed up to 1600%, but a
   * slider that long has every ordinary value crowded into its first tenth.
   */
  sliderMin?: number;
  sliderMax?: number;
}) {
  const changed = value !== resetTo;
  return (
    <div className="grid-param grid min-h-control items-center gap-4 text-label" title={unit ? `${label}, in ${unit}` : undefined}>
      {/* The name ends where the slider starts and the number starts where it ends, so
          the three read as one thing and the eye does not cross the panel between them. */}
      <span className="truncate text-end text-fg-muted">{label}</span>
      <Slider
        value={value}
        min={sliderMin ?? min}
        max={sliderMax ?? max}
        step={step}
        resetTo={resetTo}
        disabled={disabled}
        ariaLabel={label}
        ramp={ramp}
        onChange={onChange}
        onCommit={onCommit}
      />
      <NumberInput
        // A number, not a box: no fill, so a column of them reads as values beside
        // their sliders. The field comes back under the pointer and while it is being
        // typed in, which is when it matters that it is one.
        className="bg-transparent px-1 text-start hover:bg-field focus:bg-field"
        value={value}
        min={min}
        max={max}
        precision={precision}
        step={step}
        disabled={disabled}
        ariaLabel={unit ? `${label} value, in ${unit}` : `${label} value`}
        onCommit={onCommit}
      />
      <IconButton
        size="small"
        icon="reset"
        label={`Reset ${label.toLowerCase()}`}
        // Always there, and dim while there is nothing to put back, as Resolve's is:
        // a control that only appears once a value has moved is one nobody knows is
        // there until they have already needed it.
        disabled={!changed || disabled}
        onClick={() => onCommit(resetTo)}
      />
    </div>
  );
}
