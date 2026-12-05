// SPDX-License-Identifier: GPL-3.0-or-later
// A region too small on screen collapses to a count (ADR-122 Amendment 4,
// B11). Pure: a floor's group tree, each region's size and the camera's
// screen map in; the regions drawn as one node out, and what each stands for.
//
// - A leaf grid is too small to click when a click at a leaf's centre can
//   land on a neighbour: the targets are HIT px squares, so that is when a
//   neighbouring leaf (across, down or diagonal, one LEAF_PITCH away) sits
//   less than HIT/2 px off on both screen axes. Only the neighbours a grid
//   has count: one leaf has none, and a single row (up to LEAF_COLUMNS) has
//   only those across. With the orthographic camera that depends on the
//   camera and the grid's size only.
//   PROVISIONAL: B13's check fixes the threshold; this is the browser test's
//   invariant (a click at any visible target's centre lands on it), kept as
//   the view zooms out.
// - A region is open when its leaves are clickable and each region inside it
//   is open or, collapsed, is big enough on screen to hold one target (HIT px
//   both ways). Otherwise it collapses. Only the outermost collapsed region
//   is drawn; what is inside it is hidden and stands for it.
// - A rack the model gives a height keeps B9's rule (#1163) and never
//   collapses; a region holding one collapses if the rack is too small to
//   hold a target. An unplaced bucket names a kind, not a place, and never
//   collapses; a region inside one still can.
//
// Semantic zoom, never a filter: nothing leaves the model or the selection.
// The mount draws a collapsed region as its outline and one labelled target
// with the count, ends at its centre every link of what it hides, and lights
// it when anything it hides is lit.

import type { P3 } from "./contract";
import type { FloorTree, TreeRegion } from "./group-tree";
import { LEAF_COLUMNS, LEAF_PITCH } from "./pack";

/** A point or offset on screen, in CSS px. */
export interface ScreenVec {
  x: number;
  y: number;
}

/** A collapsed region. */
export interface Collapsed {
  floor: string;
  /** The tree key ("r:…" or "g:…"). */
  key: string;
  /** The region's node id: a region's own, or a group's parent's. */
  id: string;
  /** The id its hidden contents' links end at (`collapsedEnd`). */
  end: string;
  /** The map nodes it hides on its floor: leaves and the regions inside it. */
  count: number;
}

/** What a camera collapses. */
export interface Collapse {
  /** By `collapsedEnd(floor, key)`, in floor and tree order. */
  regions: Map<string, Collapsed>;
  /** Every hidden node id, and every hidden region's tree key on its floor, to its region's `end`. */
  hidden: Map<string, string>;
}

/** The internal id a collapsed region's links end at: never a node id (it starts with NUL). */
export function collapsedEnd(floor: string, key: string): string {
  return `\u0000${floor}\u0000${key}`;
}

/** The key `Collapse.hidden` holds a hidden region under. */
export function hiddenRegion(floor: string, key: string): string {
  return `${floor}\u0000${key}`;
}

/** Whether two targets `v` px apart can be told apart by a click at either's centre. */
export function apart(v: ScreenVec, hit: number): boolean {
  return Math.max(Math.abs(v.x), Math.abs(v.y)) >= hit / 2;
}

/**
 * Whether the neighbours in a grid of `n` leaves are apart on screen: none
 * for one leaf, those across for one row, and across, down and both
 * diagonals for more.
 */
export function leavesClickable(screen: (v: P3) => ScreenVec, hit: number, n: number): boolean {
  const p = LEAF_PITCH;
  const steps: P3[] =
    n <= 1
      ? []
      : n <= LEAF_COLUMNS
        ? [[p, 0, 0]]
        : [
            [p, 0, 0],
            [0, 0, p],
            [p, 0, p],
            [p, 0, -p],
          ];
  return steps.every((s) => apart(screen(s), hit));
}

/** Whether a w by d rectangle's screen box holds a whole target. */
export function holdsTarget(
  size: { w: number; d: number },
  screen: (v: P3) => ScreenVec,
  hit: number,
): boolean {
  const a = screen([size.w, 0, 0]);
  const b = screen([0, 0, size.d]);
  return Math.abs(a.x) + Math.abs(b.x) >= hit && Math.abs(a.y) + Math.abs(b.y) >= hit;
}

/**
 * The regions a camera collapses, per floor (B11). `size` gives a region's
 * rectangle by floor and tree key (the scene's regions); `screen` maps a
 * world offset to a screen offset (linear with the orthographic camera).
 */
export function collapseFloors(
  trees: readonly FloorTree[],
  size: (floor: string, key: string) => { w: number; d: number } | undefined,
  screen: (v: P3) => ScreenVec,
  hit: number,
): Collapse {
  const leaves = (n: number) => leavesClickable(screen, hit, n);
  const regions = new Map<string, Collapsed>();
  const hidden = new Map<string, string>();
  for (const t of trees) {
    const holds = (r: TreeRegion) => {
      const s = size(t.floor, r.key);
      return s !== undefined && holdsTarget(s, screen, hit);
    };
    const memo = new Map<string, boolean>();
    const open = (r: TreeRegion): boolean => {
      const known = memo.get(r.key);
      if (known !== undefined) return known;
      const ok =
        (r.elevation !== undefined || leaves(r.members.length)) &&
        r.children.every((c) => (c.elevation ? holds(c) : open(c) || holds(c)));
      memo.set(r.key, ok);
      return ok;
    };
    const hide = (r: TreeRegion, end: string): number => {
      let n = 0;
      for (const m of r.members) {
        hidden.set(m, end);
        n++;
      }
      // a region's children are regions (only a floor's top level holds groups)
      for (const c of r.children) {
        hidden.set(hiddenRegion(t.floor, c.key), end);
        hidden.set(c.id, end);
        n += 1 + hide(c, end);
      }
      return n;
    };
    const walk = (r: TreeRegion) => {
      if (r.role !== "unplaced" && r.elevation === undefined && !open(r)) {
        const end = collapsedEnd(t.floor, r.key);
        regions.set(end, { floor: t.floor, key: r.key, id: r.id, end, count: hide(r, end) });
        return;
      }
      r.children.forEach(walk);
    };
    [...t.regions, ...t.unplaced].forEach(walk);
  }
  return { regions, hidden };
}
