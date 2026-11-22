// The transitions there are, to drag onto a cut. Shown in the media panel, beside the
// footage and the timelines, because that is where things are dragged to the timeline
// from: Resolve keeps them a tab away from its media pool for the same reason.
//
// A row is dragged to the timeline and dropped on the cut between two clips, the way
// it is done in every editor. Double clicking one, or pressing Return on it, puts it on
// the cut into each selected clip instead, which is the way that needs no pointer.

import type { TransitionKind } from "../bindings/TransitionKind";
import { setTransition } from "../edits";
import { notify, useActiveSequence, useDocument, useViewport } from "../store";
import { TRANSITION_DRAG_TYPE, TRANSITIONS, transitionDrag } from "../transitions";
import { EmptyState, Icon, List, Note, Row } from "../ui";

export function TransitionList({ query }: { query: string }) {
  const sequence = useActiveSequence();
  const selection = useViewport((s) => s.selection);
  const editAll = useDocument((s) => s.editAll);

  /** Onto the cut into every selected clip that has one, at the length it has or a second. */
  const apply = (kind: TransitionKind) => {
    if (!sequence) return;
    const chosen = new Set(selection);
    const rate = sequence.format.frameRate;
    const second = Math.max(1, Math.round(rate.num / rate.den));
    const targets = sequence.tracks
      .filter((track) => !track.locked)
      .flatMap((track) =>
        track.clips.filter(
          (clip) => chosen.has(clip.id) && track.clips.some((c) => c.start + c.duration === clip.start),
        ),
      );
    if (targets.length === 0) {
      notify("info", "Select the clip after a cut, or drag the transition onto the cut.");
      return;
    }
    // Each at its own length, so one that is already there keeps it, and all of
    // them as one step to undo. A picture and its linked sound are one transition.
    const seen = new Set<string>();
    const commands = targets
      .filter((clip) => {
        const key = clip.link ?? clip.id;
        return !seen.has(key) && !!seen.add(key);
      })
      .map((clip) => setTransition([clip.id], clip.transitionIn ? clip.fadeIn : second, { kind }));
    void editAll(commands);
  };

  const wanted = query.trim().toLowerCase();
  const shown = TRANSITIONS.filter((t) => t.title.toLowerCase().includes(wanted));
  if (shown.length === 0) return <EmptyState>{`No transition matches “${query.trim()}”.`}</EmptyState>;
  return (
    <>
      <List label="Transitions">
        {shown.map(({ kind, title, icon }) => (
          <Row
            key={kind}
            marker="none"
            className="flex cursor-grab items-center gap-6 px-6 py-3"
            draggable
            tabIndex={0}
            title="Drag onto a cut, or double click to put it on the selected clip"
            onDragStart={(e) => {
              e.dataTransfer.setData(TRANSITION_DRAG_TYPE, kind);
              e.dataTransfer.effectAllowed = "copy";
              transitionDrag.current = kind;
            }}
            onDragEnd={() => {
              transitionDrag.current = null;
            }}
            onDoubleClick={() => apply(kind)}
            onKeyDown={(e) => {
              if (e.key === "Enter") apply(kind);
            }}
          >
            <Icon name={icon} className="text-fg-muted" />
            <span>{title}</span>
          </Row>
        ))}
      </List>
      <Note>Drag one onto the cut between two clips.</Note>
    </>
  );
}
