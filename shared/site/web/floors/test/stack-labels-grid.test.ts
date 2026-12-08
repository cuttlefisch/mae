// SPDX-License-Identifier: GPL-3.0-or-later
// The one grid pass that places labels (ADR-122 Amendment 1, A3).
import { describe, expect, it } from "vitest";
import {
  LABEL_CELL,
  centreOf,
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

  it("keeps a clickable label off every hit target, and only a clickable one", () => {
    const target: PlacedLabel = { id: "t", x: 100, y: 100, w: 22, h: 22 };
    const over = { id: "over", x: 90, y: 110, w: 80, h: 16, priority: 5 };
    expect(placeLabels([{ ...over, clickable: true }], W, H, [target])).toEqual([]);
    // a label that takes no clicks may lie over a target
    expect(placeLabels([over], W, H, [target]).map((p) => p.id)).toEqual(["over"]);
    // forced (the selection) is placed over a target too
    const forced = { ...over, clickable: true, force: true };
    expect(placeLabels([forced], W, H, [target]).map((p) => p.id)).toEqual(["over"]);
    // touching is not covering
    const beside = { ...over, clickable: true, x: 122 };
    expect(placeLabels([beside], W, H, [target]).map((p) => p.id)).toEqual(["over"]);
    // a target partly off-screen still counts; one that is not a number is ignored
    const edge: PlacedLabel = { id: "e", x: -10, y: -10, w: 30, h: 30 };
    const corner = { id: "c", x: 0, y: 0, w: 40, h: 16, priority: 1, clickable: true };
    expect(placeLabels([corner], W, H, [edge])).toEqual([]);
    const nan: PlacedLabel = { id: "n", x: Number.NaN, y: 0, w: 30, h: 30 };
    expect(placeLabels([corner], W, H, [nan]).map((p) => p.id)).toEqual(["c"]);
  });

  it("keeps a label drawn under the targets off them only at its centre", () => {
    const target: PlacedLabel = { id: "t", x: 100, y: 100, w: 22, h: 22 };
    // its centre (130, 118) is clear of the target, though its box covers part of it
    const edge = { id: "edge", x: 90, y: 110, w: 80, h: 16, priority: 5 };
    expect(placeLabels([{ ...edge, clickable: true }], W, H, [target])).toEqual([]);
    expect(
      placeLabels([{ ...edge, clickable: "centre" }], W, H, [target]).map((p) => p.id),
    ).toEqual(["edge"]);
    // its centre (111, 111) inside the target: not placed
    const middle = {
      id: "mid",
      x: 71,
      y: 103,
      w: 80,
      h: 16,
      priority: 5,
      clickable: "centre" as const,
    };
    expect(placeLabels([middle], W, H, [target])).toEqual([]);
    // a centre on the target's edge is not inside it
    const touch = { ...middle, id: "touch", x: 82.5, y: 114.5 };
    expect(centreOf(touch).y).toBe(122);
    expect(placeLabels([touch], W, H, [target]).map((p) => p.id)).toEqual(["touch"]);
  });

  it("takes the first free alternative when its own box is taken, and says which", () => {
    const first = { id: "a", x: 100, y: 100, w: 80, h: 16, priority: 9 };
    const alts = [
      { x: 110, y: 104, w: 80, h: 16 }, // overlaps "a" too
      { x: 100, y: 130, w: 80, h: 16 }, // free
      { x: 100, y: 160, w: 80, h: 16 }, // free, but later
    ];
    const b = { id: "b", x: 120, y: 102, w: 80, h: 16, priority: 1, alts };
    const placed = placeLabels([first, b], W, H);
    expect(placed[1]).toEqual({ id: "b", x: 100, y: 130, w: 80, h: 16, at: 2 });
    // its own box free: taken, with no `at`
    expect(placeLabels([b], W, H)).toEqual([{ id: "b", x: 120, y: 102, w: 80, h: 16 }]);
    // an alternative off-screen is skipped like an own box off-screen
    const off = { ...b, x: -5, alts: [{ x: W - 10, y: 0, w: 80, h: 16 }, alts[2]!] };
    expect(placeLabels([off], W, H)[0]?.at).toBe(2);
    // a forced label takes its own box (placed first, so "a" then has no room), never an alternative
    const forced = { ...b, force: true };
    expect(placeLabels([first, forced], W, H)).toEqual([
      {
        id: "b",
        x: 120,
        y: 102,
        w: 80,
        h: 16,
      },
    ]);
    // nothing free: not placed
    const boxed = { ...b, alts: [alts[0]!] };
    expect(placeLabels([first, boxed], W, H).map((p) => p.id)).toEqual(["a"]);
  });

  it("with alternatives, still equals the brute-force reference", () => {
    for (let seed = 400; seed < 430; seed++) {
      const r = rng(seed);
      const cands = candidates(seed, 250).map((c) =>
        r() < 0.6
          ? {
              ...c,
              ...(r() < 0.5 ? { clickable: "centre" as const } : {}),
              alts: Array.from({ length: 1 + Math.floor(r() * 3) }, () => ({
                x: c.x + (r() - 0.5) * 60,
                y: c.y + (r() - 0.5) * 60,
                w: c.w,
                h: c.h,
              })),
            }
          : c,
      );
      const targets: PlacedLabel[] = Array.from({ length: 80 }, (_, i) => ({
        id: `t${i}`,
        x: r() * W,
        y: r() * H,
        w: 22,
        h: 22,
      }));
      const placed = placeLabels(cands, W, H, targets);
      expect(placed).toEqual(placeLabelsBrute(cands, W, H, targets));
      expect(placed.some((p) => p.at !== undefined)).toBe(true);
      for (let i = 0; i < placed.length; i++)
        for (let j = i + 1; j < placed.length; j++) {
          const [a, b] = [placed[i]!, placed[j]!];
          const forced = (id: string) => cands.find((c) => c.id === id)?.force === true;
          if (!forced(a.id) && !forced(b.id)) expect(overlaps(a, b)).toBe(false);
        }
    }
  });

  it("with targets and clickable labels, still equals the brute-force reference", () => {
    for (let seed = 300; seed < 330; seed++) {
      const r = rng(seed);
      const cands = candidates(seed, 250).map((c) => {
        const k = r();
        return k < 0.33
          ? { ...c, clickable: true }
          : k < 0.66
            ? { ...c, clickable: "centre" as const }
            : c;
      });
      const targets: PlacedLabel[] = Array.from({ length: 150 }, (_, i) => ({
        id: `t${i}`,
        x: -40 + r() * (W + 80),
        y: -40 + r() * (H + 80),
        w: r() * 30,
        h: r() * 30,
      }));
      const placed = placeLabels(cands, W, H, targets);
      expect(placed).toEqual(placeLabelsBrute(cands, W, H, targets));
      const whole = new Set(cands.filter((c) => c.clickable === true && !c.force).map((c) => c.id));
      const centre = new Set(
        cands.filter((c) => c.clickable === "centre" && !c.force).map((c) => c.id),
      );
      for (const p of placed) {
        if (whole.has(p.id)) expect(targets.some((t) => overlaps(p, t))).toBe(false);
        if (centre.has(p.id)) expect(targets.some((t) => overlaps(centreOf(p), t))).toBe(false);
      }
    }
  });

  it("never loses a kept label with a place on screen: over targets, else over labels", () => {
    // its own box on a target, its alternative clear of targets but under a
    // label placed first: it takes the alternative, clear of labels
    const first: LabelCandidate = { id: "a", x: 100, y: 0, w: 50, h: 20, priority: 9 };
    const kept: LabelCandidate = {
      id: "k",
      x: 0,
      y: 0,
      w: 50,
      h: 20,
      priority: 1,
      clickable: true,
      keep: true,
      alts: [{ x: 110, y: 0, w: 50, h: 20 }],
    };
    const target: PlacedLabel = { id: "t", x: 10, y: 5, w: 10, h: 10 };
    expect(placeLabels([first, kept], W, H, [target]).map((p) => [p.id, p.at])).toEqual([
      ["a", undefined],
      ["k", undefined],
    ]);
    // without keep it is lost
    const lost = { ...kept, keep: false };
    expect(placeLabels([first, lost], W, H, [target]).map((p) => p.id)).toEqual(["a"]);
    // its alternative off-screen and its own box on a label too: still placed, on its own box
    const crowded = { ...kept, alts: [{ x: -30, y: 0, w: 50, h: 20 }] };
    const over: LabelCandidate = { ...first, x: 20 };
    expect(placeLabels([over, crowded], W, H, [target]).map((p) => p.id)).toEqual(["a", "k"]);

    for (let seed = 500; seed < 530; seed++) {
      const r = rng(seed);
      const cands = candidates(seed, 250).map((c) => ({
        ...c,
        clickable: true as const,
        ...(r() < 0.15 ? { keep: true } : {}),
        alts: [{ x: c.x + (r() - 0.5) * 80, y: c.y + (r() - 0.5) * 80, w: c.w, h: c.h }],
      }));
      const targets: PlacedLabel[] = Array.from({ length: 300 }, (_, i) => ({
        id: `t${i}`,
        x: r() * W,
        y: r() * H,
        w: 30,
        h: 30,
      }));
      const placed = placeLabels(cands, W, H, targets);
      expect(placed).toEqual(placeLabelsBrute(cands, W, H, targets));
      const ids = new Set(placed.map((p) => p.id));
      for (const c of cands.filter((c) => c.keep)) {
        // a forced label stands on its own box only
        const spots = c.force ? [c] : [c, ...(c.alts ?? [])];
        const on = spots.some((b) => inView({ id: c.id, x: b.x, y: b.y, w: b.w, h: b.h }));
        expect(ids.has(c.id)).toBe(on);
      }
      // a kept label overlaps an earlier label only when it had no place clear of labels
      for (const [i, p] of placed.entries()) {
        const c = cands.find((c) => c.id === p.id)!;
        if (!c.keep || c.force || !placed.slice(0, i).some((q) => overlaps(p, q))) continue;
        const spots = [c, ...(c.alts ?? [])]
          .map((b) => ({ id: c.id, x: b.x, y: b.y, w: b.w, h: b.h }))
          .filter(inView);
        for (const s of spots) expect(placed.slice(0, i).some((q) => overlaps(s, q))).toBe(true);
      }
    }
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
