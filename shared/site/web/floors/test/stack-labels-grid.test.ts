// SPDX-License-Identifier: GPL-3.0-or-later
// The one grid pass that places labels (ADR-122 Amendment 1, A3).
import { describe, expect, it } from "vitest";
import {
  LABEL_CELL,
  overlaps,
  placeLabels,
  placeLabelsBrute,
  type LabelCandidate,
  type PlacedLabel,
} from "../src/stack/labels-grid";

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

const W = 1280;
const H = 720;

/** Seeded candidates: varied sizes (some wider than several cells), some off-screen, some forced, tied priorities. */
function candidates(seed: number, n: number): LabelCandidate[] {
  const r = rng(seed);
  const out: LabelCandidate[] = [];
  for (let i = 0; i < n; i++) {
    const w = r() < 0.1 ? 150 + r() * 250 : 12 + r() * 110;
    const h = r() < 0.1 ? 40 + r() * 60 : 10 + r() * 14;
    const c: LabelCandidate = {
      id: `l${i}`,
      // a margin outside the viewport, so some boxes straddle or miss it
      x: -60 + r() * (W + 120) - w / 2,
      y: -40 + r() * (H + 80) - h / 2,
      w,
      h,
      // few distinct values, so ties are common
      priority: Math.floor(r() * 5),
    };
    if (r() < 0.03) c.force = true;
    // cell-aligned edges are where a grid goes wrong
    if (r() < 0.1) c.x = Math.round(c.x / LABEL_CELL) * LABEL_CELL;
    out.push(c);
  }
  return out;
}

const inView = (b: PlacedLabel) => b.x >= 0 && b.y >= 0 && b.x + b.w <= W && b.y + b.h <= H;

describe("placeLabels", () => {
  it("never overlaps two placed boxes unless both are forced, and never leaves the viewport", () => {
    for (let seed = 1; seed <= 40; seed++) {
      const cands = candidates(seed, 60 + seed * 15);
      const forced = new Set(cands.filter((c) => c.force).map((c) => c.id));
      const placed = placeLabels(cands, W, H);
      expect(placed.length).toBeGreaterThan(0);
      const bad: string[] = [];
      for (let i = 0; i < placed.length; i++) {
        const a = placed[i] as PlacedLabel;
        if (!inView(a)) bad.push(`${a.id} off-screen`);
        for (let j = i + 1; j < placed.length; j++) {
          const b = placed[j] as PlacedLabel;
          if (forced.has(a.id) && forced.has(b.id)) continue;
          if (overlaps(a, b)) bad.push(`${a.id} × ${b.id}`);
        }
      }
      expect(bad, `seed ${seed}`).toEqual([]);
    }
  });

  it("equals the brute-force O(n²) reference on the same inputs", () => {
    for (let seed = 100; seed < 140; seed++) {
      const cands = candidates(seed, 300);
      expect(placeLabels(cands, W, H)).toEqual(placeLabelsBrute(cands, W, H));
    }
    // and in a viewport that is not a whole number of cells
    const cands = candidates(7, 200);
    expect(placeLabels(cands, 1001, 333)).toEqual(placeLabelsBrute(cands, 1001, 333));
  });

  it("is greedy-maximal: every in-view candidate left out collides with a placed box", () => {
    for (let seed = 200; seed < 220; seed++) {
      const cands = candidates(seed, 250);
      const placed = placeLabels(cands, W, H);
      const ids = new Set(placed.map((p) => p.id));
      for (const c of cands) {
        if (ids.has(c.id) || !inView(c)) continue;
        expect(placed.some((p) => overlaps(c, p))).toBe(true);
      }
    }
  });

  it("lets the higher priority win, whatever the input order; ties go to input order", () => {
    const lo: LabelCandidate = { id: "lo", x: 100, y: 100, w: 80, h: 16, priority: 1 };
    const hi: LabelCandidate = { id: "hi", x: 140, y: 108, w: 80, h: 16, priority: 2 };
    expect(placeLabels([lo, hi], W, H).map((p) => p.id)).toEqual(["hi"]);
    expect(placeLabels([hi, lo], W, H).map((p) => p.id)).toEqual(["hi"]);
    const a = { ...lo, id: "a" };
    const b = { ...lo, id: "b", x: 120 };
    expect(placeLabels([a, b], W, H).map((p) => p.id)).toEqual(["a"]);
    expect(placeLabels([b, a], W, H).map((p) => p.id)).toEqual(["b"]);
    // touching edges do not collide
    const c = { ...lo, id: "c", x: 180 };
    expect(placeLabels([lo, c], W, H).map((p) => p.id)).toEqual(["lo", "c"]);
  });

  it("always places a forced label, over a higher priority and over another forced one", () => {
    const big: LabelCandidate = { id: "big", x: 0, y: 0, w: 600, h: 300, priority: 99 };
    const f1: LabelCandidate = { id: "f1", x: 50, y: 50, w: 100, h: 20, priority: 0, force: true };
    const f2: LabelCandidate = { id: "f2", x: 60, y: 55, w: 100, h: 20, priority: -5, force: true };
    const ids = placeLabels([big, f1, f2], W, H).map((p) => p.id);
    expect(ids).toEqual(["f1", "f2"]);
    // with a thousand competitors, still placed
    const crowd = candidates(3, 1000).map((c) => ({ ...c, priority: 1000 }));
    expect(placeLabels([...crowd, f1], W, H).some((p) => p.id === "f1")).toBe(true);
  });

  it("never places a box that is off-screen, partly off-screen or not a number, forced or not", () => {
    const bad: LabelCandidate[] = [
      { id: "left", x: -1, y: 10, w: 40, h: 10, priority: 9, force: true },
      { id: "right", x: W - 39, y: 10, w: 40, h: 10, priority: 9 },
      { id: "below", x: 10, y: H - 5, w: 40, h: 10, priority: 9, force: true },
      { id: "far", x: 5000, y: 5000, w: 40, h: 10, priority: 9 },
      { id: "nan", x: Number.NaN, y: 10, w: 40, h: 10, priority: 9, force: true },
      { id: "neg", x: 30, y: 30, w: -4, h: 10, priority: 9 },
    ];
    const ok: LabelCandidate = { id: "ok", x: W - 40, y: H - 10, w: 40, h: 10, priority: 0 };
    expect(placeLabels([...bad, ok], W, H).map((p) => p.id)).toEqual(["ok"]);
    expect(placeLabels(bad, 0, 0)).toEqual([]);
  });
});
