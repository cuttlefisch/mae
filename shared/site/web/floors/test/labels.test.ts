// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import fc from "fast-check";
import {
  labelOrder,
  labelText,
  MAX_LABEL_CHARS,
  overlaps,
  placeLabels,
  positions,
  type Box,
  type Candidate,
} from "../src/labels";
import { layoutFloors } from "../src/layout";
import { parseModel } from "../src/model";
import { fit, project, projectedBounds } from "../src/camera";
import { example } from "./fixture";
import { DENSE_FLOOR, stressDoc } from "./stress";

describe("labelText", () => {
  it("cuts a long name at MAX_LABEL_CHARS characters, counting characters, not bytes", () => {
    const exact = "ñ".repeat(MAX_LABEL_CHARS);
    expect(labelText(exact)).toBe(exact);
    const cut = labelText("ñ".repeat(MAX_LABEL_CHARS + 1));
    expect([...cut].length).toBe(MAX_LABEL_CHARS);
    expect(cut.endsWith("…")).toBe(true);
    expect(labelText("Spare switches", 2)).toBe("Spare switches ×2");
  });
});

describe("labelOrder", () => {
  it("labels nothing with nothing focused and nothing selected", () => {
    expect(labelOrder(example(), null, null)).toEqual([]);
  });

  it("labels only the focused floor, never a context floor", () => {
    const m = example();
    const order = labelOrder(m, null, "f:platform");
    const onFloor = m.nodes.filter((n) => n.floor === "f:platform").map((n) => n.id);
    expect(order).toEqual([...onFloor].sort());
  });

  it("puts the selection first, then its chain, then the focused floor", () => {
    const m = example();
    const order = labelOrder(m, "m:svc-db", "f:site");
    expect(order[0]).toBe("m:svc-db");
    for (const id of ["m:vm-db", "m:hv-2", "i:srv-2", "i:rack-1", "i:room-a"]) {
      expect(order, id).toContain(id);
    }
    // A context-floor node with no tie to the selection is not labelled.
    expect(order).not.toContain("m:hv-1");
    // Each id once, even when tied and on the focused floor.
    expect(new Set(order).size).toBe(order.length);
  });
});

const box = fc.record({
  x: fc.integer({ min: -50, max: 650 }),
  y: fc.integer({ min: -50, max: 450 }),
  w: fc.integer({ min: 4, max: 160 }),
  h: fc.integer({ min: 4, max: 30 }),
});
const candidate = fc.record({
  cx: fc.integer({ min: 0, max: 600 }),
  cy: fc.integer({ min: 0, max: 400 }),
  r: fc.integer({ min: 2, max: 14 }),
  w: fc.integer({ min: 10, max: 140 }),
  h: fc.constant(16),
});

describe("placeLabels", () => {
  it("never overlaps two labels or a label and an obstacle, stays in bounds, and leaves out only what is blocked", () => {
    fc.assert(
      fc.property(
        fc.array(candidate, { maxLength: 60 }),
        fc.array(box, { maxLength: 20 }),
        (raw, obstacles) => {
          const cands: Candidate[] = raw.map((c, i) => ({ ...c, id: `n${i}` }));
          const bounds: Box = { x: 0, y: 0, w: 600, h: 400 };
          const placed = placeLabels(cands, obstacles, bounds);
          expect(placeLabels(cands, obstacles, bounds)).toEqual(placed); // deterministic
          for (const [i, a] of placed.entries()) {
            expect(a.box.x).toBeGreaterThanOrEqual(0);
            expect(a.box.y).toBeGreaterThanOrEqual(0);
            expect(a.box.x + a.box.w).toBeLessThanOrEqual(600);
            expect(a.box.y + a.box.h).toBeLessThanOrEqual(400);
            for (const o of obstacles) expect(overlaps(a.box, o)).toBe(false);
            for (const b of placed.slice(i + 1)) expect(overlaps(a.box, b.box)).toBe(false);
          }
          // Maximal: a label left out had every position blocked.
          const ids = new Set(placed.map((p) => p.id));
          for (const c of cands.filter((c) => !ids.has(c.id))) {
            for (const p of positions(c)) {
              const out = p.x < 0 || p.y < 0 || p.x + p.w > 600 || p.y + p.h > 400;
              const blocked =
                placed.some((q) => overlaps(p, q.box)) || obstacles.some((o) => overlaps(p, o));
              expect(out || blocked).toBe(true);
            }
          }
        },
      ),
      { seed: 122, numRuns: 300 },
    );
  });

  it("gives the first of two labels on one node its first position, the second another", () => {
    const c = { cx: 100, cy: 100, r: 10, w: 60, h: 16 };
    const placed = placeLabels(
      [
        { ...c, id: "a" },
        { ...c, id: "b" },
      ],
      [],
      { x: 0, y: 0, w: 400, h: 400 },
    );
    expect(placed.map((p) => p.id)).toEqual(["a", "b"]);
    expect(placed[0]!.box).toEqual(positions({ ...c, id: "a" })[0]);
    expect(placed[1]!.box).toEqual(positions({ ...c, id: "b" })[1]);
  });
});

describe("the stress fixture (140 nodes, 61 on one floor)", () => {
  const m = parseModel(stressDoc());

  it("is the real map's shape, laid out with one circle per cell on every floor", () => {
    expect(m.nodes.length).toBe(140);
    expect(m.nodes.filter((n) => n.floor === DENSE_FLOOR).length).toBe(61);
    const layout = layoutFloors(m);
    for (const f of m.floors) {
      const cells = m.nodes
        .filter((n) => n.floor === f.id)
        .map((n) => layout.cells.get(n.id)!)
        .map((c) => `${c.x},${c.y}`);
      expect(new Set(cells).size, f.id).toBe(cells.length);
    }
  });

  it("places the focused dense floor's labels without overlap at both stage sizes", () => {
    const layout = layoutFloors(m);
    const CELL = 96;
    const w = layout.width * CELL;
    const h = layout.height * CELL;
    const cam = { yaw: -45, tilt: 18 };
    const zs = m.floors.map((_, i) => (i - (m.floors.length - 1) / 2) * 96);
    const z = zs[m.floors.findIndex((f) => f.id === DENSE_FLOOR)]!;
    for (const [sw, sh] of [
      [548, 448],
      [1100, 640],
    ] as const) {
      const f = fit(projectedBounds(cam, w, h, zs), sw, sh);
      const at = (id: string) => {
        const c = layout.cells.get(id)!;
        const p = project(cam, c.x * CELL + CELL / 2 - w / 2, c.y * CELL + CELL / 2 - h / 2, z);
        return { x: sw / 2 + f.dx + p.x * f.scale, y: sh / 2 + f.dy + p.y * f.scale };
      };
      const order = labelOrder(m, null, DENSE_FLOOR);
      const r = 14 * f.scale;
      const cands = order.map((id) => {
        const p = at(id);
        const text = labelText(m.nodes.find((n) => n.id === id)!.label);
        return { id, cx: p.x, cy: p.y, r, w: [...text].length * 7 + 4, h: 16 };
      });
      const obstacles = cands.map((c) => ({ x: c.cx - r, y: c.cy - r, w: 2 * r, h: 2 * r }));
      const placed = placeLabels(cands, obstacles, { x: 0, y: 0, w: sw, h: sh });
      for (const [i, a] of placed.entries()) {
        for (const b of placed.slice(i + 1)) expect(overlaps(a.box, b.box)).toBe(false);
      }
      expect(placed.length).toBeGreaterThan(0);
    }
  });
});
