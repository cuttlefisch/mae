// SPDX-License-Identifier: GPL-3.0-or-later
// Where a floor's label stands (ADR-122 Amendment 2, B2; a host's report,
// (b)): beside its slab, on the row of the slab's leftmost corner, and clear
// of every slab. Placed left of only its own slab, an upper floor's label
// landed on the larger floor below, whose back reaches out under it (seen
// at Home: "Data link" over the physical floor; looking nearly straight
// down, over a node's target). Pure: screen points in, a position out.

/** A point on screen, in CSS px, y down. */
export interface Pt {
  x: number;
  y: number;
}

/** Where a floor's label goes, and on which side of the slabs it stands. */
export interface LayerPlace {
  x: number;
  y: number;
  /** "outside": clear of every slab; "inside": just inside its own slab's rim, as no room was left. */
  side: "outside" | "inside";
}

/** The convex hull of a few points (monotone chain), counter-clockwise in screen space. */
export function convexHull(points: readonly Pt[]): Pt[] {
  const ps = [...points].sort((a, b) => a.x - b.x || a.y - b.y);
  if (ps.length < 3) return ps;
  const cross = (o: Pt, a: Pt, b: Pt) => (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
  const half = (seq: Pt[]) => {
    const out: Pt[] = [];
    for (const p of seq) {
      while (out.length >= 2 && cross(out.at(-2)!, out.at(-1)!, p) <= 0) out.pop();
      out.push(p);
    }
    out.pop();
    return out;
  };
  return [...half(ps), ...half([...ps].reverse())];
}

/**
 * The leftmost x of a convex polygon within the band of rows [y0, y1], or
 * +Infinity when it does not reach the band. Each edge is clipped to the band;
 * the leftmost point of a convex shape in a band lies on its boundary.
 */
export function leftInBand(poly: readonly Pt[], y0: number, y1: number): number {
  let best = Number.POSITIVE_INFINITY;
  const n = poly.length;
  if (n === 1) return poly[0]!.y >= y0 && poly[0]!.y <= y1 ? poly[0]!.x : best;
  for (let i = 0; i < n; i++) {
    const a = poly[i]!;
    const b = poly[(i + 1) % n]!;
    const [lo, hi] = [Math.max(y0, Math.min(a.y, b.y)), Math.min(y1, Math.max(a.y, b.y))];
    if (lo > hi) continue;
    if (a.y === b.y) {
      best = Math.min(best, a.x, b.x);
      continue;
    }
    const at = (y: number) => a.x + ((y - a.y) * (b.x - a.x)) / (b.y - a.y);
    best = Math.min(best, at(lo), at(hi));
  }
  return best;
}

/**
 * A floor's label, `w` by `h` px: its row centred on `corner` (its slab's
 * leftmost projected corner), its right edge `gap` px left of the leftmost
 * point of any slab in that row, its own included. When that leaves it off
 * the left edge of the canvas, it stands just inside its own slab's rim, as
 * before: never pinned to the edge, never dropped for want of room.
 */
export function placeLayerLabel(
  corner: Pt,
  w: number,
  h: number,
  slabs: readonly (readonly Pt[])[],
  gap: number,
): LayerPlace {
  const y = corner.y - h / 2;
  let right = corner.x;
  for (const s of slabs) right = Math.min(right, leftInBand(s, y, y + h));
  const x = right - gap - w;
  return x >= 0 ? { x, y, side: "outside" } : { x: corner.x + gap, y, side: "inside" };
}

/** A floor label's box on screen, in CSS px (x, y = top-left). */
export interface LayerBox {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Floor labels moved apart where they overlap. Each is forced (the way to
 * focus a floor), so the label pass draws two at one spot on top of each
 * other: seen with one floor focused, where the framed floor's corner and
 * another's projected to the same row. In order of their rows (then their
 * input order), a label that overlaps one already set moves down to just
 * below it, `gap` px clear, keeping its x. Returns the boxes in input order.
 */
export function separateLayerLabels(boxes: readonly LayerBox[], gap: number): LayerBox[] {
  const order = boxes.map((_, i) => i).sort((i, j) => boxes[i]!.y - boxes[j]!.y || i - j);
  const set: LayerBox[] = [];
  const out = boxes.map((b) => ({ ...b }));
  for (const i of order) {
    const b = out[i]!;
    for (let moved = true; moved;) {
      moved = false;
      for (const s of set)
        if (b.x < s.x + s.w && s.x < b.x + b.w && b.y < s.y + s.h + gap && s.y < b.y + b.h + gap) {
          b.y = s.y + s.h + gap;
          moved = true;
        }
    }
    set.push(b);
  }
  return out;
}
