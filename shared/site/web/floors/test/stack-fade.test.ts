// SPDX-License-Identifier: GPL-3.0-or-later
// A floor fades into and out of focus with its blocks (ADR-122 Amendment 5),
// and a selection fades what it is not tied to.
import { describe, expect, it } from "vitest";
import {
  BLOCK_CONTEXT_SHARE,
  FADE_MS,
  SLAB_OPACITY,
  drawnSolid,
  floorOpacities,
  stepLevel,
} from "../src/stack/three-renderer";

describe("floorOpacities", () => {
  it("runs from a context floor's to a focused one's, every part rising together", () => {
    const at = (l: number) => floorOpacities(l, 0.8);
    expect(at(1).slab).toBeCloseTo(SLAB_OPACITY.focused, 12);
    expect(at(0).slab).toBeCloseTo(SLAB_OPACITY.context, 12);
    expect(at(1).blocks).toBeCloseTo(0.8, 12);
    let prev = at(0);
    for (let i = 1; i <= 20; i++) {
      const o = at(i / 20);
      for (const k of ["slab", "side", "lines", "blocks"] as const)
        expect(o[k], `${k} at ${i / 20}`).toBeGreaterThan(prev[k]);
      prev = o;
    }
  });

  it("never takes a context floor's blocks to nothing: they keep their share of the colour", () => {
    for (const op of [0.05, 0.3, 0.8]) {
      expect(floorOpacities(0, op).blocks).toBeCloseTo(op * BLOCK_CONTEXT_SHARE, 12);
      expect(floorOpacities(0, op).blocks).toBeGreaterThan(0);
    }
  });

  it("clamps a level outside 0..1", () => {
    expect(floorOpacities(-3, 0.8)).toEqual(floorOpacities(0, 0.8));
    expect(floorOpacities(7, 0.8)).toEqual(floorOpacities(1, 0.8));
  });
});

describe("stepLevel", () => {
  it("reaches its target in FADE_MS whatever the frame times, and never passes it", () => {
    for (const frame of [4, 16.7, 33, 100]) {
      for (const [from, to] of [
        [0, 1],
        [1, 0],
      ] as const) {
        let l: number = from;
        let t = 0;
        while (l !== to) {
          const next = stepLevel(l, to, frame);
          expect(Math.abs(next - to)).toBeLessThanOrEqual(Math.abs(l - to));
          l = next;
          t += frame;
          expect(t).toBeLessThanOrEqual(FADE_MS + frame);
        }
        // not at once: a frame shorter than the fade leaves it part way
        if (frame < FADE_MS) expect(stepLevel(from, to, frame)).not.toBe(to);
      }
    }
  });

  it("stays put on a negative or zero step", () => {
    expect(stepLevel(0.4, 1, -50)).toBe(0.4);
    expect(stepLevel(0.4, 0, 0)).toBe(0.4);
  });
});

describe("drawnSolid", () => {
  it("is solid on a floor in focus unless the selection fades it or a filter hides it", () => {
    expect(drawnSolid("rest", "a", null)).toBe(true);
    expect(drawnSolid("selected", "a", "a")).toBe(true);
    expect(drawnSolid("tied", "a", null)).toBe(true);
    expect(drawnSolid("faded", "a", null)).toBe(false);
    expect(drawnSolid("filtered", "a", null)).toBe(false);
    expect(drawnSolid("rest", "b", "a")).toBe(false);
    expect(drawnSolid("tied", "b", "a")).toBe(false);
  });
});
