// SPDX-License-Identifier: GPL-3.0-or-later
// Where the «Estás aquí» pin's label goes (ADR-122 Amendment 1, A7). Pure:
// screen-space boxes in, one box and an optional leader line out, so the rule
// is tested as data and the DOM side (here-dom.ts) only applies it.
//
// The rule, as quartz-chord-graph's pin keeps it: the label goes beside the
// element; if that would cover something, it goes to the nearest free space,
// with a leader line from the element; it never covers a node, a name or a
// control. The caller passes every one of those as an obstacle.

import type { Box } from "../labels";

export type { Box };

/** A leader line, from the target's edge to the label's nearest point: [x1, y1, x2, y2]. */
export type Leader = [number, number, number, number];

/**
 * Which rule placed the label: one of the four beside positions, the nearest
 * free box, or, when nothing is free, the least-covering box.
 */
export type HereWhere = "right" | "left" | "above" | "below" | "nearest" | "least";

export interface HerePlacement {
  box: Box;
  leader: Leader | null;
  where: HereWhere;
}

/**
 * The space between the target's ring and the label, in CSS px. Wide enough
 * that the ring's stroke and the label's border never touch, narrow enough
 * that the label still reads as the ring's own.
 */
export const HERE_GAP = 6;
/** The least space between the label and the viewport's edge, in CSS px (the reference's margin). */
export const HERE_EDGE = 4;
/**
 * The least space between the label and any obstacle, in CSS px: touching a
 * name's box would read as one run of text.
 */
export const HERE_CLEARANCE = 2;
/**
 * The search grid's cell, in CSS px: the reference's step. Finer finds spots
 * a few pixels closer at quadratic cost; coarser misses narrow gaps.
 */
export const HERE_STEP = 4;
/**
 * The most grid cells along either side of the viewport. Past it the cell
 * grows, so a huge viewport costs bounded memory and time (512² cells is one
 * 1 MB table, scanned in a few milliseconds).
 */
export const HERE_MAX_GRID = 512;
/**
 * A label within this many gaps of the ring reads as attached to it and gets
 * no leader; farther, the eye needs the line to find what it names.
 */
export const HERE_ADJACENT_GAPS = 2;

/** The pin's wording: «Estás aquí» for a Spanish locale, else English. */
export function hereWording(locale: string): string {
  return locale.trim().toLowerCase().startsWith("es") ? "Estás aquí" : "You are here";
}

const EPS = 1e-6;

const num = (v: number, d = 0): number => (Number.isFinite(v) ? v : d);
const size = (v: number): number => Math.max(0, num(v));

/** The distance from a point to a box (0 inside it). */
export function distanceToBox(b: Box, x: number, y: number): number {
  const dx = Math.max(b.x - x, 0, x - (b.x + b.w));
  const dy = Math.max(b.y - y, 0, y - (b.y + b.h));
  return Math.hypot(dx, dy);
}

/** The point of a box nearest to a point. */
function nearestPoint(b: Box, x: number, y: number): [number, number] {
  return [Math.min(b.x + b.w, Math.max(b.x, x)), Math.min(b.y + b.h, Math.max(b.y, y))];
}

/**
 * An occupancy grid with a summed-area table: how many cells a box touches
 * that an obstacle touches, in O(1). Conservative: a box that touches no
 * occupied cell overlaps no obstacle (both are rounded outward to cells), so
 * "free" is exact in the direction that matters.
 */
interface Grid {
  cell: number;
  cols: number;
  rows: number;
  sat: Int32Array;
}

function span(a: number, len: number, cell: number, n: number): [number, number] {
  const lo = Math.min(n, Math.max(0, Math.floor(a / cell)));
  const hi = Math.min(n, Math.max(0, Math.ceil((a + len) / cell)));
  return [lo, hi];
}

function rasterise(obstacles: readonly Box[], w: number, h: number, cell: number): Grid {
  const cols = Math.max(1, Math.ceil(w / cell));
  const rows = Math.max(1, Math.ceil(h / cell));
  const occ = new Uint8Array(cols * rows);
  for (const o of obstacles) {
    const [ox, oy, ow, oh] = [num(o.x, NaN), num(o.y, NaN), size(o.w), size(o.h)];
    if (!Number.isFinite(ox) || !Number.isFinite(oy) || ow <= 0 || oh <= 0) continue;
    const [c0, c1] = span(ox, ow, cell, cols);
    const [r0, r1] = span(oy, oh, cell, rows);
    for (let r = r0; r < r1; r++) occ.fill(1, r * cols + c0, r * cols + c1);
  }
  const stride = cols + 1;
  const sat = new Int32Array(stride * (rows + 1));
  for (let r = 0; r < rows; r++) {
    let run = 0;
    for (let c = 0; c < cols; c++) {
      run += occ[r * cols + c]!;
      sat[(r + 1) * stride + c + 1] = sat[r * stride + c + 1]! + run;
    }
  }
  return { cell, cols, rows, sat };
}

function hits(g: Grid, b: Box): number {
  const [c0, c1] = span(b.x, b.w, g.cell, g.cols);
  const [r0, r1] = span(b.y, b.h, g.cell, g.rows);
  if (c1 <= c0 || r1 <= r0) return 0;
  const s = g.cols + 1;
  return g.sat[r1 * s + c1]! - g.sat[r0 * s + c1]! - g.sat[r1 * s + c0]! + g.sat[r0 * s + c0]!;
}

/**
 * Place the pin's label for a target ring at (x, y) of radius r.
 *
 * In order:
 * 1. beside the ring, at `gap` from it: right, left, above, below; the first
 *    that is inside the viewport (HERE_EDGE in) and clear of every obstacle
 *    (by HERE_CLEARANCE) wins, with no leader;
 * 2. else the free box nearest the ring, from a scan of the viewport on a
 *    HERE_STEP grid (ties go to the first in reading order, so the result is
 *    deterministic), never covering the ring itself;
 * 3. else, when nothing is free, the box covering the fewest obstacle cells
 *    (then the nearest), preferring boxes off the ring. So this result MAY
 *    overlap an obstacle; `where` is "least" exactly then.
 *
 * A leader is drawn exactly when the box is farther than HERE_ADJACENT_GAPS
 * gaps from the ring, from the ring's edge to the box's nearest point. It
 * never throws: sizes that are negative or not finite count as 0, and a label
 * larger than the viewport is put at its top-left corner.
 */
export function placeHere(
  target: { x: number; y: number; r: number },
  label: { w: number; h: number },
  obstacles: readonly Box[],
  viewport: { w: number; h: number },
  gap: number = HERE_GAP,
): HerePlacement {
  const vw = size(viewport.w);
  const vh = size(viewport.h);
  const w = size(label.w);
  const h = size(label.h);
  const tx = num(target.x);
  const ty = num(target.y);
  const r = size(target.r);
  const g = Number.isFinite(gap) ? Math.max(0, gap) : HERE_GAP;
  const cell = Math.max(HERE_STEP, Math.ceil(Math.max(vw, vh) / HERE_MAX_GRID));
  const grid = rasterise(obstacles, vw, vh, cell);

  const fits = (b: Box): boolean =>
    b.x >= HERE_EDGE - EPS &&
    b.y >= HERE_EDGE - EPS &&
    b.x + b.w <= vw - HERE_EDGE + EPS &&
    b.y + b.h <= vh - HERE_EDGE + EPS;
  const cover = (b: Box): number =>
    hits(grid, {
      x: b.x - HERE_CLEARANCE,
      y: b.y - HERE_CLEARANCE,
      w: b.w + 2 * HERE_CLEARANCE,
      h: b.h + 2 * HERE_CLEARANCE,
    });
  const reach = r + g;
  const offRing = (d: number): boolean => d >= reach - EPS;

  const finish = (box: Box, where: HereWhere): HerePlacement => {
    const d = distanceToBox(box, tx, ty);
    if (d <= r + HERE_ADJACENT_GAPS * g + EPS || d <= EPS) return { box, leader: null, where };
    const [qx, qy] = nearestPoint(box, tx, ty);
    const ux = (qx - tx) / d;
    const uy = (qy - ty) / d;
    return { box, leader: [tx + ux * r, ty + uy * r, qx, qy], where };
  };

  const beside: [HereWhere, Box][] = [
    ["right", { x: tx + reach, y: ty - h / 2, w, h }],
    ["left", { x: tx - reach - w, y: ty - h / 2, w, h }],
    ["above", { x: tx - w / 2, y: ty - reach - h, w, h }],
    ["below", { x: tx - w / 2, y: ty + reach, w, h }],
  ];
  for (const [where, box] of beside) {
    if (fits(box) && cover(box) === 0) return finish(box, where);
  }

  // The best free box, and the best covering one, so far (an object, not
  // `let`s, so the closure's writes are visible to the type checker).
  const best: { free: Box | null; freeD: number; least: Box | null; key: number[] } = {
    free: null,
    freeD: Infinity,
    least: null,
    key: [Infinity, Infinity, Infinity],
  };
  const consider = (box: Box): void => {
    const d = distanceToBox(box, tx, ty);
    const off = offRing(d);
    const c = cover(box);
    if (c === 0 && off) {
      if (d < best.freeD) [best.free, best.freeD] = [box, d];
      return;
    }
    // Off the ring first, then the fewest covered cells, then the nearest.
    const key = [off ? 0 : 1, c, d];
    const i = key.findIndex((k, j) => k !== best.key[j]);
    if (i >= 0 && key[i]! < best.key[i]!) [best.least, best.key] = [box, key];
  };
  for (const [, box] of beside) if (fits(box)) consider(box);
  for (let y = HERE_EDGE; y + h <= vh - HERE_EDGE + EPS; y += cell) {
    for (let x = HERE_EDGE; x + w <= vw - HERE_EDGE + EPS; x += cell) consider({ x, y, w, h });
  }
  if (best.free) return finish(best.free, "nearest");
  return finish(best.least ?? { x: HERE_EDGE, y: HERE_EDGE, w, h }, "least");
}
