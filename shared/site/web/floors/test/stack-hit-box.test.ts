// SPDX-License-Identifier: GPL-3.0-or-later
// A rack item's hit target is its block on screen (ADR-122 Amendment 3, B9).
import { describe, expect, it } from "vitest";
import { MIN_BLOCK_HIT, parallelogram, zoomToClick, type Vec } from "../src/stack/hit-box";

function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Apply a CSS `matrix(a, b, c, d, e, f)` to a point. */
function apply(transform: string, u: number, v: number): Vec {
  const m = /^matrix\((.*)\)$/.exec(transform)![1]!.split(",").map(Number);
  const [a, b, c, d, e, f] = m as [number, number, number, number, number, number];
  return { x: a * u + c * v + e, y: b * u + d * v + f };
}

const near = (p: Vec, q: Vec) => Math.abs(p.x - q.x) < 0.01 && Math.abs(p.y - q.y) < 0.01;

describe("parallelogram", () => {
  it("maps the 1 px element's corners onto ±a ±b and its centre onto the centre", () => {
    const r = rng(9);
    for (let i = 0; i < 500; i++) {
      const v = (): Vec => ({ x: (r() - 0.5) * 120, y: (r() - 0.5) * 120 });
      const [a, b] = [v(), v()];
      const p = parallelogram(a, b)!;
      const corners: [number, number, Vec][] = [
        [0, 0, { x: -a.x - b.x, y: -a.y - b.y }],
        [1, 0, { x: a.x - b.x, y: a.y - b.y }],
        [0, 1, { x: b.x - a.x, y: b.y - a.y }],
        [1, 1, { x: a.x + b.x, y: a.y + b.y }],
      ];
      for (const [u, w, want] of corners) expect(near(apply(p.transform, u, w), want)).toBe(true);
      expect(near(apply(p.transform, 0.5, 0.5), { x: 0, y: 0 })).toBe(true);
      // the bounds hold every corner, and are reached by one
      const xs = corners.map(([, , c]) => Math.abs(c.x));
      const ys = corners.map(([, , c]) => Math.abs(c.y));
      expect(Math.max(...xs)).toBeCloseTo(p.hx, 9);
      expect(Math.max(...ys)).toBeCloseTo(p.hy, 9);
    }
  });

  it("is a plain box for an axis-aligned block", () => {
    expect(parallelogram({ x: 0, y: 3 }, { x: 40, y: 0 })).toEqual({
      transform: "matrix(0, 6, 80, 0, -40, -3)",
      hx: 40,
      hy: 3,
      thickness: 6,
    });
  });

  it("measures its thickness across its narrower direction, slanted or not", () => {
    // a 2U block at the opening view, from the browser: about 1.6 px thick
    const thin = parallelogram({ x: -0.8985, y: 0.585 }, { x: 18.63, y: 4.73 })!;
    expect(thin.thickness).toBeGreaterThan(1.5);
    expect(thin.thickness).toBeLessThan(MIN_BLOCK_HIT);
    // rotating a parallelogram keeps its thickness
    const r = rng(3);
    for (let i = 0; i < 200; i++) {
      const a = { x: (r() - 0.5) * 20, y: (r() - 0.5) * 20 };
      const b = { x: (r() - 0.5) * 60, y: (r() - 0.5) * 60 };
      const t = r() * 2 * Math.PI;
      const rot = (v: Vec) => ({
        x: v.x * Math.cos(t) - v.y * Math.sin(t),
        y: v.x * Math.sin(t) + v.y * Math.cos(t),
      });
      expect(parallelogram(rot(a), rot(b))!.thickness).toBeCloseTo(
        parallelogram(a, b)!.thickness,
        6,
      );
    }
    expect(parallelogram({ x: 2, y: 1 }, { x: 4, y: 2 })!.thickness).toBe(0);
  });

  it("zooms a thin target to clickable, with room to spare, and never out", () => {
    const r = rng(11);
    for (let i = 0; i < 200; i++) {
      const thin = 0.1 + r() * 8;
      const zoom = 0.5 + r() * 4;
      const z = zoomToClick(thin, zoom);
      expect(z).toBeGreaterThanOrEqual(zoom);
      // screen size is linear in zoom: at z the target is at least the minimum
      expect((thin * z) / zoom).toBeGreaterThanOrEqual(MIN_BLOCK_HIT - 1e-9);
      if (thin >= MIN_BLOCK_HIT * 1.1) expect(z).toBe(zoom);
    }
    expect(zoomToClick(0, 1)).toBe(Number.POSITIVE_INFINITY);
    expect(zoomToClick(Number.NaN, 1)).toBe(Number.POSITIVE_INFINITY);
  });

  it("refuses a vector that is not a number", () => {
    expect(parallelogram({ x: Number.NaN, y: 3 }, { x: 4, y: 0 })).toBeNull();
    expect(parallelogram({ x: 1, y: 3 }, { x: Number.POSITIVE_INFINITY, y: 0 })).toBeNull();
  });
});
