// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import fc from "fast-check";
import { clampCamera, fit, projectedBounds } from "../src/camera";

describe("projectedBounds", () => {
  it("top-down and unturned, the stack is one floor's rectangle, whatever the depths", () => {
    expect(projectedBounds({ yaw: 0, tilt: 0 }, 300, 200, [-240, 0, 240])).toEqual({
      left: -150,
      top: -100,
      right: 150,
      bottom: 100,
    });
  });

  it("a quarter turn swaps the floor's width and height", () => {
    const b = projectedBounds({ yaw: 90, tilt: 0 }, 300, 200, [0]);
    expect(b.right - b.left).toBeCloseTo(200);
    expect(b.bottom - b.top).toBeCloseTo(300);
  });

  it("tilting spreads the floors apart vertically, by the gap times sin(tilt)", () => {
    const flat = projectedBounds({ yaw: 0, tilt: 30 }, 100, 100, [0]);
    const tall = projectedBounds({ yaw: 0, tilt: 30 }, 100, 100, [-120, 120]);
    expect(tall.bottom - tall.top - (flat.bottom - flat.top)).toBeCloseTo(
      240 * Math.sin(Math.PI / 6),
    );
  });
});

describe("fit", () => {
  it("never enlarges a stack that already fits", () => {
    expect(fit({ left: -10, top: -10, right: 10, bottom: 10 }, 800, 600).scale).toBe(1);
  });

  it("leaves the stack alone when the stage has no size yet (hidden, unmounted)", () => {
    expect(fit({ left: -500, top: -500, right: 500, bottom: 500 }, 0, 0)).toEqual({
      scale: 1,
      dx: 0,
      dy: 0,
    });
  });

  it("puts every floor corner inside the stage, for any camera, size and stack", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: -720, max: 720 }),
        fc.integer({ min: -30, max: 120 }),
        fc.integer({ min: 96, max: 3000 }),
        fc.integer({ min: 96, max: 3000 }),
        fc.integer({ min: 1, max: 12 }),
        fc.integer({ min: 200, max: 2000 }),
        fc.integer({ min: 200, max: 1400 }),
        (yaw, tilt, w, h, n, sw, sh) => {
          const cam = clampCamera({ yaw, tilt });
          const zs = Array.from({ length: n }, (_, i) => (i - (n - 1) / 2) * 120);
          const b = projectedBounds(cam, w, h, zs);
          const f = fit(b, sw, sh, 0.85);
          const eps = 1e-6;
          expect(f.scale).toBeLessThanOrEqual(1);
          expect(b.left * f.scale + f.dx).toBeGreaterThanOrEqual(-sw / 2 - eps);
          expect(b.right * f.scale + f.dx).toBeLessThanOrEqual(sw / 2 + eps);
          expect(b.top * f.scale + f.dy).toBeGreaterThanOrEqual(-sh / 2 - eps);
          expect(b.bottom * f.scale + f.dy).toBeLessThanOrEqual(sh / 2 + eps);
          // Centred: equal room on both sides.
          expect(b.left * f.scale + f.dx).toBeCloseTo(-(b.right * f.scale + f.dx));
        },
      ),
      { seed: 122, numRuns: 500 },
    );
  });
});
