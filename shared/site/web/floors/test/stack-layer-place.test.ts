// SPDX-License-Identifier: GPL-3.0-or-later
// Where a floor's label stands (B2, (b)): clear of every slab on its row.
import { describe, expect, it } from "vitest";
import {
  convexHull,
  leftInBand,
  placeLayerLabel,
  separateLayerLabels,
  type LayerBox,
  type Pt,
} from "../src/stack/layer-place";
import { rng } from "./inventory";

/** Whether p is strictly inside a counter-clockwise convex polygon (screen y down). */
function inside(poly: readonly Pt[], p: Pt): boolean {
  if (poly.length < 3) return false;
  const signs = poly.map((a, i) => {
    const b = poly[(i + 1) % poly.length]!;
    return (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
  });
  return signs.every((s) => s > 1e-9) || signs.every((s) => s < -1e-9);
}

/** A random box's eight corners, projected by a random orthographic view: a slab's outline. */
function slab(r: () => number): Pt[] {
  const [cx, cy] = [r() * 1200, r() * 800];
  const [w, d, h] = [20 + r() * 400, 20 + r() * 300, 5 + r() * 40];
  const t = r() * Math.PI;
  const tilt = 0.2 + r() * 0.7;
  const pts: Pt[] = [];
  for (const sx of [-1, 1])
    for (const sz of [-1, 1])
      for (const sy of [0, 1]) {
        const [x, z] = [(sx * w) / 2, (sz * d) / 2];
        const u = x * Math.cos(t) - z * Math.sin(t);
        const v = (x * Math.sin(t) + z * Math.cos(t)) * tilt - sy * h;
        pts.push({ x: cx + u, y: cy + v });
      }
  return convexHull(pts);
}

describe("convexHull", () => {
  it("holds every point and keeps only input points as corners", () => {
    const r = rng(17);
    for (let k = 0; k < 300; k++) {
      const pts = Array.from({ length: 3 + Math.floor(r() * 12) }, () => ({
        x: Math.round(r() * 50),
        y: Math.round(r() * 50),
      }));
      const hull = convexHull(pts);
      for (const v of hull) expect(pts).toContainEqual(v);
      // no point strictly outside: every point is inside or on an edge
      for (const p of pts) {
        const out = hull.some((a, i) => {
          const b = hull[(i + 1) % hull.length]!;
          return (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x) < -1e-9;
        });
        if (hull.length >= 3) expect(out).toBe(false);
      }
    }
  });
});

describe("leftInBand", () => {
  it("is the leftmost point of the polygon in the band, as dense sampling finds it", () => {
    const r = rng(23);
    for (let k = 0; k < 300; k++) {
      const poly = slab(r);
      const ys = poly.map((p) => p.y);
      const y0 = Math.min(...ys) - 50 + r() * (Math.max(...ys) - Math.min(...ys) + 100);
      const y1 = y0 + 4 + r() * 30;
      // the brute force: each sampled row's leftmost crossing, and corners in the band
      let want = Number.POSITIVE_INFINITY;
      for (let i = 0; i <= 400; i++) {
        const y = y0 + ((y1 - y0) * i) / 400;
        poly.forEach((a, j) => {
          const b = poly[(j + 1) % poly.length]!;
          if (Math.min(a.y, b.y) <= y && y <= Math.max(a.y, b.y) && a.y !== b.y)
            want = Math.min(want, a.x + ((y - a.y) * (b.x - a.x)) / (b.y - a.y));
        });
      }
      for (const p of poly) if (p.y >= y0 && p.y <= y1) want = Math.min(want, p.x);
      const got = leftInBand(poly, y0, y1);
      if (want === Number.POSITIVE_INFINITY) expect(got).toBe(want);
      else expect(got).toBeCloseTo(want, 0);
      expect(got).toBeLessThanOrEqual(want + 1e-6);
    }
  });
});

describe("placeLayerLabel", () => {
  it("stands clear of every slab, as near its own as that allows", () => {
    const r = rng(29);
    let outside = 0;
    for (let k = 0; k < 300; k++) {
      const slabs = Array.from({ length: 1 + Math.floor(r() * 5) }, () => slab(r));
      const own = slabs[Math.floor(r() * slabs.length)]!;
      const corner = own.reduce((a, c) => (c.x < a.x ? c : a));
      const [w, h, gap] = [40 + r() * 160, 22, 1 + r() * 20];
      const p = placeLayerLabel(corner, w, h, slabs, gap);
      expect(p.y).toBeCloseTo(corner.y - h / 2, 9);
      if (p.side === "inside") {
        expect(p.x).toBe(corner.x + gap);
        continue;
      }
      outside++;
      expect(p.x).toBeGreaterThanOrEqual(0);
      // no slab reaches into the label
      for (let i = 0; i <= 20; i++)
        for (let j = 0; j <= 4; j++) {
          const q = { x: p.x + (w * i) / 20, y: p.y + (h * j) / 4 };
          for (const s of slabs) expect(inside(s, q), `${k}: ${JSON.stringify(q)}`).toBe(false);
        }
      // and it is as near as that allows: a gap from the nearest slab on its row
      const near = Math.min(corner.x, ...slabs.map((s) => leftInBand(s, p.y, p.y + h)));
      expect(p.x + w + gap).toBeCloseTo(near, 9);
    }
    expect(outside).toBeGreaterThan(100);
  });

  it("moves an upper floor's label off the wider floor whose back reaches under it", () => {
    // the floor below, wide, its back edge rising to the right from (100, 500)
    const lower = convexHull([
      { x: 100, y: 500 },
      { x: 500, y: 300 },
      { x: 900, y: 500 },
      { x: 500, y: 700 },
    ]);
    // the floor above, smaller, its leftmost corner at (300, 420): over the lower floor
    const upper = convexHull([
      { x: 300, y: 420 },
      { x: 500, y: 320 },
      { x: 700, y: 420 },
      { x: 500, y: 520 },
    ]);
    const corner = { x: 300, y: 420 };
    const alone = placeLayerLabel(corner, 80, 22, [upper], 10);
    expect(inside(lower, { x: alone.x + 79, y: 420 })).toBe(true);
    const placed = placeLayerLabel(corner, 80, 22, [lower, upper], 10);
    expect(placed.side).toBe("outside");
    // the lower floor's edge on the rows 409..431 is leftmost at row 431: x = 100 + 69·2
    expect(placed.x + 80 + 10).toBeCloseTo(100 + (500 - 431) * 2, 9);
    expect(inside(lower, { x: placed.x + 79, y: 420 })).toBe(false);
  });

  it("stands just inside its own slab's rim when the canvas has no room to its left", () => {
    const own = convexHull([
      { x: 30, y: 100 },
      { x: 200, y: 20 },
      { x: 370, y: 100 },
      { x: 200, y: 180 },
    ]);
    expect(placeLayerLabel({ x: 30, y: 100 }, 80, 22, [own], 10)).toEqual({
      x: 40,
      y: 89,
      side: "inside",
    });
  });
});

describe("separateLayerLabels", () => {
  const box = (id: string, x: number, y: number, w = 80, h = 16) => ({ id, x, y, w, h });
  const overlap = (a: LayerBox, b: LayerBox, gap: number) =>
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h + gap && b.y < a.y + a.h + gap;

  it("moves a label on top of another to just below it, keeping its x", () => {
    const out = separateLayerLabels([box("physical", 20, 560), box("datalink", 16, 562)], 4);
    expect(out.map((b) => b.id)).toEqual(["physical", "datalink"]);
    expect(out[0]).toEqual(box("physical", 20, 560));
    expect(out[1]).toEqual(box("datalink", 16, 560 + 16 + 4));
  });

  it("leaves labels that do not overlap where they are", () => {
    const given = [box("a", 0, 0), box("b", 200, 0), box("c", 0, 100)];
    expect(separateLayerLabels(given, 4)).toEqual(given);
  });

  it("leaves no two labels overlapping, whatever was given, and moves only down", () => {
    for (let seed = 1; seed <= 60; seed++) {
      const r = rng(seed);
      const given = Array.from({ length: 2 + Math.floor(r() * 8) }, (_, i) =>
        box(`f${i}`, r() * 120, r() * 80, 40 + r() * 60, 16),
      );
      const out = separateLayerLabels(given, 4);
      out.forEach((b, i) => {
        expect(b.x).toBe(given[i]!.x);
        expect(b.y).toBeGreaterThanOrEqual(given[i]!.y);
      });
      for (let i = 0; i < out.length; i++)
        for (let j = i + 1; j < out.length; j++)
          expect(overlap(out[i]!, out[j]!, 4 - 1e-9), `${seed}: ${i} ${j}`).toBe(false);
    }
  });
});
