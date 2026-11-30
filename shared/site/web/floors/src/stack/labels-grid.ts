// SPDX-License-Identifier: GPL-3.0-or-later
// Label placement for the solid floors view (ADR-122 Amendment 1, A3): labels
// are DOM at a constant screen size, placed by ONE greedy pass and shown only
// where they do not collide. Pure: boxes in, placed boxes out.
//
// Collision is checked through a uniform screen grid, so a pass over n
// candidates costs about n times the (small, bounded) number of boxes per
// cell, not n². `placeLabelsBrute` is the O(n²) reference the tests hold it to.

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
}

/** A placed label's box. */
export interface PlacedLabel {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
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
function inside(c: LabelCandidate, width: number, height: number): boolean {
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

/** Whether two boxes share interior area (touching edges do not collide). */
export function overlaps(a: PlacedLabel, b: PlacedLabel): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

function box(c: LabelCandidate): PlacedLabel {
  return { id: c.id, x: c.x, y: c.y, w: c.w, h: c.h };
}

/**
 * Place labels greedily, in `order`: a candidate wholly inside the viewport
 * is placed when it is forced or overlaps no label placed before it. Returns
 * the placed labels in placement order. Forced labels may overlap each other.
 */
export function placeLabels(
  candidates: readonly LabelCandidate[],
  width: number,
  height: number,
): PlacedLabel[] {
  const cols = Math.max(1, Math.ceil(width / LABEL_CELL));
  const rows = Math.max(1, Math.ceil(height / LABEL_CELL));
  const cells: number[][] = Array.from({ length: cols * rows }, () => []);
  const placed: PlacedLabel[] = [];
  // a per-candidate stamp, so a box spanning several cells is tested once
  const stamp: number[] = [];
  let tick = 0;
  const span = (lo: number, len: number, n: number): [number, number] => [
    Math.min(n - 1, Math.floor(lo / LABEL_CELL)),
    Math.min(n - 1, Math.floor((lo + len) / LABEL_CELL)),
  ];

  for (const i of order(candidates)) {
    const c = candidates[i] as LabelCandidate;
    if (!inside(c, width, height)) continue;
    const b = box(c);
    const [c0, c1] = span(c.x, c.w, cols);
    const [r0, r1] = span(c.y, c.h, rows);
    if (c.force !== true) {
      tick++;
      let hit = false;
      for (let r = r0; r <= r1 && !hit; r++) {
        for (let q = c0; q <= c1 && !hit; q++) {
          for (const k of cells[r * cols + q] as number[]) {
            if (stamp[k] === tick) continue;
            stamp[k] = tick;
            if (overlaps(b, placed[k] as PlacedLabel)) {
              hit = true;
              break;
            }
          }
        }
      }
      if (hit) continue;
    }
    const k = placed.length;
    placed.push(b);
    for (let r = r0; r <= r1; r++)
      for (let q = c0; q <= c1; q++) (cells[r * cols + q] as number[]).push(k);
  }
  return placed;
}

/** The same pass, checking every placed box: O(n²). The reference `placeLabels` must equal. */
export function placeLabelsBrute(
  candidates: readonly LabelCandidate[],
  width: number,
  height: number,
): PlacedLabel[] {
  const placed: PlacedLabel[] = [];
  for (const i of order(candidates)) {
    const c = candidates[i] as LabelCandidate;
    if (!inside(c, width, height)) continue;
    const b = box(c);
    if (c.force === true || !placed.some((p) => overlaps(b, p))) placed.push(b);
  }
  return placed;
}
