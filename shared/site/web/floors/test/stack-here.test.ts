// SPDX-License-Identifier: GPL-3.0-or-later
// placeHere (ADR-122 Amendment 1, A7) as data. The oracles are independent of
// the implementation's occupancy grid: exact box overlap (labels.ts), and a
// brute-force scan for free spots that bounds how near the chosen one must be.
import { describe, expect, it } from "vitest";
import { overlaps, type Box } from "../src/labels";
import {
  distanceToBox,
  HERE_ADJACENT_GAPS,
  HERE_CLEARANCE,
  HERE_EDGE,
  HERE_GAP,
  HERE_STEP,
  hereWording,
  placeHere,
  type HerePlacement,
} from "../src/stack/here";

/** mulberry32: a small seeded generator, so every failure replays. */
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

const between = (r: () => number, lo: number, hi: number): number => lo + r() * (hi - lo);

interface Case {
  target: { x: number; y: number; r: number };
  label: { w: number; h: number };
  obstacles: Box[];
  viewport: { w: number; h: number };
}

function randomCase(seed: number, maxObstacles = 40): Case {
  const r = rng(seed);
  const viewport = { w: Math.round(between(r, 320, 1200)), h: Math.round(between(r, 240, 900)) };
  const label = { w: Math.round(between(r, 60, 180)), h: Math.round(between(r, 20, 44)) };
  const target = {
    x: between(r, 0, viewport.w),
    y: between(r, 0, viewport.h),
    r: between(r, 4, 24),
  };
  const n = Math.floor(r() * (maxObstacles + 1));
  const obstacles: Box[] = [];
  for (let i = 0; i < n; i++) {
    obstacles.push({
      x: between(r, -20, viewport.w),
      y: between(r, -20, viewport.h),
      w: between(r, 8, 160),
      h: between(r, 8, 60),
    });
  }
  return { target, label, obstacles, viewport };
}

const run = (c: Case, gap = HERE_GAP): HerePlacement =>
  placeHere(c.target, c.label, c.obstacles, c.viewport, gap);

const insideViewport = (b: Box, v: { w: number; h: number }): boolean =>
  b.x >= HERE_EDGE - 1e-6 &&
  b.y >= HERE_EDGE - 1e-6 &&
  b.x + b.w <= v.w - HERE_EDGE + 1e-6 &&
  b.y + b.h <= v.h - HERE_EDGE + 1e-6;

const pad = (b: Box, p: number): Box => ({
  x: b.x - p,
  y: b.y - p,
  w: b.w + 2 * p,
  h: b.h + 2 * p,
});

/** The invariants every placement that is not "least" must hold. */
function checkFree(c: Case, p: HerePlacement, gap = HERE_GAP): void {
  const { box, leader } = p;
  expect(box.w).toBe(c.label.w);
  expect(box.h).toBe(c.label.h);
  expect(insideViewport(box, c.viewport)).toBe(true);
  for (const o of c.obstacles) expect(overlaps(pad(box, HERE_CLEARANCE), o)).toBe(false);
  const d = distanceToBox(box, c.target.x, c.target.y);
  // Never on the ring.
  expect(d).toBeGreaterThanOrEqual(c.target.r + gap - 1e-6);
  // A leader exactly when not adjacent.
  const adjacent = d <= c.target.r + HERE_ADJACENT_GAPS * gap + 1e-6;
  expect(leader === null).toBe(adjacent);
  if (leader) {
    const [x1, y1, x2, y2] = leader;
    // It starts on the ring's edge and ends on the box's boundary, at its nearest point.
    expect(Math.hypot(x1 - c.target.x, y1 - c.target.y)).toBeCloseTo(c.target.r, 6);
    expect(distanceToBox(box, x2, y2)).toBeCloseTo(0, 6);
    expect(Math.hypot(x2 - c.target.x, y2 - c.target.y)).toBeCloseTo(d, 6);
  }
  if (["right", "left", "above", "below"].includes(p.where)) {
    expect(leader).toBeNull();
    expect(d).toBeCloseTo(c.target.r + gap, 6);
  }
}

describe("hereWording", () => {
  it("is Spanish for any es locale and English otherwise", () => {
    expect(hereWording("es")).toBe("Estás aquí");
    expect(hereWording("es-ES")).toBe("Estás aquí");
    expect(hereWording(" ES-mx")).toBe("Estás aquí");
    expect(hereWording("en-GB")).toBe("You are here");
    expect(hereWording("fr")).toBe("You are here");
    expect(hereWording("")).toBe("You are here");
  });
});

describe("placeHere: beside", () => {
  const viewport = { w: 800, h: 600 };
  const target = { x: 400, y: 300, r: 12 };
  const label = { w: 120, h: 32 };

  it("goes right of the ring, with no leader, when nothing is there", () => {
    const p = placeHere(target, label, [], viewport);
    expect(p.where).toBe("right");
    expect(p.leader).toBeNull();
    expect(p.box).toEqual({ x: 400 + 12 + HERE_GAP, y: 300 - 16, w: 120, h: 32 });
  });

  it("tries left, then above, then below, as each earlier side is blocked", () => {
    // Each blocks one side's box only (right: x 418..538, left: 262..382,
    // both y 284..316; above: x 340..460, y 250..282; below: y 318..350).
    const right: Box = { x: 425, y: 290, w: 30, h: 20 };
    const left: Box = { x: 345, y: 290, w: 30, h: 20 };
    const above: Box = { x: 390, y: 255, w: 20, h: 10 };
    const below: Box = { x: 390, y: 330, w: 20, h: 10 };
    expect(placeHere(target, label, [right], viewport).where).toBe("left");
    expect(placeHere(target, label, [right, left], viewport).where).toBe("above");
    expect(placeHere(target, label, [right, left, above], viewport).where).toBe("below");
    const all = placeHere(target, label, [right, left, above, below], viewport);
    expect(all.where).toBe("nearest");
    checkFree({ target, label, obstacles: [right, left, above, below], viewport }, all);
  });

  it("goes left when right would leave the viewport", () => {
    const p = placeHere({ x: 780, y: 300, r: 8 }, label, [], viewport);
    expect(p.where).toBe("left");
  });

  it("draws a leader to a far free spot when everything near is taken", () => {
    // A wall around the target, 200 px across, leaves only far space free.
    const wall: Box[] = [{ x: 300, y: 200, w: 200, h: 200 }];
    const c: Case = { target, label, obstacles: wall, viewport };
    const p = run(c);
    expect(p.where).toBe("nearest");
    expect(p.leader).not.toBeNull();
    checkFree(c, p);
  });
});

describe("placeHere: properties over seeded random cases", () => {
  const SEEDS = 400;

  it("never overlaps an obstacle, stays inside, clears the ring, and has a leader exactly when not adjacent", () => {
    let free = 0;
    for (let s = 1; s <= SEEDS; s++) {
      const c = randomCase(s);
      const p = run(c);
      if (p.where !== "least") {
        free++;
        checkFree(c, p);
      }
    }
    // The cases are not so dense that the property is checked vacuously.
    expect(free).toBeGreaterThan(SEEDS * 0.8);
  });

  it("finds a free spot whenever one exists, and none much farther than the nearest", () => {
    // Fewer seeds and a coarse brute-force step: the bound holds for any step,
    // and this keeps the test well under a second.
    const BRUTE_SEEDS = 150;
    const BRUTE_STEP = 13;
    let checked = 0;
    const nearer: string[] = [];
    for (let s = 1; s <= BRUTE_SEEDS; s++) {
      const r = rng(s * 7919);
      const c = randomCase(s, 60);
      // Carve a free region somewhere, larger than the label by the search's
      // rounding (two cells and the clearance on every side).
      const slack = HERE_CLEARANCE + 2 * HERE_STEP;
      const fw = c.label.w + 2 * slack;
      const fh = c.label.h + 2 * slack;
      if (fw > c.viewport.w - 2 * HERE_EDGE || fh > c.viewport.h - 2 * HERE_EDGE) continue;
      const hole: Box = {
        x: HERE_EDGE + r() * (c.viewport.w - 2 * HERE_EDGE - fw),
        y: HERE_EDGE + r() * (c.viewport.h - 2 * HERE_EDGE - fh),
        w: fw,
        h: fh,
      };
      const obstacles = c.obstacles.filter((o) => !overlaps(o, hole));
      // Keep the hole off the ring, so the label may use it.
      const inner = pad(hole, -slack);
      if (distanceToBox(inner, c.target.x, c.target.y) < c.target.r + HERE_GAP + 2 * HERE_STEP)
        continue;
      const cc = { ...c, obstacles };
      checked++;
      const p = run(cc);
      expect(p.where, `seed ${s}`).not.toBe("least");
      checkFree(cc, p);
      // Brute force: any box free with the search's rounding to spare bounds
      // the chosen distance, up to one cell's diagonal.
      const d = distanceToBox(p.box, c.target.x, c.target.y);
      for (let y = HERE_EDGE; y + c.label.h <= c.viewport.h - HERE_EDGE; y += BRUTE_STEP) {
        for (let x = HERE_EDGE; x + c.label.w <= c.viewport.w - HERE_EDGE; x += BRUTE_STEP) {
          const b = { x, y, w: c.label.w, h: c.label.h };
          const db = distanceToBox(b, c.target.x, c.target.y);
          if (db + HERE_STEP * Math.SQRT2 + 1e-6 >= d) continue;
          if (db < c.target.r + HERE_GAP + HERE_STEP * Math.SQRT2) continue;
          const pb = pad(b, slack);
          if (obstacles.some((o) => overlaps(pb, o))) continue;
          nearer.push(`seed ${s}: ${x},${y} at ${db.toFixed(1)} < ${d.toFixed(1)}`);
        }
      }
    }
    expect(nearer).toEqual([]);
    expect(checked).toBeGreaterThan(BRUTE_SEEDS * 0.5);
  });

  it("is deterministic", () => {
    for (let s = 1; s <= 50; s++) expect(run(randomCase(s))).toEqual(run(randomCase(s)));
  });

  it("keeps the rule at another gap", () => {
    for (let s = 1; s <= 100; s++) {
      const c = randomCase(s);
      const p = run(c, 14);
      if (p.where !== "least") checkFree(c, p, 14);
    }
  });
});

describe("placeHere: nothing free", () => {
  it("returns the least-covering box, inside the viewport, without throwing", () => {
    const viewport = { w: 400, h: 300 };
    const p = placeHere(
      { x: 200, y: 150, r: 10 },
      { w: 100, h: 30 },
      [{ x: 0, y: 0, w: 400, h: 300 }],
      viewport,
    );
    expect(p.where).toBe("least");
    expect(insideViewport(p.box, viewport)).toBe(true);
    expect(p.box.w).toBe(100);
  });

  it("prefers the box covering fewer obstacles", () => {
    // The top is solid; the bottom is only dotted, so a box there covers less.
    const viewport = { w: 400, h: 300 };
    const obstacles: Box[] = [{ x: 0, y: 0, w: 400, h: 200 }];
    for (let i = 0; i < 20; i++)
      for (let j = 0; j < 5; j++) obstacles.push({ x: i * 20, y: 200 + j * 20, w: 2, h: 2 });
    const p = placeHere({ x: 200, y: 100, r: 10 }, { w: 100, h: 30 }, obstacles, viewport);
    expect(p.where).toBe("least");
    expect(p.box.y).toBeGreaterThanOrEqual(200);
  });

  it("survives degenerate input", () => {
    const cases: Parameters<typeof placeHere>[] = [
      [{ x: 0, y: 0, r: 0 }, { w: 10, h: 10 }, [], { w: 0, h: 0 }],
      [{ x: NaN, y: Infinity, r: -5 }, { w: NaN, h: -1 }, [], { w: 100, h: 100 }],
      [{ x: 50, y: 50, r: 5 }, { w: 500, h: 500 }, [], { w: 100, h: 100 }],
      [
        { x: 50, y: 50, r: 5 },
        { w: 20, h: 10 },
        [{ x: NaN, y: 0, w: 10, h: 10 }],
        { w: 100, h: 100 },
      ],
      [{ x: 50, y: 50, r: 5 }, { w: 20, h: 10 }, [], { w: -100, h: NaN }],
      [{ x: 50, y: 50, r: 5 }, { w: 20, h: 10 }, [], { w: 100, h: 100 }, NaN],
    ];
    for (const args of cases) {
      const p = placeHere(...args);
      for (const v of [p.box.x, p.box.y, p.box.w, p.box.h]) expect(Number.isFinite(v)).toBe(true);
      if (p.leader) for (const v of p.leader) expect(Number.isFinite(v)).toBe(true);
    }
  });

  it("bounds its work on a huge viewport", () => {
    const p = placeHere(
      { x: 10000, y: 10000, r: 10 },
      { w: 100, h: 30 },
      [{ x: 0, y: 0, w: 20000, h: 20000 }],
      { w: 20000, h: 20000 },
    );
    expect(p.where).toBe("least");
  });
});
