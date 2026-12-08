// SPDX-License-Identifier: GPL-3.0-or-later
// Label placement for the solid floors view (ADR-122 Amendment 1, A3): labels
// are DOM at a constant screen size, placed by ONE greedy pass and shown only
// where they do not collide. Pure: boxes in, placed boxes out.
//
// Collision is checked through a uniform screen grid, so a pass over n
// candidates costs about n times the (small, bounded) number of boxes per
// cell, not n². `placeLabelsBrute` is the O(n²) reference the tests hold it to.
//
// A label a click lands on (a region's button) also keeps off the hit
// targets: either wholly (`clickable: true`), or only its centre
// (`"centre"`), for a label drawn under the targets, so a target keeps its
// click where they overlap and the label keeps the click at its centre.

/** A label that wants a place: its box in CSS px (x, y = top-left corner). */
export interface LabelCandidate {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Higher is placed first. */
  priority: number;
  /** Placed even over others (the selection, the pin). Still not placed off-screen. */
  force?: boolean;
  /**
   * Never lost (a floor's name): when none of its places is free, it takes
   * the first of them wholly on screen that overlaps no label placed before
   * it, else the first wholly on screen, over the hit targets if it must.
   */
  keep?: boolean;
  /**
   * Takes clicks, so it is not placed over a hit target (unless forced):
   * `true`, no part of it; `"centre"`, not its centre (it is drawn under the
   * targets, so they keep their clicks where it overlaps them).
   */
  clickable?: boolean | "centre";
  /**
   * Other places it may stand, tried in order when its own box is not free
   * (the cartographer's preferred positions: a region's label inside its
   * block's edge, then outside it, then along the other edge). A forced
   * label takes its own box only.
   */
  alts?: readonly { x: number; y: number; w: number; h: number }[];
}

/** A placed label's box. */
export interface PlacedLabel {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Which of its `alts` it took, from 1; absent when it took its own box. */
  at?: number;
}

/** The grid's cell side in CSS px: about one short label wide. */
export const LABEL_CELL = 64;

/**
 * The order of the greedy pass: forced first, then by priority (highest
 * first), then by input order, so the result is deterministic.
 */
function order(cands: readonly LabelCandidate[]): number[] {
  const idx = cands.map((_, i) => i);
  idx.sort((i, j) => {
    const a = cands[i] as LabelCandidate;
    const b = cands[j] as LabelCandidate;
    const fa = a.force === true ? 1 : 0;
    const fb = b.force === true ? 1 : 0;
    if (fa !== fb) return fb - fa;
    if (a.priority !== b.priority) return b.priority - a.priority;
    return i - j;
  });
  return idx;
}

/** Whether a box lies wholly inside the viewport, with finite, non-negative sides. */
function inside(
  c: { x: number; y: number; w: number; h: number },
  width: number,
  height: number,
): boolean {
  return (
    Number.isFinite(c.x) &&
    Number.isFinite(c.y) &&
    Number.isFinite(c.w) &&
    Number.isFinite(c.h) &&
    c.w >= 0 &&
    c.h >= 0 &&
    c.x >= 0 &&
    c.y >= 0 &&
    c.x + c.w <= width &&
    c.y + c.h <= height
  );
}

/**
 * A box's centre as a box: one CSS px square, so a target whose interior
 * holds the centre overlaps it, and one whose edge only touches it does not.
 */
export function centreOf(b: PlacedLabel): PlacedLabel {
  return { id: b.id, x: b.x + b.w / 2 - 0.5, y: b.y + b.h / 2 - 0.5, w: 1, h: 1 };
}

/** Whether two boxes share interior area (touching edges do not collide). */
export function overlaps(a: PlacedLabel, b: PlacedLabel): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

function box(c: LabelCandidate): PlacedLabel {
  return { id: c.id, x: c.x, y: c.y, w: c.w, h: c.h };
}

/** A candidate's places in the order they are tried: its own box, then its alternatives. */
function places(c: LabelCandidate): PlacedLabel[] {
  const own = box(c);
  if (c.force === true || !c.alts) return [own];
  return [own, ...c.alts.map((a, i) => ({ id: c.id, x: a.x, y: a.y, w: a.w, h: a.h, at: i + 1 }))];
}

/** A uniform grid of boxes: what overlaps a box, testing each stored box once. */
function grid(width: number, height: number) {
  const cols = Math.max(1, Math.ceil(width / LABEL_CELL));
  const rows = Math.max(1, Math.ceil(height / LABEL_CELL));
  const cells: number[][] = Array.from({ length: cols * rows }, () => []);
  const boxes: PlacedLabel[] = [];
  // a per-query stamp, so a box spanning several cells is tested once
  const stamp: number[] = [];
  let tick = 0;
  // clamped at both ends: a target may lie partly off-screen
  const span = (lo: number, len: number, n: number): [number, number] => [
    Math.max(0, Math.min(n - 1, Math.floor(lo / LABEL_CELL))),
    Math.max(0, Math.min(n - 1, Math.floor((lo + len) / LABEL_CELL))),
  ];
  const each = (b: PlacedLabel, f: (cell: number[]) => boolean | void) => {
    const [c0, c1] = span(b.x, b.w, cols);
    const [r0, r1] = span(b.y, b.h, rows);
    for (let r = r0; r <= r1; r++)
      for (let q = c0; q <= c1; q++) if (f(cells[r * cols + q] as number[]) === true) return;
  };
  return {
    add(b: PlacedLabel) {
      const k = boxes.length;
      boxes.push(b);
      each(b, (cell) => void cell.push(k));
    },
    hits(b: PlacedLabel): boolean {
      tick++;
      let hit = false;
      each(b, (cell) => {
        for (const k of cell) {
          if (stamp[k] === tick) continue;
          stamp[k] = tick;
          if (overlaps(b, boxes[k] as PlacedLabel)) return (hit = true);
        }
        return false;
      });
      return hit;
    },
  };
}

/** Whether a target's sides are finite numbers, so it can stand in a grid. */
const finite = (t: PlacedLabel) =>
  [t.x, t.y, t.w, t.h].every(Number.isFinite) && t.w >= 0 && t.h >= 0;

/**
 * Place labels greedily, in `order`: a candidate wholly inside the viewport
 * is placed when it is forced, or overlaps no label placed before it and,
 * when it is clickable, no box in `targets`; a kept one, with no such place,
 * takes its first place on screen clear of labels, else its first on screen. Returns the placed labels in
 * placement order. Forced labels may overlap each other and any target.
 */
export function placeLabels(
  candidates: readonly LabelCandidate[],
  width: number,
  height: number,
  targets: readonly PlacedLabel[] = [],
): PlacedLabel[] {
  const labels = grid(width, height);
  const hitTargets = grid(width, height);
  for (const t of targets) if (finite(t)) hitTargets.add(t);
  const placed: PlacedLabel[] = [];
  for (const i of order(candidates)) {
    const c = candidates[i] as LabelCandidate;
    const on = places(c).filter((b) => inside(b, width, height));
    const b =
      on.find(
        (b) =>
          c.force === true ||
          (!labels.hits(b) &&
            !(c.clickable === true && hitTargets.hits(b)) &&
            !(c.clickable === "centre" && hitTargets.hits(centreOf(b)))),
      ) ?? (c.keep === true ? (on.find((b) => !labels.hits(b)) ?? on[0]) : undefined);
    if (!b) continue;
    placed.push(b);
    labels.add(b);
  }
  return placed;
}

/** The same pass, checking every placed box: O(n²). The reference `placeLabels` must equal. */
export function placeLabelsBrute(
  candidates: readonly LabelCandidate[],
  width: number,
  height: number,
  targets: readonly PlacedLabel[] = [],
): PlacedLabel[] {
  const placed: PlacedLabel[] = [];
  const ts = targets.filter(finite);
  for (const i of order(candidates)) {
    const c = candidates[i] as LabelCandidate;
    const on = places(c).filter((b) => inside(b, width, height));
    const clear = (b: PlacedLabel) => !placed.some((p) => overlaps(b, p));
    const free = (b: PlacedLabel) =>
      clear(b) &&
      !(c.clickable === true && ts.some((t) => overlaps(b, t))) &&
      !(c.clickable === "centre" && ts.some((t) => overlaps(centreOf(b), t)));
    const b =
      on.find((b) => c.force === true || free(b)) ??
      (c.keep === true ? (on.find(clear) ?? on[0]) : undefined);
    if (b) placed.push(b);
  }
  return placed;
}
