// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import fc from "fast-check";
import { clampView, HOME, MAX_ZOOM, panBy, zoomAt } from "../src/zoom";

const stage = { w: 560, h: 560 };

describe("clampView", () => {
  it("keeps zoom between 1 and MAX_ZOOM and pins the pan at zoom 1", () => {
    expect(clampView({ zoom: 0.2, panX: 50, panY: -50 }, stage)).toEqual(HOME);
    expect(clampView({ zoom: 99, panX: 0, panY: 0 }, stage).zoom).toBe(MAX_ZOOM);
  });

  it("lets the pan reach only as far as the enlargement", () => {
    const v = clampView({ zoom: 3, panX: 10_000, panY: -10_000 }, stage);
    expect(v.panX).toBe(((3 - 1) * stage.w) / 2);
    expect(v.panY).toBe((-(3 - 1) * stage.h) / 2);
  });
});

describe("zoomAt", () => {
  it("keeps the content under the pointer where it was, unless clamped", () => {
    fc.assert(
      fc.property(
        fc.double({ min: 1, max: 4, noNaN: true }),
        fc.double({ min: 0.5, max: 2, noNaN: true }),
        fc.integer({ min: -140, max: 140 }),
        fc.integer({ min: -140, max: 140 }),
        fc.integer({ min: -40, max: 40 }),
        fc.integer({ min: -40, max: 40 }),
        (zoom, factor, px, py, bx, by) => {
          const base = { dx: bx, dy: by };
          const v = clampView({ zoom, panX: 0, panY: 0 }, stage);
          const after = zoomAt(v, factor, px, py, base, stage);
          // The content point under (px, py), in zoom-1 units.
          const cx = (px - (base.dx + v.panX)) / v.zoom;
          const cy = (py - (base.dy + v.panY)) / v.zoom;
          const sx = base.dx + after.panX + after.zoom * cx;
          const sy = base.dy + after.panY + after.zoom * cy;
          const free = clampView(
            {
              zoom: v.zoom * factor,
              panX: px - (after.zoom / v.zoom) * (px - base.dx - v.panX) - base.dx,
              panY: py - (after.zoom / v.zoom) * (py - base.dy - v.panY) - base.dy,
            },
            stage,
          );
          const clamped =
            v.zoom * factor < 1 ||
            v.zoom * factor > MAX_ZOOM ||
            free.panX !== px - (after.zoom / v.zoom) * (px - base.dx - v.panX) - base.dx ||
            free.panY !== py - (after.zoom / v.zoom) * (py - base.dy - v.panY) - base.dy;
          if (!clamped) {
            expect(sx).toBeCloseTo(px, 6);
            expect(sy).toBeCloseTo(py, 6);
          }
        },
      ),
      { seed: 122, numRuns: 500 },
    );
  });

  it("zooming in at the centre then out again comes home", () => {
    const base = { dx: 12, dy: -8 };
    const v = zoomAt(HOME, 2, 0, 0, base, stage);
    expect(v.zoom).toBe(2);
    expect(zoomAt(v, 0.5, 0, 0, base, stage)).toEqual(HOME);
  });
});

describe("panBy", () => {
  it("does not move a floor that is not enlarged", () => {
    expect(panBy(HOME, 80, -30, stage)).toEqual(HOME);
    expect(panBy({ zoom: 2, panX: 0, panY: 0 }, 80, -30, stage)).toEqual({
      zoom: 2,
      panX: 80,
      panY: -30,
    });
  });
});
