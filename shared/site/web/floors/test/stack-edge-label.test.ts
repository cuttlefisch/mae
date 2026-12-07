// SPDX-License-Identifier: GPL-3.0-or-later
// A region's label along its block's front edge (ADR-122 Amendment 5).
import { describe, expect, it } from "vitest";
import { frontEdge, turnedBox } from "../src/stack/edge-label";
import { rng } from "./inventory";

describe("frontEdge", () => {
  it("picks the more level of the two edges at the lowest corner, from its left end", () => {
    // a rectangle seen from the front-left: the near corner is (100, 200)
    const corners = [
      { x: 40, y: 150 },
      { x: 100, y: 200 },
      { x: 300, y: 140 },
      { x: 240, y: 90 },
    ];
    const e = frontEdge(corners)!;
    // edges at the near corner: to (40,150), steep (~40°), and to (300,140), level (~17°)
    expect([e.x, e.y]).toEqual([100, 200]);
    expect(e.angle).toBeCloseTo(Math.atan2(-60, 200), 9);
    expect(e.length).toBeCloseTo(Math.hypot(200, 60), 9);
  });

  it("runs left to right whichever way the corners are listed", () => {
    const cw = [
      { x: 0, y: 0 },
      { x: 100, y: 10 },
      { x: 90, y: 60 },
      { x: -10, y: 50 },
    ];
    const ccw = [...cw].reverse();
    for (const cs of [cw, ccw]) {
      const e = frontEdge(cs)!;
      expect(Math.abs(e.angle)).toBeLessThan(Math.PI / 2);
      // the bottom edge, from (-10,50) to (90,60)
      expect([e.x, e.y]).toEqual([-10, 50]);
    }
  });

  it("never reads upside down, and its anchor is a corner, for any rectangle on screen", () => {
    const r = rng(7);
    for (let i = 0; i < 300; i++) {
      const [cx, cy, a, w, d, squash] = [
        r() * 800,
        r() * 600,
        r() * 2 * Math.PI,
        5 + r() * 200,
        5 + r() * 200,
        0.2 + r() * 0.8,
      ];
      const pts = [
        [-w / 2, -d / 2],
        [w / 2, -d / 2],
        [w / 2, d / 2],
        [-w / 2, d / 2],
      ].map(([x, z]) => ({
        x: cx + x! * Math.cos(a) - z! * Math.sin(a),
        y: cy + (x! * Math.sin(a) + z! * Math.cos(a)) * squash,
      }));
      const e = frontEdge(pts)!;
      expect(Math.abs(e.angle)).toBeLessThanOrEqual(Math.PI / 2 + 1e-9);
      expect(pts.some((p) => p.x === e.x && p.y === e.y)).toBe(true);
      // the other end is on screen at the edge's length: a corner too
      const end = { x: e.x + e.length * Math.cos(e.angle), y: e.y + e.length * Math.sin(e.angle) };
      expect(pts.some((p) => Math.hypot(p.x - end.x, p.y - end.y) < 1e-6)).toBe(true);
    }
  });

  it("gives nothing for a corner off screen or a rectangle with no extent", () => {
    expect(frontEdge([{ x: 0, y: 0 }, null, { x: 1, y: 1 }, { x: 0, y: 1 }])).toBeUndefined();
    const dot = { x: 5, y: 5 };
    expect(frontEdge([dot, dot, dot, dot])).toBeUndefined();
  });
});

describe("turnedBox", () => {
  it("is the label's own box when it is level", () => {
    expect(turnedBox(10, 20, 80, 16, 0)).toEqual({ x: 10, y: 20, w: 80, h: 16 });
  });

  it("holds the turned label's four corners, and no more", () => {
    const a = Math.PI / 6;
    const b = turnedBox(100, 100, 80, 16, a);
    const corner = (u: number, v: number) => ({
      x: 100 + u * Math.cos(a) - v * Math.sin(a),
      y: 100 + u * Math.sin(a) + v * Math.cos(a),
    });
    const cs = [corner(0, 0), corner(80, 0), corner(80, 16), corner(0, 16)];
    for (const c of cs) {
      expect(c.x).toBeGreaterThanOrEqual(b.x - 1e-9);
      expect(c.x).toBeLessThanOrEqual(b.x + b.w + 1e-9);
      expect(c.y).toBeGreaterThanOrEqual(b.y - 1e-9);
      expect(c.y).toBeLessThanOrEqual(b.y + b.h + 1e-9);
    }
    // tight: each side touches a corner
    expect(Math.min(...cs.map((c) => c.x))).toBeCloseTo(b.x, 9);
    expect(Math.max(...cs.map((c) => c.y))).toBeCloseTo(b.y + b.h, 9);
  });
});
