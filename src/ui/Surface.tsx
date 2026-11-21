import type { ReactNode } from "react";
import { cn } from "../lib/cn";

/**
 * A page whose content is itself cards, and the rows it lays them out in.
 *
 * Most pages are one dock panel each, and the dock gives every panel its card: an
 * outline, a corner and a gap round it. A page that is several regions at once, as the
 * colour page is, cannot be that, and drawing its own regions inside the dock's frame
 * put a box in a box with their outlines touching at the window's edge.
 *
 * A `Stack` says the page is at the level the dock would otherwise be: it takes no
 * frame, and its regions take one each, at the same gap, so a region sits exactly where
 * a docked panel would. A `Row` is several regions side by side and is not itself a
 * region.
 *
 * Both are the one attribute the rule in `src/styles.css` reads, with a name on it, so
 * a page does not have to know the attribute or repeat what a card looks like. The
 * levels are described there in full; the short version is that a card never contains a
 * card.
 */
export function Stack({ as: Tag = "div", children, className, ...rest }: {
  as?: "div" | "main" | "section";
  children: ReactNode;
  className?: string;
  "aria-label"?: string;
  "data-surface"?: string;
}) {
  return (
    <Tag className={cn("h-full", className)} data-stack {...rest}>
      {children}
    </Tag>
  );
}

/** Regions side by side inside a stack. Not a card; what it holds are cards. */
function Row({ children, className, ...rest }: {
  children: ReactNode;
  className?: string;
  "data-managed"?: boolean;
}) {
  return (
    <div className={className} data-row {...rest}>
      {children}
    </div>
  );
}

/**
 * `Stack.Row`, rather than an export of its own: a row only means anything inside a
 * stack, and `Row` on its own is already a row of a list.
 */
Stack.Row = Row;
